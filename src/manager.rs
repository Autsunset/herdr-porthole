use crate::{
    Result, browser,
    inbox::{self, Inbox, Mailbox, Signal},
    input,
    route::{self, Kind, Route},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    io,
    os::windows::io::{AsRawHandle, OwnedHandle},
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{Foundation::*, System::Threading::*};

const MAX_ROUTES: usize = 32;
const START_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Browser,
    Direct,
    External,
    Forward,
}

#[derive(Serialize, Deserialize)]
pub struct Launch {
    pub mode: Mode,
    pub target: String,
    pub machine: String,
    pub identity: String,
    pub address: String,
    pub colors: String,
    pub grace: u32,
    pub persistent: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "kebab-case")]
pub enum Request {
    Open(Launch),
    Share {
        id: String,
        address: String,
        external: bool,
    },
    List,
    Pin {
        id: String,
        pinned: bool,
    },
    Show {
        id: String,
    },
    Stop {
        id: String,
    },
    StopAll,
}

#[derive(Clone, PartialEq, Eq)]
struct Key {
    persistent: bool,
    identity: String,
    target: String,
    kind: Kind,
}

impl Launch {
    fn parse(&self) -> Result<(Key, url::Url)> {
        if self.grace > 86400
            || self.identity.len() > 1024
            || self.machine.len() > 256
            || self.colors.len() > 128
        {
            return Err("超出参数限制".into());
        }
        let (page, kind) = if matches!(self.mode, Mode::Browser | Mode::Direct) {
            (input::launch_page(&self.address)?, Kind::Browser)
        } else {
            let page = input::page(&self.address)?;
            let kind = Kind::local(&page)?;
            (page, kind)
        };
        let direct = self.mode == Mode::Direct;
        let key = Key {
            persistent: self.persistent,
            identity: if direct {
                String::new()
            } else {
                self.identity.clone()
            },
            target: if direct {
                String::new()
            } else {
                input::destination(&self.target)?
            },
            kind,
        };
        Ok((key, page))
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

struct Lease {
    grace: Duration,
    pinned: bool,
    references: u32,
    deadline: Option<Instant>,
}

impl Lease {
    fn new(seconds: u32, pinned: bool) -> Self {
        Self {
            grace: Duration::from_secs(seconds.into()),
            pinned,
            references: 0,
            deadline: None,
        }
    }
    fn set_count(&mut self, count: u32, now: Instant) {
        self.references = count;
        if self.pinned || count != 0 {
            self.deadline = None;
        } else if self.deadline.is_none() {
            self.deadline = Some(now + self.grace);
        }
    }
    fn pin(&mut self, value: bool, now: Instant) {
        self.pinned = value;
        self.set_count(self.references, now);
    }
    fn remaining(&self, now: Instant) -> Option<Duration> {
        self.deadline.map(|end| end.saturating_duration_since(now))
    }
}

struct State {
    lease: Lease,
    url: url::Url,
    port: Option<u16>,
    ssh_pid: u32,
    browser_pid: u32,
    stopping: bool,
    failure: Option<String>,
}

#[derive(Clone)]
struct Control {
    state: Arc<Mutex<State>>,
    stop: Signal,
    changed: Signal,
    listening: Signal,
    pages: Mailbox,
}

impl Control {
    fn request(&self, page: url::Url, manual: bool) -> Result<()> {
        let mut state = self.state.lock().unwrap();
        if state.stopping {
            return Err("该转发正在关闭，请重新打开".into());
        }
        if manual {
            state.lease.pin(true, Instant::now());
            self.changed.set();
        } else {
            self.pages.send(page.clone())?;
            state.lease.deadline = None;
        }
        state.url = page;
        Ok(())
    }

    fn stop(&self) {
        self.state.lock().unwrap().stopping = true;
        self.stop.set();
    }

    fn serve(&self, options: &Launch, kind: Kind, owner: u32, id: &str) -> Result<()> {
        if options.mode == Mode::Direct {
            // The local window owns its STA on this worker, with no SSH process or forwarding lease.
            browser::set_colors(&options.colors);
            while let Some(page) = self.pages.receive() {
                let profile = if options.persistent {
                    Some(crate::profile::Profile::open(&crate::profile::local_key())?)
                } else {
                    None
                };
                browser::open(
                    None,
                    &[self.stop.handle()],
                    &page,
                    &self.pages,
                    profile.as_ref(),
                    |_, _, _| {},
                )?;
                let mut state = self.state.lock().unwrap();
                if !self.pages_pending() || self.stop.signaled() {
                    state.stopping = true;
                    break;
                }
            }
            return Ok(());
        }
        let route = Route::connect_until(&options.target, kind, &self.stop)?;
        let handles = [route.process.as_raw_handle(), self.stop.handle()];
        {
            let mut state = self.state.lock().unwrap();
            state.port = Some(route.port);
            state.ssh_pid = unsafe { GetProcessId(handles[0]) };
            self.listening.set();
        }
        browser::set_colors(&options.colors);
        loop {
            if self.stop.signaled() {
                return Ok(());
            }
            if let Some(page) = self.pages.receive() {
                self.state
                    .lock()
                    .unwrap()
                    .lease
                    .set_count(1, Instant::now());
                match kind {
                    Kind::Browser => {
                        let start = crate::renderer::Start::new(
                            options,
                            (owner, id.to_owned()),
                            route.port,
                            unsafe { GetProcessId(handles[0]) },
                            &page,
                        )?;
                        crate::renderer::launch(start, &handles, &self.pages, |update| {
                            let mut state = self.state.lock().unwrap();
                            state.lease.set_count(update.tabs, Instant::now());
                            state.browser_pid = update.pid;
                            if let Some(url) = update
                                .address
                                .and_then(|address| input::page(&address).ok())
                            {
                                state.url = url;
                            }
                        })?;
                    }
                    Kind::Local(..) => browser::external(
                        route.port,
                        &options.machine,
                        &handles,
                        page,
                        &self.pages,
                    )?,
                }
            }
            let timeout = {
                let mut state = self.state.lock().unwrap();
                let now = Instant::now();
                state.lease.set_count(0, now);
                self.changed.reset();
                match state.lease.remaining(now) {
                    Some(duration) if duration.is_zero() && !self.pages_pending() => {
                        state.stopping = true;
                        return Ok(());
                    }
                    Some(duration) => duration.as_millis().max(1) as u32,
                    None => INFINITE,
                }
            };
            let wait = [
                handles[0],
                handles[1],
                self.pages.event(),
                self.changed.handle(),
            ];
            match unsafe { WaitForMultipleObjects(wait.len() as u32, wait.as_ptr(), 0, timeout) } {
                WAIT_OBJECT_0 => return Err("SSH 连接已断开".into()),
                1 => return Ok(()),
                WAIT_FAILED => return Err(io::Error::last_os_error().into()),
                _ => (),
            }
        }
    }

    fn pages_pending(&self) -> bool {
        unsafe { WaitForSingleObject(self.pages.event(), 0) == WAIT_OBJECT_0 }
    }
}

struct Worker {
    id: String,
    key: Key,
    machine: String,
    target: String,
    colors: String,
    created: u64,
    control: Control,
    thread: JoinHandle<()>,
}

impl Worker {
    fn is_tunnel(&self) -> bool {
        !self.key.target.is_empty()
    }
    fn start(owner: u32, id: String, key: Key, options: Launch, page: url::Url) -> Result<Self> {
        let manual = options.mode == Mode::Forward;
        let control = Control {
            state: Arc::new(Mutex::new(State {
                lease: Lease::new(options.grace, manual),
                url: page.clone(),
                port: None,
                ssh_pid: 0,
                browser_pid: 0,
                stopping: false,
                failure: None,
            })),
            stop: Signal::new()?,
            changed: Signal::new()?,
            listening: Signal::listening(&id)?,
            pages: Mailbox::new()?,
        };
        control.request(page, manual)?;
        let worker = control.clone();
        let kind = key.kind;
        let target = options.target.clone();
        let machine = options.machine.clone();
        let colors = options.colors.clone();
        let route_id = id.clone();
        let thread = thread::Builder::new()
            .name("porthole-route".into())
            .spawn(move || {
                let result = worker.serve(&options, kind, owner, &route_id);
                let mut state = worker.state.lock().unwrap();
                state.stopping = true;
                if let Err(error) = result
                    && !worker.stop.signaled()
                {
                    state.failure = Some(error.to_string());
                }
                worker.listening.set();
            })?;
        Ok(Self {
            id,
            key,
            machine,
            target,
            colors,
            created: now_ms(),
            control,
            thread,
        })
    }

    fn snapshot(&self) -> Value {
        let state = self.control.state.lock().unwrap();
        let lease = &state.lease;
        let pending = lease.remaining(Instant::now());
        let status = if state.failure.is_some() {
            "disconnected"
        } else if state.stopping {
            "stopping"
        } else if state.port.is_none() {
            "connecting"
        } else if pending.is_some() {
            "idle"
        } else {
            "ready"
        };
        let browser = self.key.kind == Kind::Browser;
        let mut local = state.url.clone();
        let local_url = state.port.and_then(|port| {
            if browser {
                Some(format!("socks5://127.0.0.1:{port}"))
            } else {
                local.set_port(Some(port)).ok().map(|()| local.to_string())
            }
        });
        let remote = match self.key.kind {
            Kind::Browser => state.url.origin().ascii_serialization(),
            Kind::Local(host, port) => format!("{host}:{port}"),
        };
        json!({
            "id":self.id,"machine":self.machine,"target":self.target,"browser":browser,
            "port":state.port,"remote":remote,"url":state.url.as_str(),"local":local_url,
            "created":self.created,"state":status,"pinned":lease.pinned,
            "tabs":if browser {lease.references} else {0},"refs":lease.references,
            "remaining":pending.map(|d|d.as_secs()+u64::from(d.subsec_nanos()>0)),
            "sshPid":state.ssh_pid,"browserPid":state.browser_pid,"persistent":self.key.persistent,"error":state.failure,
        })
    }
}

struct Manager {
    owner: u32,
    workers: Vec<Worker>,
    sequence: u64,
    recent: Vec<(Instant, Value)>,
}

impl Manager {
    fn request(&mut self, request: Request) -> Result<Value> {
        let mut affected = None;
        match request {
            Request::Open(options) => {
                let (key, page) = options.parse()?;
                if let Some(worker) = self.workers.iter().find(|item| item.key == key) {
                    worker
                        .control
                        .request(page, options.mode == Mode::Forward)?;
                    affected = Some(worker.id.clone());
                } else {
                    if self.workers.len() >= MAX_ROUTES {
                        return Err("同时转发数量已达上限".into());
                    }
                    self.sequence += 1;
                    let id = format!("{}-{}-{}", std::process::id(), now_ms(), self.sequence);
                    self.workers
                        .push(Worker::start(self.owner, id.clone(), key, options, page)?);
                    affected = Some(id);
                }
            }
            Request::Share {
                id,
                address,
                external,
            } => {
                let source = self.get(&id)?;
                let state = source.control.state.lock().unwrap();
                if source.key.kind != Kind::Browser || state.stopping || state.browser_pid == 0 {
                    return Err("浏览器已关闭，请重新打开".into());
                }
                let options = Launch {
                    mode: if external {
                        Mode::External
                    } else {
                        Mode::Forward
                    },
                    target: source.target.clone(),
                    machine: source.machine.clone(),
                    identity: source.key.identity.clone(),
                    colors: source.colors.clone(),
                    address,
                    grace: state.lease.grace.as_secs() as u32,
                    persistent: false,
                };
                drop(state);
                return self.request(Request::Open(options));
            }
            Request::List => (),
            Request::Pin { id, pinned } => {
                let worker = self.get(&id)?;
                worker
                    .control
                    .state
                    .lock()
                    .unwrap()
                    .lease
                    .pin(pinned, Instant::now());
                worker.control.changed.set();
            }
            Request::Show { id } => {
                let worker = self.get(&id)?;
                let page = worker.control.state.lock().unwrap().url.clone();
                worker.control.request(page, false)?;
            }
            Request::Stop { id } => self.get(&id)?.control.stop(),
            Request::StopAll => {
                for worker in self.workers.iter().filter(|worker| worker.is_tunnel()) {
                    worker.control.stop();
                }
                self.recent.clear();
            }
        }
        let routes: Vec<_> = self
            .workers
            .iter()
            .filter(|worker| worker.is_tunnel())
            .map(Worker::snapshot)
            .chain(self.recent.iter().map(|(_, snapshot)| snapshot.clone()))
            .collect();
        Ok(json!({"routes":routes,"id":affected,"hostPid":std::process::id()}))
    }

    fn get(&self, id: &str) -> Result<&Worker> {
        self.workers
            .iter()
            .find(|entry| entry.is_tunnel() && entry.id == id)
            .ok_or_else(|| "转发已结束，请刷新".into())
    }

    fn reap(&mut self, index: usize) {
        let worker = self.workers.swap_remove(index);
        if worker.is_tunnel() && worker.control.state.lock().unwrap().failure.is_some() {
            let mut snapshot = worker.snapshot();
            snapshot["tabs"] = json!(0);
            snapshot["refs"] = json!(0);
            snapshot["local"] = Value::Null;
            if self.recent.len() == 4 {
                self.recent.remove(0);
            }
            self.recent
                .push((Instant::now() + Duration::from_secs(20), snapshot));
        }
        let _ = worker.thread.join();
    }

    fn run(&mut self, owner: Option<OwnedHandle>, server: &mut Inbox) -> Result<()> {
        let first = Instant::now() + START_TIMEOUT;
        let mut used = false;
        loop {
            let now = Instant::now();
            self.recent.retain(|(deadline, _)| *deadline > now);
            let mut wait = vec![server.event()];
            if let Some(parent) = &owner {
                wait.push(parent.as_raw_handle());
            }
            let start = wait.len();
            wait.extend(
                self.workers
                    .iter()
                    .map(|worker| worker.thread.as_raw_handle()),
            );
            let timeout = if let Some((deadline, _)) = self.recent.first() {
                deadline.saturating_duration_since(now).as_millis().max(1) as u32
            } else if !self.workers.is_empty() {
                INFINITE
            } else if used || first <= now {
                return Ok(());
            } else {
                first.duration_since(now).as_millis().max(1) as u32
            };
            let result =
                unsafe { WaitForMultipleObjects(wait.len() as u32, wait.as_ptr(), 0, timeout) };
            match result {
                WAIT_FAILED => return Err(io::Error::last_os_error().into()),
                WAIT_TIMEOUT => continue,
                0 => server.serve(|bytes| {
                    used = true;
                    let response = serde_json::from_slice::<Request>(bytes)
                        .map_err(|error| error.to_string())
                        .and_then(|request| {
                            self.request(request).map_err(|error| error.to_string())
                        })
                        .unwrap_or_else(|message| json!({"error":message}));
                    response.to_string().into_bytes()
                })?,
                1 if owner.is_some() => return Ok(()),
                index => self.reap(index as usize - start),
            }
        }
    }
}

impl Drop for Manager {
    fn drop(&mut self) {
        for worker in &self.workers {
            worker.control.stop();
        }
        for worker in self.workers.drain(..) {
            let _ = worker.thread.join();
        }
    }
}

pub fn run(owner: u32) -> Result<()> {
    let parent = if owner == 0 {
        None
    } else {
        Some(route::herdr_handle(owner)?)
    };
    serve(owner, parent)
}

pub(crate) fn serve(owner: u32, parent: Option<OwnedHandle>) -> Result<()> {
    let mut server = Inbox::create(&inbox::endpoint(owner))?;
    Signal::ready(owner)?.set();
    Manager {
        owner,
        workers: Vec::new(),
        sequence: 0,
        recent: Vec::new(),
    }
    .run(parent, &mut server)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_tab_arms_release_and_reopen_cancels() {
        let start = Instant::now();
        let mut lease = Lease::new(30, false);
        lease.set_count(3, start);
        lease.set_count(1, start);
        assert_eq!(lease.deadline, None);
        lease.set_count(0, start);
        let later = start + Duration::from_secs(25);
        assert_eq!(lease.remaining(later), Some(Duration::from_secs(5)));
        lease.set_count(1, later);
        assert!(lease.deadline.is_none());
        lease.set_count(0, later);
        assert_eq!(lease.remaining(later), Some(Duration::from_secs(30)));
        lease.pin(true, later);
        assert!(lease.deadline.is_none());
        lease.pin(false, later);
        assert_eq!(
            lease.remaining(later + Duration::from_secs(31)),
            Some(Duration::ZERO)
        );
    }
}
