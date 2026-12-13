use super::*;
use std::{
    io::{Read, Write},
    net::{Ipv4Addr, Ipv6Addr, TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

fn reply(mut stream: TcpStream, port: u16, marker: &str) -> Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    let mut greeting = [0; 2];
    stream.read_exact(&mut greeting)?;
    if greeting[0] != 5 {
        return Err("unexpected proxy protocol".into());
    }
    let mut methods = vec![0; greeting[1] as usize];
    stream.read_exact(&mut methods)?;
    stream.write_all(&[5, 0])?;
    let mut request = [0; 4];
    stream.read_exact(&mut request)?;
    if request[..3] != [5, 1, 0] {
        return Err("unexpected proxy request".into());
    }
    let size = match request[3] {
        1 => 4,
        4 => 16,
        3 => {
            let mut length = [0];
            stream.read_exact(&mut length)?;
            length[0] as usize
        }
        _ => return Err("invalid destination".into()),
    };
    let mut address = vec![0; size];
    stream.read_exact(&mut address)?;
    let mut destination = [0; 2];
    stream.read_exact(&mut destination)?;
    if u16::from_be_bytes(destination) != port {
        stream.write_all(&[5, 2, 0, 1, 0, 0, 0, 0, 0, 0])?;
        return Ok(());
    }
    let host = match request[3] {
        1 => Ipv4Addr::from(<[u8; 4]>::try_from(address.as_slice())?).to_string(),
        4 => Ipv6Addr::from(<[u8; 16]>::try_from(address.as_slice())?).to_string(),
        _ => String::from_utf8(address)?,
    };
    stream.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0])?;
    let mut header = [0; 8192];
    let count = stream.read(&mut header)?;
    if !header[..count].starts_with(b"GET /probe?test=1 HTTP/1.1") {
        return Ok(());
    }
    let body = format!(
        "<title>invalid</title><link rel='icon' href='data:,'><script>
         if (location.hash === '#return' && window.opener) {{
           window.opener.postMessage('done',location.origin);
           window.close();
         }} else if (!localStorage.getItem('previous') && !document.cookie && location.hash === '#fragment') {{
           localStorage.setItem('previous','{marker}');
           document.cookie='previous={marker}; path=/; Max-Age=1800';
           if (localStorage.getItem('previous') === '{marker}' && document.cookie === 'previous={marker}')
             document.title = '{marker}:{host}';
         }} else if (localStorage.getItem('previous') === '{marker}' && document.cookie === 'previous={marker}') {{
           document.title = 'restored:{marker}';
         }} else document.title = 'invalid: storage=' + Boolean(localStorage.getItem('previous')) +
            ', cookie=' + Boolean(document.cookie);</script>"
    );
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )?;
    Ok(())
}

pub(super) struct Fixture {
    pub(super) port: u16,
    done: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Fixture {
    pub(super) fn start(destination: u16, marker: &'static str) -> Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        let done = Arc::new(AtomicBool::new(false));
        let flag = done.clone();
        let worker = thread::spawn(move || {
            thread::scope(|scope| {
                for stream in listener.incoming().take(32) {
                    if flag.load(Ordering::Acquire) {
                        break;
                    }
                    if let Ok(stream) = stream {
                        scope.spawn(move || {
                            let _ = reply(stream, destination, marker);
                        });
                    }
                }
            });
        });
        Ok(Self {
            port,
            done,
            worker: Some(worker),
        })
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.done.store(true, Ordering::Release);
        let _ = TcpStream::connect((Ipv4Addr::LOCALHOST, self.port));
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn navigate(web: &ICoreWebView2, url: &str) -> Result<Option<String>> {
    await_navigation(web, || {
        unsafe {
            web.Navigate(PCWSTR(wide(url).as_ptr()))?;
        }
        Ok(())
    })
}

fn await_navigation(
    web: &ICoreWebView2,
    start: impl FnOnce() -> Result<()>,
) -> Result<Option<String>> {
    let finished = Rc::new(Cell::new(None));
    let signal = finished.clone();
    let mut token = 0;
    unsafe {
        web.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |_, args| {
                let mut ok = windows::core::BOOL::default();
                if let Some(args) = args {
                    args.IsSuccess(&mut ok)?;
                }
                signal.set(Some(ok.as_bool()));
                Ok(())
            })),
            &mut token,
        )?;
        start()?;
        let result = pump(&[], Some(Duration::from_secs(12)), || {
            finished.get().is_some()
        });
        web.remove_NavigationCompleted(token)?;
        result?;
        if finished.get() != Some(true) {
            return Ok(None);
        }
        let mut title = PWSTR::null();
        web.DocumentTitle(&mut title)?;
        Ok(Some(take_pwstr(title)))
    }
}

#[test]
#[ignore = "requires an interactive Windows desktop and WebView2"]
fn real_runtime_proxy_and_shutdown() -> Result<()> {
    let trap = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let port = trap.local_addr()?.port();
    let trap6 = TcpListener::bind((Ipv6Addr::LOCALHOST, port))?;
    for marker in ["A", "B"] {
        let fixture = Fixture::start(port, marker)?;
        let mut closing = None;
        session(fixture.port, "Porthole test", &[], |hwnd, web| {
            let edit = unsafe { GetDlgItem(hwnd, toolbar::ADDRESS as i32) };
            if edit.is_null() {
                return Err("address bar missing".into());
            }
            for host in ["localhost", "127.0.0.1", "[::1]", "internal.example.test"] {
                let url = format!("http://{host}:{port}/probe?test=1#fragment");
                let actual = if host == "127.0.0.1" {
                    await_navigation(web, || {
                        unsafe {
                            SetWindowTextW(edit, wide(&url).as_ptr());
                        }
                        let enter = MSG {
                            hwnd: edit,
                            message: WM_KEYDOWN,
                            wParam: 13,
                            ..MSG::default()
                        };
                        if !toolbar::key_message(&enter) {
                            return Err("address Enter ignored".into());
                        }
                        Ok(())
                    })?
                } else {
                    navigate(web, &url)?
                };
                let mut address = [0u16; 512];
                let count = unsafe { GetWindowTextW(edit, address.as_mut_ptr(), 512) };
                if String::from_utf16(&address[..count as usize])? != url {
                    return Err("address not synchronized".into());
                }
                eprintln!("{marker} {host} => {actual:?}");
                let expected = format!("{marker}:{}", host.trim_matches(['[', ']']));
                if actual.as_deref() != Some(&expected) {
                    return Err("wrong route".into());
                }
            }
            drop(fixture);
            let after = navigate(web, &format!("http://127.0.0.1:{port}/after-disconnect"))?;
            if after.is_some() {
                return Err("unexpected navigation after proxy exit".into());
            }
            closing = Some(Instant::now());
            unsafe {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
            pump(&[], Some(Duration::from_secs(2)), || CLOSING.get())
        })?;
        eprintln!(
            "{marker}: WM_CLOSE to BrowserProcessExited + profile cleanup: {:?}",
            closing.unwrap().elapsed()
        );
    }
    for listener in [trap, trap6] {
        listener.set_nonblocking(true)?;
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
    }
    Ok(())
}

fn check_download(web: &ICoreWebView2, port: u16, marker: &str, handles: &[HANDLE]) -> Result<()> {
    let destination = std::env::temp_dir().join(format!("porthole-download-{marker}.txt"));
    if destination.try_exists()? {
        return Err("download test path already exists".into());
    }
    let path = wide(&destination);
    let core: ICoreWebView2_4 = web.cast()?;
    let operation = Rc::new(RefCell::new(None));
    let subscription = operation.clone();
    let result = Rc::new(Cell::new(None));
    let completed = result.clone();
    let mut token = 0;
    unsafe {
        core.add_DownloadStarting(
            &DownloadStartingEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    args.SetCancel(true)?;
                    args.SetHandled(true)?;
                    if subscription.borrow().is_some() {
                        return Ok(());
                    }
                    args.SetResultFilePath(PCWSTR(path.as_ptr()))?;
                    let download = args.DownloadOperation()?;
                    let signal = completed.clone();
                    let mut changed = 0;
                    download.add_StateChanged(
                        &StateChangedEventHandler::create(Box::new(move |operation, _| {
                            if let Some(operation) = operation {
                                let mut state = COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS;
                                operation.State(&mut state)?;
                                if state != COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS {
                                    signal
                                        .set(Some(state == COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED));
                                }
                            }
                            Ok(())
                        })),
                        &mut changed,
                    )?;
                    subscription.replace(Some((download, changed)));
                    args.SetCancel(false)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
        let url = wide(format!("http://127.0.0.1:{port}/{marker}/download"));
        let outcome = web
            .Navigate(PCWSTR(url.as_ptr()))
            .map_err(Into::into)
            .and_then(|()| {
                pump(handles, Some(Duration::from_secs(8)), || {
                    result.get().is_some()
                })
            });
        core.remove_DownloadStarting(token)?;
        if let Some((download, changed)) = operation.take() {
            download.remove_StateChanged(changed)?;
            if outcome.is_err() {
                let _ = download.Cancel();
            }
        }
        outcome?;
    }
    if result.get() != Some(true) {
        return Err("download interrupted".into());
    }
    let matched = destination.metadata()?.len() == marker.len() as u64
        && fs::read(&destination)? == marker.as_bytes();
    fs::remove_file(&destination)?;
    if !matched {
        return Err("download did not contain remote fixture".into());
    }
    eprintln!("verified remote WebView2 attachment bytes and cleanup");
    Ok(())
}

fn check_untrusted_https(web: &ICoreWebView2, port: u16, marker: &str) -> Result<()> {
    if port == 0 {
        eprintln!("TLS check skipped: remote test certificate generation unavailable");
        return Ok(());
    }
    let result = Rc::new(Cell::new(None));
    let signal = result.clone();
    let mut token = 0;
    unsafe {
        web.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut status = COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN;
                    args.WebErrorStatus(&mut status)?;
                    signal.set(Some(status));
                }
                Ok(())
            })),
            &mut token,
        )?;
    }
    let navigation = navigate(
        web,
        &format!("https://localhost:{port}/{marker}?test=1#fragment"),
    );
    unsafe {
        web.remove_NavigationCompleted(token)?;
    }
    if navigation?.is_some()
        || result.get() != Some(COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_IS_INVALID)
    {
        return Err(format!("unexpected TLS status: {:?}", result.get()).into());
    }
    eprintln!("verified rejection of untrusted remote HTTPS certificate");
    Ok(())
}

fn check_managed_window(target: &str, port: u16, marker: &str) -> Result<()> {
    use crate::{
        inbox::Signal,
        manager::{self, Launch, Mode, Request},
    };
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };

    let owner = std::process::id();
    let shutdown = Signal::new()?;
    let parent = shutdown.duplicate()?;
    let ready = Signal::ready(owner)?;
    ready.reset();
    let server = thread::spawn(move || {
        manager::serve(owner, Some(parent)).map_err(|error| error.to_string())
    });
    let outcome = (|| -> Result<()> {
        if unsafe { WaitForSingleObject(ready.handle(), 3000) } != WAIT_OBJECT_0 {
            return Err("test manager failed to start".into());
        }
        let page = input::page(&format!("http://127.0.0.1:{port}/{marker}?test=1#fragment"))?;
        let open = || {
            crate::invoke(
                owner,
                Request::Open(Launch {
                    mode: Mode::Browser,
                    target: target.to_owned(),
                    machine: "managed-test".to_owned(),
                    identity: "managed-test".to_owned(),
                    address: page.to_string(),
                    colors: String::new(),
                    grace: 2,
                    persistent: false,
                }),
            )
        };
        let first = open()?;
        let id = first["id"].as_str().ok_or("missing browser id")?;
        let wait_tabs = |expected: u32| -> Result<u32> {
            let end = Instant::now() + Duration::from_secs(15);
            loop {
                let snapshot = crate::invoke(owner, Request::List)?;
                let route = &snapshot["routes"][0];
                if route["id"] != id || route["state"] == "disconnected" {
                    return Err(format!("managed window closed early: {}", route["error"]).into());
                }
                if route["tabs"] == expected
                    && let Some(pid) = route["browserPid"].as_u64()
                    && pid != 0
                {
                    return Ok(pid as u32);
                }
                if Instant::now() >= end {
                    return Err("missing managed browser tab report".into());
                }
                thread::sleep(Duration::from_millis(250));
            }
        };
        let pid = wait_tabs(1)?;
        let browser = crate::route::owned(unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) })?;
        if open()?["id"] != id || wait_tabs(2)? != pid {
            return Err("managed pages did not share the same browser".into());
        }
        let invalid = input::page("http://internal.example.test/")?;
        if actions::share(owner, id.to_owned(), invalid, false).is_ok() {
            return Err("single-port handoff should refuse non-loopback services".into());
        }
        let copy = |address| {
            actions::share(owner, id.to_owned(), address, false)?
                .ok_or_else(|| -> Box<dyn std::error::Error> { "missing forwarded URL".into() })
        };
        let forwarded = copy(page.clone())?;
        let mut second = page.clone();
        second.set_fragment(Some("second"));
        let reused = copy(second)?;
        if forwarded.port() != reused.port()
            || forwarded.fragment() != Some("fragment")
            || reused.fragment() != Some("second")
            || forwarded.path() != page.path()
            || forwarded.query() != page.query()
        {
            return Err("forwarded URL was not preserved".into());
        }
        let snapshot = crate::invoke(owner, Request::List)?;
        let routes = snapshot["routes"].as_array().ok_or("missing routes")?;
        if routes.len() != 2
            || routes[1]["pinned"] != true
            || routes[1]["machine"] != "managed-test"
        {
            return Err("wrong scope or duplicate forward".into());
        }
        let local = forwarded.socket_addrs(|| None)?[0];
        let mut stream = TcpStream::connect_timeout(&local, Duration::from_secs(3))?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        write!(
            stream,
            "GET {}?test=1 HTTP/1.0\r\nHost: 127.0.0.1\r\n\r\n",
            forwarded.path()
        )?;
        let mut response = String::new();
        stream.take(4096).read_to_string(&mut response)?;
        if !response.contains(marker) {
            return Err("local address did not serve remote contents".into());
        }
        crate::invoke(owner, Request::Stop { id: id.to_owned() })?;
        if unsafe { WaitForSingleObject(browser.as_raw_handle(), 8000) } != WAIT_OBJECT_0 {
            return Err("managed browser did not exit".into());
        }
        let remaining = crate::invoke(owner, Request::List)?;
        if !remaining["routes"].as_array().is_some_and(|items| {
            items
                .iter()
                .any(|item| item["id"] == routes[1]["id"] && item["state"] == "ready")
        }) {
            return Err("stopping the browser also stopped its pinned transfer".into());
        }
        Ok(())
    })();
    shutdown.set();
    let stopped = server.join().map_err(|_| "test manager panicked")?;
    outcome?;
    stopped?;
    eprintln!("verified managed renderer, two tabs, pinned local URL, reuse and scoped shutdown");
    Ok(())
}

#[test]
#[ignore = "explicit Linux SSH target required; use build.ps1 -SshTarget"]
fn live_ssh_loopback() -> Result<()> {
    use crate::route::Route;
    use std::{
        io::{BufRead, BufReader},
        os::windows::io::AsRawHandle,
        process::{Command, Stdio},
        sync::mpsc,
    };
    use windows_sys::Win32::System::Threading::WaitForSingleObject;

    let target = std::env::var("PORTHOLE_TEST_TARGET")?;
    let core_test = std::env::var("PORTHOLE_CORE_TEST").unwrap_or_default();
    let task = if core_test == "previews" {
        "previews"
    } else {
        "browser"
    };
    let destination = input::destination(&target)?;
    let script = include_str!("../tests/loopback.py").replace('\'', "'\\''");
    let mut fixture = Command::new(
        std::path::PathBuf::from(std::env::var_os("SystemRoot").ok_or("no system root")?)
            .join("System32\\OpenSSH\\ssh.exe"),
    )
    .args([
        "-T",
        "-S",
        "none",
        "-o",
        "BatchMode=yes",
        "-o",
        "StrictHostKeyChecking=yes",
        "-o",
        "ClearAllForwardings=yes",
        "-o",
        "PermitLocalCommand=no",
        "-o",
        "RemoteCommand=none",
        "-o",
        "ConnectTimeout=8",
        "-o",
        "ConnectionAttempts=1",
    ])
    .args(destination.split_ascii_whitespace())
    .arg(format!("python3 -I -B -u -c '{script}' {task}"))
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .spawn()?;
    let stdout = fixture.stdout.take().ok_or("no fixture output")?;
    let (send, recv) = mpsc::sync_channel(1);
    let reader = thread::spawn(move || {
        let mut line = String::new();
        let result = BufReader::new(stdout.take(2048)).read_line(&mut line);
        let _ = send.send(result.map(|_| line));
    });
    let outcome = (|| -> Result<()> {
        let line = recv.recv_timeout(Duration::from_secs(15))??;
        let mut fields = line.split_ascii_whitespace();
        let marker = fields.next().ok_or("no Linux fixture response")?;
        if task == "previews" {
            if marker != "previews" {
                return Err("wrong remote fixture".into());
            }
            let pid = fields.next().ok_or("missing fixture pid")?.parse()?;
            let descriptors = fields
                .map(str::parse)
                .collect::<std::result::Result<Vec<u32>, _>>()?;
            return crate::preview::measure_previews(&target, pid, &descriptors);
        }
        let ipv4: u16 = fields.next().ok_or("missing IPv4 port")?.parse()?;
        let ipv6: u16 = fields.next().ok_or("missing IPv6 port")?.parse()?;
        let process_id = fields.next().ok_or("missing fixture process")?.parse()?;
        let descriptor = fields.next().ok_or("missing fixture descriptor")?.parse()?;
        let tls = fields.next().ok_or("missing TLS capability")?.parse()?;
        if marker.len() != 32 || !marker.bytes().all(|byte| byte.is_ascii_hexdigit()) || ipv4 == 0 {
            return Err("invalid fixture response".into());
        }
        let mut hosts = vec![("localhost", ipv4), ("127.0.0.1", ipv4)];
        if ipv6 != 0 {
            hosts.push(("[::1]", ipv6));
        } else {
            eprintln!("IPv6 skipped: remote loopback unavailable");
        }
        let route = Route::connect(&target, crate::route::Kind::Browser)?;
        let process = route.process.try_clone()?;
        let handles = [process.as_raw_handle()];
        let scenario = std::env::var("PORTHOLE_PAGE_BENCHMARK").unwrap_or_default();
        if scenario == "1" || scenario == "3" {
            measure_pages(route.port, &handles, marker, &hosts, scenario == "3")?;
        }
        session(route.port, "Porthole SSH test", &handles, |_, web| {
            for (host, port) in hosts {
                let url = format!("http://{host}:{port}/{marker}?test=1#fragment");
                let actual = navigate(web, &url)?;
                if actual.as_deref() != Some(&format!("{marker}:{host}")) {
                    return Err(format!("wrong page or failed navigation for {host}").into());
                }
                eprintln!("verified remote page via {host}");
            }
            let verified = Rc::new(Cell::new(false));
            let flag = verified.clone();
            let title = format!("verified-{marker}");
            let mut token = 0;
            unsafe {
                web.add_DocumentTitleChanged(
                    &DocumentTitleChangedEventHandler::create(Box::new(move |web, _| {
                        if let Some(web) = web {
                            let mut value = PWSTR::null();
                            web.DocumentTitle(&mut value)?;
                            if take_pwstr(value) == title {
                                flag.set(true);
                            }
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
            }
            navigate(web, &format!("http://127.0.0.1:{ipv4}/{marker}/redirect"))?;
            let check = pump(&handles, Some(Duration::from_secs(8)), || verified.get());
            unsafe {
                web.remove_DocumentTitleChanged(token)?;
            }
            check?;
            eprintln!("verified redirect, cross-port cookie, WebSocket and SSE");
            check_download(web, ipv4, marker, &handles)?;
            check_untrusted_https(web, tls, marker)?;
            drop(route);
            let error = pump(&handles, Some(Duration::from_secs(3)), || false).unwrap_err();
            if !error.to_string().contains("SSH 已断开") {
                return Err(error);
            }
            Ok(())
        })?;
        if unsafe { WaitForSingleObject(process.as_raw_handle(), 3000) } != WAIT_OBJECT_0 {
            return Err("SSH route did not exit".into());
        }
        let retry = Route::connect(&target, crate::route::Kind::Browser)?;
        session(
            retry.port,
            "Porthole reconnect",
            &[retry.process.as_raw_handle()],
            |_, web| {
                let url = format!("http://localhost:{ipv4}/{marker}?test=1#fragment");
                if navigate(web, &url)?.as_deref() != Some(&format!("{marker}:localhost")) {
                    return Err("reconnection did not reach the remote fixture".into());
                }
                Ok(())
            },
        )?;
        drop(retry);
        eprintln!("verified active route loss and explicit reconnect");
        let kind = crate::route::Kind::Local("localhost", ipv4);
        let forward = Route::connect(&target, kind)?;
        let forwarded = forward.process.try_clone()?;
        for address in ["127.0.0.1", "::1"] {
            let mut stream = TcpStream::connect_timeout(
                &std::net::SocketAddr::new(address.parse()?, forward.port),
                Duration::from_secs(3),
            )?;
            stream.set_read_timeout(Some(Duration::from_secs(5)))?;
            write!(
                stream,
                "GET /{marker}?test=1 HTTP/1.0\r\nHost: localhost\r\n\r\n"
            )?;
            let mut response = String::new();
            stream.take(4096).read_to_string(&mut response)?;
            if !response.contains(marker) {
                return Err("wrong single-port response".into());
            }
            eprintln!("verified SSH -L on {address}");
        }
        drop(forward);
        if unsafe { WaitForSingleObject(forwarded.as_raw_handle(), 3000) } != WAIT_OBJECT_0 {
            return Err("single-port forward did not exit".into());
        }
        if core_test == "fixture" {
            crate::preview::verify_fixture(&target, process_id, descriptor)?;
        } else {
            eprintln!("Core preview skipped: run build.ps1 inside Herdr App");
        }
        check_managed_window(&target, ipv4, marker)?;
        Ok(())
    })();
    drop(fixture.stdin.take());
    if unsafe { WaitForSingleObject(fixture.as_raw_handle(), 5000) } != WAIT_OBJECT_0 {
        let _ = fixture.kill();
    }
    let status = fixture.wait()?;
    reader.join().map_err(|_| "fixture reader failed")?;
    outcome?;
    if !status.success() {
        return Err("remote fixture did not exit cleanly".into());
    }
    eprintln!("Linux fixture exited");
    Ok(())
}

#[test]
#[ignore = "requires Windows WebView2"]
fn persisted_browser_data_is_scoped() -> Result<()> {
    let trap = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let port = trap.local_addr()?.port();
    let fixture = Fixture::start(port, "profile")?;
    let root = std::env::temp_dir().canonicalize()?;
    let folder = root.join(format!("porthole-test-profile-{}", std::process::id()));
    fs::create_dir(&folder)?;
    let url = format!("http://localhost:{port}/probe?test=1#fragment");
    for (profile, expected) in [
        ("one", "profile:localhost"),
        ("one", "restored:profile"),
        ("two", "profile:localhost"),
    ] {
        with_environment(
            fixture.port,
            "Persistent data test",
            &[],
            Some(&folder.join(profile)),
            |hwnd, env| {
                let page = tabs::Page::create(env, hwnd, &[])?;
                let actual = navigate(&page.events.web, &url)?;
                if actual.as_deref() != Some(expected) {
                    return Err(format!("expected {expected}, got {actual:?}").into());
                }
                Ok(())
            },
        )?;
    }
    if folder.canonicalize()?.parent() == Some(root.as_path()) {
        fs::remove_dir_all(folder)?;
    }
    Ok(())
}

fn measure_pages(
    proxy: u16,
    handles: &[HANDLE],
    marker: &str,
    hosts: &[(&str, u16)],
    three: bool,
) -> Result<()> {
    use std::{os::windows::process::CommandExt, process::Command, sync::mpsc};
    use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, GetCurrentThreadId};
    let mut library = crate::profile::Library::default();
    let started = Instant::now();
    with_environment(proxy, "Porthole benchmark", handles, None, |hwnd, env| {
        let mut deck = tabs::Deck::new(hwnd, env, handles, &mut library);
        let mut first = None;
        for index in 0..if three { 3 } else { 1 } {
            let (host, port) = hosts[index % hosts.len()];
            deck.add(input::page(&format!(
                "http://{host}:{port}/{marker}?test=1#fragment"
            ))?)?;
            deck.wait_for_title(&format!("{marker}:{host}"))?;
            first.get_or_insert(started.elapsed().as_millis());
        }
        let thread_id = unsafe { GetCurrentThreadId() };
        let (send, receive) = mpsc::channel();
        let first = first.unwrap().to_string();
        let task = thread::spawn(move || {
            let result=Command::new("pwsh.exe").args(["-NoProfile","-File","scripts/benchmark.ps1",
                "-Scenario",if three {"B06"}else{"B05"},"-Seconds","12","-Interval","1","-FirstPageMs",&first,
                "-Conditions","Hidden native WebView2 window with live OpenSSH dynamic route; includes test harness and fixture control SSH. No terminal interaction."])
                .creation_flags(CREATE_NO_WINDOW).output();
            let _ = send.send(result);
            unsafe {
                PostThreadMessageW(thread_id, WM_APP, 0, 0);
            }
        });
        let result = webview2_com::wait_with_pump(receive)??;
        task.join().map_err(|_| "measurement command failed")?;
        if !result.status.success() {
            return Err(String::from_utf8_lossy(&result.stderr).into_owned().into());
        }
        eprintln!("{}", String::from_utf8_lossy(&result.stdout));
        Ok(())
    })
}

#[test]
#[ignore = "Release-only WebView2 lifecycle measurement"]
fn stress_thirty_browser_cycles() -> Result<()> {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};
    let trap = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let port = trap.local_addr()?.port();
    let mut output =
        std::fs::File::create(std::env::temp_dir().join("porthole-browser-cycles.csv"))?;
    writeln!(output, "cycle,firstPageMs,releaseMs,handles")?;
    let mut samples = Vec::new();
    for iteration in 1..=30 {
        let fixture = Fixture::start(port, "stress")?;
        let started = Instant::now();
        let mut closing = None;
        let request = crate::renderer::Start {
            scope: None,
            port: fixture.port,
            ssh_pid: std::process::id(),
            title: "Porthole lifecycle test".to_owned(),
            profile: None,
            address: format!("http://localhost:{port}/probe?test=1#fragment"),
            colors: String::new(),
            probe: true,
        };
        crate::renderer::launch(request, &[], &Mailbox::new()?, |update| {
            if update.tabs == 1 && update.pid != 0 {
                closing = Some(Instant::now());
            }
        })?;
        let closing = closing.ok_or("renderer did not report the fixture")?;
        let elapsed = closing.elapsed().as_millis();
        drop(fixture);
        let mut count = 0;
        if unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut count) } == 0 {
            return Err(io::Error::last_os_error().into());
        }
        let first = closing.duration_since(started).as_millis();
        writeln!(output, "{iteration},{first},{elapsed},{count}")?;
        samples.push(count);
        if iteration % 5 == 0 {
            eprintln!("cycle {iteration}: first {first} ms, release {elapsed} ms, {count} handles");
        }
    }
    trap.set_nonblocking(true)?;
    assert_eq!(trap.accept().unwrap_err().kind(), io::ErrorKind::WouldBlock);
    if samples[29] > samples[4] + 10 {
        return Err("process handles grew after warm-up".into());
    }
    Ok(())
}
