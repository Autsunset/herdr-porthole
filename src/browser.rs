use crate::{
    Result,
    inbox::Mailbox,
    input,
    route::{Kind, wide},
};
use std::{
    cell::{Cell, RefCell},
    fs, io,
    path::Path,
    ptr::{null, null_mut},
    rc::Rc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::{
    Win32::{
        Foundation::{HWND as WindowHandle, RECT as Bounds},
        System::Com::*,
    },
    core::{Interface, PCWSTR, PWSTR},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::ScreenToClient},
    System::LibraryLoader::GetModuleHandleW,
    UI::{Controls::WM_MOUSELEAVE, HiDpi::*, Shell::ShellExecuteW, WindowsAndMessaging::*},
};

#[path = "actions.rs"]
mod actions;
#[path = "tabs.rs"]
mod tabs;
#[path = "toolbar.rs"]
mod toolbar;
pub use toolbar::set_colors;

thread_local! {
    static CONTROLLER: RefCell<Option<ICoreWebView2Controller>> = const { RefCell::new(None) };
    static CLOSING: Cell<bool> = const { Cell::new(false) };
    static BROWSER_EXITED: Cell<bool> = const { Cell::new(false) };
    static MINIMIZED: Cell<bool> = const { Cell::new(false) };
}

pub fn version() -> Result<String> {
    let mut version = PWSTR::null();
    unsafe { GetAvailableCoreWebView2BrowserVersionString(PCWSTR::null(), &mut version)? };
    Ok(take_pwstr(version))
}

fn resize_page(hwnd: HWND, controller: &ICoreWebView2Controller) {
    let mut rect = RECT::default();
    unsafe {
        if GetClientRect(hwnd, &mut rect) != 0 {
            let _ = controller.SetBounds(Bounds {
                left: 0,
                top: toolbar::height(hwnd).min(rect.bottom),
                right: rect.right,
                bottom: rect.bottom,
            });
        }
    }
}

fn memory_target(web: &ICoreWebView2, level: COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL) {
    unsafe {
        if let Ok(control) = web.cast::<ICoreWebView2_19>() {
            let _ = control.SetMemoryUsageTargetLevel(level);
        }
    }
}

// DWM can draw the caption buttons without reporting hits after maximization.
fn maximized_caption_button(hwnd: HWND, point: POINT) -> Option<LRESULT> {
    let mut window = RECT::default();
    let mut buttons = RECT::default();
    unsafe {
        if GetWindowRect(hwnd, &mut window) == 0
            || DwmGetWindowAttribute(
                hwnd,
                DWMWA_CAPTION_BUTTON_BOUNDS as u32,
                (&mut buttons as *mut RECT).cast(),
                size_of::<RECT>() as u32,
            ) < 0
        {
            return None;
        }
    }
    let x = point.x - window.left;
    let y = point.y - window.top;
    if !(buttons.left..buttons.right).contains(&x) || !(buttons.top..buttons.bottom).contains(&y) {
        return None;
    }
    let index = 3 * (x - buttons.left) / (buttons.right - buttons.left);
    Some([HTMINBUTTON, HTMAXBUTTON, HTCLOSE][index as usize] as LRESULT)
}

// Keep the native resize borders and DWM caption buttons. Only reclaim the title row.
unsafe fn frame_message(hwnd: HWND, message: u32, key: WPARAM, data: LPARAM) -> Option<LRESULT> {
    unsafe {
        let mut result = 0;
        if DwmDefWindowProc(hwnd, message, key, data, &mut result) != 0 {
            return Some(result);
        }
        match message {
            WM_NCCALCSIZE if key != 0 => {
                let params = data as *mut NCCALCSIZE_PARAMS;
                let top = (*params).rgrc[0].top;
                DefWindowProcW(hwnd, message, key, data);
                let dpi = GetDpiForWindow(hwnd);
                let inset = if IsZoomed(hwnd) != 0 {
                    GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi)
                        + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
                } else {
                    0
                };
                (*params).rgrc[0].top = top + inset;
                Some(0)
            }
            WM_NCHITTEST => {
                let mut point = POINT {
                    x: data as i16 as i32,
                    y: (data >> 16) as i16 as i32,
                };
                let maximized = IsZoomed(hwnd) != 0;
                if maximized && let Some(button) = maximized_caption_button(hwnd, point) {
                    return Some(button);
                }
                let default = DefWindowProcW(hwnd, message, key, data);
                if default != HTCLIENT as isize {
                    return Some(default);
                }
                ScreenToClient(hwnd, &mut point);
                if !maximized && point.y < 5 * GetDpiForWindow(hwnd) as i32 / 96 {
                    return Some(HTTOP as isize);
                }
                if toolbar::caption(hwnd, point.x, point.y) {
                    return Some(HTCAPTION as isize);
                }
                Some(default)
            }
            _ => None,
        }
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    key: WPARAM,
    data: LPARAM,
) -> LRESULT {
    unsafe {
        if GetWindowLongPtrW(hwnd, GWLP_USERDATA) != 0
            && let Some(result) = frame_message(hwnd, message, key, data)
        {
            return result;
        }
        match message {
            WM_CLOSE => CLOSING.set(true),
            WM_GETMINMAXINFO => {
                let limits = &mut *(data as *mut MINMAXINFO);
                limits.ptMinTrackSize.x = 480 * GetDpiForWindow(hwnd) as i32 / 96;
            }
            WM_COMMAND => toolbar::command(hwnd, key),
            WM_SETFOCUS if CONTROLLER.with_borrow(Option::is_none) => {
                let address = GetDlgItem(hwnd, toolbar::ADDRESS as i32);
                if !address.is_null() {
                    windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(address);
                }
            }
            WM_ACTIVATE if GetWindowLongPtrW(hwnd, GWLP_USERDATA) != 0 => {
                toolbar::extend_frame(hwnd, GetDpiForWindow(hwnd));
                return DefWindowProcW(hwnd, message, key, data);
            }
            WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MBUTTONDOWN | WM_MBUTTONUP | WM_MOUSEMOVE
            | WM_MOUSELEAVE | WM_CAPTURECHANGED | WM_CANCELMODE => {
                toolbar::pointer(hwnd, message, data)
            }
            WM_TIMER => toolbar::tick(hwnd, key),
            WM_ERASEBKGND | WM_DRAWITEM | WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
                return toolbar::paint(hwnd, message, key, data);
            }
            WM_SIZE => {
                let minimized = key == SIZE_MINIMIZED as usize;
                let changed = MINIMIZED.replace(minimized) != minimized;
                if !minimized {
                    toolbar::layout(hwnd);
                }
                if let Some(controller) = CONTROLLER.with_borrow(Clone::clone) {
                    if !minimized {
                        resize_page(hwnd, &controller);
                    }
                    if changed {
                        let _ = controller.SetIsVisible(!minimized);
                        if let Ok(web) = controller.CoreWebView2() {
                            let target = if minimized {
                                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
                            } else {
                                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
                            };
                            memory_target(&web, target);
                        }
                    }
                }
            }
            WM_MOVE => {
                if let Some(controller) = CONTROLLER.with_borrow(Clone::clone) {
                    let _ = controller.NotifyParentWindowPositionChanged();
                }
            }
            WM_DPICHANGED => {
                let dpi = (key & 0xffff) as u32;
                if GetWindowLongPtrW(hwnd, GWLP_USERDATA) != 0 {
                    toolbar::extend_frame(hwnd, dpi);
                }
                toolbar::font(hwnd, dpi as i32);
                Window::icons(hwnd, dpi);
                let rect = &*(data as *const RECT);
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
            _ => return DefWindowProcW(hwnd, message, key, data),
        }
        0
    }
}

struct Window(HWND);

impl Window {
    fn icons(hwnd: HWND, dpi: u32) {
        unsafe {
            let module = GetModuleHandleW(null());
            for (slot, metric) in [(ICON_SMALL, SM_CXSMICON), (ICON_BIG, SM_CXICON)] {
                let size = GetSystemMetricsForDpi(metric, dpi);
                let icon = LoadImageW(
                    module,
                    std::ptr::without_provenance(1),
                    IMAGE_ICON,
                    size,
                    size,
                    LR_SHARED,
                );
                if !icon.is_null() {
                    SendMessageW(hwnd, WM_SETICON, slot as usize, icon as isize);
                }
            }
        }
    }

    fn create(title: &str, external: bool) -> Result<Self> {
        CLOSING.set(false);
        MINIMIZED.set(false);
        unsafe {
            let class = wide("Porthole.Browser");
            let module = GetModuleHandleW(null());
            let definition = WNDCLASSW {
                hInstance: module,
                hIcon: LoadIconW(module, std::ptr::without_provenance(1)),
                lpszClassName: class.as_ptr(),
                lpfnWndProc: Some(window_proc),
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                ..Default::default()
            };
            if RegisterClassW(&definition) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(io::Error::last_os_error().into());
            }
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                wide(title).as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                if external { 700 } else { 1024 },
                if external { 90 } else { 760 },
                null_mut(),
                null_mut(),
                module,
                null(),
            );
            if hwnd.is_null() {
                return Err(io::Error::last_os_error().into());
            }
            let window = Self(hwnd);
            Self::icons(hwnd, GetDpiForWindow(hwnd));
            if !external && toolbar::extend_frame(hwnd, GetDpiForWindow(hwnd)) {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 1);
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
            toolbar::create(hwnd, external, title)?;
            Ok(window)
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
            toolbar::reset();
        }
    }
}

fn pump(handles: &[HANDLE], timeout: Option<Duration>, ready: impl Fn() -> bool) -> Result<()> {
    dispatch(handles, timeout, ready, None, |_| Ok(()))
}

fn dispatch(
    handles: &[HANDLE],
    timeout: Option<Duration>,
    ready: impl Fn() -> bool,
    inbox: Option<&Mailbox>,
    mut request: impl FnMut(url::Url) -> Result<()>,
) -> Result<()> {
    let deadline = timeout.map(|limit| Instant::now() + limit);
    let mut events = handles.to_vec();
    if let Some(server) = &inbox {
        events.push(server.event());
    }
    loop {
        if ready() {
            return Ok(());
        }
        let remaining = if let Some(end) = deadline {
            let Some(left) = end.checked_duration_since(Instant::now()) else {
                return Err("等待 WebView2 超时".into());
            };
            left.as_millis().max(1) as u32
        } else {
            u32::MAX
        };
        unsafe {
            let count = events.len() as u32;
            let result = MsgWaitForMultipleObjectsEx(
                count,
                events.as_ptr(),
                remaining,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            );
            if result == WAIT_FAILED {
                return Err(io::Error::last_os_error().into());
            }
            if result == WAIT_TIMEOUT {
                return Err("等待 WebView2 超时".into());
            }
            if result < count {
                if result as usize == handles.len()
                    && let Some(server) = inbox
                {
                    if let Some(page) = server.receive() {
                        request(page)?;
                    }
                    continue;
                }
                return Err(if result == 0 {
                    "SSH 已断开，已关闭远程页面"
                } else {
                    "已取消"
                }
                .into());
            }
            let mut message = MSG::default();
            if PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                if message.message == WM_QUIT {
                    return Err("窗口已退出".into());
                }
                if message.hwnd.is_null() && message.message == actions::FINISHED {
                    tabs::emit(tabs::Action::Update);
                    continue;
                }
                if toolbar::key_message(&message) {
                    continue;
                }
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
}

fn environment(
    path: &Path,
    port: Option<u16>,
    handles: &[HANDLE],
) -> Result<ICoreWebView2Environment> {
    let options = CoreWebView2EnvironmentOptions::default();
    if let Some(port) = port {
        unsafe {
            options.set_additional_browser_arguments(format!(
                "--proxy-server=socks5://127.0.0.1:{port} --proxy-bypass-list=<-loopback> \
             --disable-quic --force-webrtc-ip-handling-policy=disable_non_proxied_udp \
             --host-resolver-rules=\"MAP * ~NOTFOUND, EXCLUDE 127.0.0.1\""
            ));
        }
    }
    let options: ICoreWebView2EnvironmentOptions = options.into();
    let result = Rc::new(RefCell::new(None));
    let output = result.clone();
    let callback = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
        move |status, environment| {
            output.replace(Some(status.map(|()| environment)));
            Ok(())
        },
    ));
    let path = path.to_str().ok_or("无效的 WebView2 数据目录")?;
    let directory = path
        .strip_prefix(r"\\?\")
        .filter(|plain| plain.as_bytes().get(1) == Some(&b':'))
        .unwrap_or(path);
    unsafe {
        CreateCoreWebView2EnvironmentWithOptions(
            PCWSTR::null(),
            PCWSTR(wide(directory).as_ptr()),
            &options,
            &callback,
        )?;
    }
    pump(handles, Some(Duration::from_secs(20)), || {
        result.borrow().is_some()
    })?;
    Ok(result
        .take()
        .ok_or("环境初始化已取消")??
        .ok_or("WebView2 环境不可用")?)
}

struct Controller(ICoreWebView2Controller);

impl Drop for Controller {
    fn drop(&mut self) {
        if CONTROLLER.with_borrow(|active| active.as_ref() == Some(&self.0)) {
            CONTROLLER.take();
        }
        unsafe {
            let _ = self.0.Close();
        }
    }
}

fn attach(
    environment: &ICoreWebView2Environment,
    hwnd: HWND,
    handles: &[HANDLE],
) -> Result<Controller> {
    let result = Rc::new(RefCell::new(None));
    let output = result.clone();
    let callback = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
        move |status, controller| {
            output.replace(Some(status.map(|()| controller.map(Controller))));
            Ok(())
        },
    ));
    unsafe {
        environment.CreateCoreWebView2Controller(WindowHandle(hwnd), &callback)?;
    }
    pump(handles, Some(Duration::from_secs(20)), || {
        result.borrow().is_some()
    })?;
    let controller = result
        .take()
        .ok_or("控制器初始化已取消")??
        .ok_or("控制器不可用")?;
    CONTROLLER.set(Some(controller.0.clone()));
    BROWSER_EXITED.set(false);
    resize_page(hwnd, &controller.0);
    Ok(controller)
}

struct Apartment;

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

fn with_environment(
    port: impl Into<Option<u16>>,
    title: &str,
    handles: &[HANDLE],
    storage: Option<&Path>,
    run: impl FnOnce(HWND, &ICoreWebView2Environment) -> Result<()>,
) -> Result<()> {
    if std::env::vars_os().any(|(key, _)| {
        key.to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("WEBVIEW2_")
    }) {
        return Err("检测到外部 WebView2 环境覆盖，拒绝启动实验路由".into());
    }
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    }
    let _apartment = Apartment;
    let window = Window::create(title, false)?;
    let root = std::env::temp_dir().canonicalize()?;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let path = if let Some(storage) = storage {
        storage.to_owned()
    } else {
        let path = root.join(format!("porthole-{}-{stamp}", std::process::id()));
        fs::create_dir(&path)?;
        path
    };
    let environment = environment(&path, port.into(), handles)?;
    let lifecycle: ICoreWebView2Environment5 = environment.cast()?;
    // Until the first controller attaches, a window of draft tabs has no browser to wait for.
    BROWSER_EXITED.set(true);
    let mut exit_token = 0;
    unsafe {
        lifecycle.add_BrowserProcessExited(
            &BrowserProcessExitedEventHandler::create(Box::new(move |_, _| {
                BROWSER_EXITED.set(true);
                Ok(())
            })),
            &mut exit_token,
        )?;
    }
    let outcome = run(window.0, &environment);
    CONTROLLER.take();
    tabs::reset();
    let shutdown = pump(&[], Some(Duration::from_secs(6)), || BROWSER_EXITED.get());
    unsafe {
        lifecycle.remove_BrowserProcessExited(exit_token)?;
    }
    drop(lifecycle);
    drop(environment);
    if storage.is_none()
        && shutdown.is_ok()
        && path.canonicalize()?.parent() == Some(root.as_path())
    {
        fs::remove_dir_all(&path)?;
    }
    shutdown.and(outcome)
}

#[cfg(test)]
fn session(
    port: u16,
    title: &str,
    handles: &[HANDLE],
    run: impl FnOnce(HWND, &ICoreWebView2) -> Result<()>,
) -> Result<()> {
    with_environment(port, title, handles, None, |hwnd, env| {
        let page = tabs::Page::create(env, hwnd, handles)?;
        run(hwnd, &page.events.web)
    })
}

pub fn open(
    remote: Option<&crate::renderer::Start>,
    handles: &[HANDLE],
    url: &url::Url,
    inbox: &Mailbox,
    profile: Option<&crate::profile::Profile>,
    mut report: impl FnMut(u32, Option<url::Url>, u32),
) -> Result<()> {
    let path = profile.map(|item| item.path());
    let mut library = match profile {
        Some(store) => store.load()?,
        None => Default::default(),
    };
    let local_title = if profile.is_some() {
        "Porthole  ·  本机  ·  保留登录"
    } else {
        "Porthole  ·  本机  ·  临时浏览"
    };
    let result = with_environment(
        remote.map(|start| start.port),
        remote.map_or(local_title, |start| start.title.as_str()),
        handles,
        path.as_deref(),
        |hwnd, environment| {
            let mut deck = tabs::Deck::new(hwnd, environment, handles, &mut library);
            deck.bind(remote.and_then(|start| start.scope.clone()));
            deck.add(url.clone())?;
            if remote.is_some_and(|start| start.probe && start.scope.is_none()) {
                return deck.probe(&mut report);
            }
            if !remote.is_some_and(|start| start.probe) {
                unsafe {
                    ShowWindow(hwnd, SW_SHOWNORMAL);
                }
                if url.as_str() == "about:blank" {
                    toolbar::draft(hwnd, "");
                }
            }
            let outcome = deck.run(inbox, report);
            unsafe {
                ShowWindow(hwnd, SW_HIDE);
            }
            outcome
        },
    );
    if let Some(store) = profile {
        store.save(&library)?;
    }
    result
}

pub fn system(page: &url::Url) -> Result<()> {
    use windows_sys::Win32::UI::Shell::{
        ASSOCF_IS_PROTOCOL, ASSOCSTR_EXECUTABLE, AssocQueryStringW,
    };
    if page.as_str() == "about:blank" {
        // Windows associates the browser with HTTPS, not with the about: scheme.
        let mut path = vec![0u16; 32768];
        let mut len = path.len() as u32;
        let status = unsafe {
            AssocQueryStringW(
                ASSOCF_IS_PROTOCOL,
                ASSOCSTR_EXECUTABLE,
                wide("https").as_ptr(),
                wide("open").as_ptr(),
                path.as_mut_ptr(),
                &mut len,
            )
        };
        if status != 0 || len < 2 {
            return Err("无法识别系统默认浏览器，请输入网址后打开".into());
        }
        let path = String::from_utf16(&path[..len as usize - 1])?;
        std::process::Command::new(path)
            .arg("about:blank")
            .spawn()?;
    } else if unsafe {
        ShellExecuteW(
            null_mut(),
            wide("open").as_ptr(),
            wide(page.as_str()).as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        ) as isize
    } <= 32
    {
        return Err("无法打开系统默认浏览器".into());
    }
    Ok(())
}

pub fn external(
    port: u16,
    target: &str,
    handles: &[HANDLE],
    page: url::Url,
    inbox: &Mailbox,
) -> Result<()> {
    let kind = Kind::local(&page)?;
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let title = format!("Porthole  ·  {target}  ·  本地转发 {port}  ·  关闭此窗后按设置回收");
    let window = Window::create(&title, true)?;
    let launch = |mut url: url::Url| -> Result<()> {
        if Kind::local(&url)? != kind {
            return Err("转发目标不一致".into());
        }
        url.set_port(Some(port)).map_err(|_| "无效的本地端口")?;
        let address = wide(url.as_str());
        unsafe {
            SetWindowTextW(
                GetDlgItem(window.0, toolbar::ADDRESS as i32),
                address.as_ptr(),
            );
        }
        system(&url)
    };
    unsafe {
        ShowWindow(window.0, SW_SHOWNOACTIVATE);
    }
    launch(page)?;
    dispatch(handles, None, || CLOSING.get(), Some(inbox), launch)
}

#[cfg(test)]
#[path = "probe.rs"]
mod probe;
