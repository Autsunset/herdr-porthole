use crate::{
    Result, browser,
    inbox::{Mailbox, Signal},
    input,
    manager::Launch,
    profile,
    route::owned,
};
use serde::{Deserialize, Serialize};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    os::windows::{io::AsRawHandle, process::CommandExt},
    process::{Command, Stdio},
    thread,
};
use windows_sys::Win32::{Foundation::*, System::Threading::*};

#[derive(Serialize, Deserialize)]
pub struct Start {
    pub scope: Option<(u32, String)>,
    pub port: u16,
    pub ssh_pid: u32,
    pub title: String,
    pub profile: Option<String>,
    pub address: String,
    pub colors: String,
    pub probe: bool,
}

#[derive(Serialize, Deserialize)]
pub struct Report {
    pub tabs: u32,
    pub address: Option<String>,
    pub pid: u32,
    pub error: Option<String>,
}

impl Start {
    pub fn new(
        options: &Launch,
        scope: (u32, String),
        port: u16,
        ssh_pid: u32,
        page: &url::Url,
    ) -> Result<Self> {
        let profile = if options.persistent {
            Some(profile::key(&options.identity, &options.target)?)
        } else {
            None
        };
        let mode = if profile.is_some() {
            "保留登录"
        } else {
            "临时浏览"
        };
        Ok(Self {
            scope: Some(scope),
            port,
            ssh_pid,
            title: format!("Porthole  ·  SSH  /  {}  ·  {mode}", options.machine),
            profile,
            address: page.to_string(),
            colors: options.colors.clone(),
            probe: cfg!(test),
        })
    }
}

fn write_message(stream: &mut impl Write, message: &impl Serialize) -> Result<()> {
    let mut bytes = serde_json::to_vec(message)?;
    bytes.push(b'\n');
    stream.write_all(&bytes)?;
    stream.flush()?;
    Ok(())
}

fn read_message(input: &mut impl BufRead) -> io::Result<Option<String>> {
    let mut line = String::new();
    if input.take(65536).read_line(&mut line)? == 0 {
        return Ok(None);
    }
    if !line.ends_with('\n') {
        return Err(io::Error::other("浏览器消息超限"));
    }
    Ok(Some(line))
}

pub fn launch(
    start: Start,
    handles: &[HANDLE],
    pages: &Mailbox,
    mut report: impl FnMut(Report) + Send,
) -> Result<()> {
    let executable = std::env::current_exe()?;
    #[cfg(test)]
    let executable = std::path::PathBuf::from(
        std::env::var_os("PORTHOLE_TEST_EXE").unwrap_or(executable.into_os_string()),
    );
    let mut child = Command::new(executable)
        .arg("renderer")
        .creation_flags(DETACHED_PROCESS)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut pipe = child.stdin.take().ok_or("缺少窗口输入通道")?;
    let output = child.stdout.take().ok_or("缺少窗口反馈通道")?;
    let closing = Signal::new()?;
    let notified = closing.clone();
    thread::scope(|scope| -> Result<()> {
        let reader = scope.spawn(move || -> std::result::Result<(), String> {
            let mut input = BufReader::new(output);
            while let Some(line) = read_message(&mut input).map_err(|err| err.to_string())? {
                let state: Report = serde_json::from_str(&line).map_err(|err| err.to_string())?;
                if let Some(error) = state.error {
                    return Err(error);
                }
                if state.tabs == 0 {
                    notified.set();
                }
                report(state);
            }
            Ok(())
        });
        let result = (|| -> Result<()> {
            write_message(&mut pipe, &start)?;
            let mut wait = vec![child.as_raw_handle(), closing.handle(), pages.event()];
            wait.extend(handles);
            loop {
                match unsafe {
                    WaitForMultipleObjects(wait.len() as u32, wait.as_ptr(), 0, INFINITE)
                } {
                    0 | 1 => return Ok(()),
                    2 => {
                        if let Some(page) = pages.receive()
                            && let Err(error) = write_message(&mut pipe, &page.as_str())
                        {
                            if closing.signaled() {
                                pages.send(page)?;
                                return Ok(());
                            }
                            return Err(error);
                        }
                    }
                    3 => return Err("SSH 连接已断开".into()),
                    WAIT_FAILED => return Err(io::Error::last_os_error().into()),
                    _ => return Ok(()),
                }
            }
        })();
        drop(pipe);
        if unsafe { WaitForSingleObject(child.as_raw_handle(), 10000) } != WAIT_OBJECT_0 {
            let _ = child.kill();
        }
        let status = child.wait()?;
        reader.join().map_err(|_| "浏览器反馈线程已退出")??;
        result?;
        if !status.success() {
            return Err("浏览器进程异常退出".into());
        }
        Ok(())
    })
}

fn run() -> Result<()> {
    let mut input = BufReader::new(io::stdin());
    let start: Start = serde_json::from_str(&read_message(&mut input)?.ok_or("缺少启动请求")?)?;
    let page = input::launch_page(&start.address)?;
    let ssh = owned(unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, start.ssh_pid) })?;
    let closed = Signal::new()?;
    let pages = Mailbox::new()?;
    let signal = closed.clone();
    let queue = pages.clone();
    thread::spawn(move || {
        while let Ok(Some(line)) = read_message(&mut input) {
            let Ok(address) = serde_json::from_str::<String>(&line) else {
                break;
            };
            let Ok(page) = input::launch_page(&address) else {
                break;
            };
            if queue.send(page).is_err() {
                break;
            }
        }
        signal.set();
    });
    let storage = start
        .profile
        .as_deref()
        .map(profile::Profile::open)
        .transpose()?;
    browser::set_colors(&start.colors);
    let handles = [ssh.as_raw_handle(), closed.handle()];
    let mut last = None;
    let result = browser::open(
        Some(&start),
        &handles,
        &page,
        &pages,
        storage.as_ref(),
        |tabs, active, pid| {
            let current = (tabs, active, pid);
            if last.as_ref() != Some(&current) {
                let update = Report {
                    tabs,
                    pid,
                    address: current.1.as_ref().map(ToString::to_string),
                    error: None,
                };
                if write_message(&mut io::stdout(), &update).is_err() {
                    closed.set();
                }
                last = Some(current);
            }
        },
    );
    if closed.signaled()
        && result
            .as_ref()
            .is_err_and(|err| err.to_string() == "已取消")
    {
        return Ok(());
    }
    result
}

pub fn entry() -> Result<()> {
    let result = run();
    if let Err(error) = &result {
        let _ = write_message(
            &mut io::stdout(),
            &Report {
                tabs: 0,
                pid: 0,
                address: None,
                error: Some(error.to_string()),
            },
        );
    }
    result
}
