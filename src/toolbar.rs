use super::tabs::{self, Action};
use super::{CONTROLLER, Result, input, wide};
use std::{cell::Cell, io, ptr::null_mut, rc::Rc};
#[path = "strip.rs"]
mod strip;
use strip::HEIGHT as STRIP;
pub use strip::{strip, tab_click};
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::core::{BOOL, PCWSTR, PWSTR};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::{
        Controls::{
            DRAWITEMSTRUCT, EM_SETLIMITTEXT, EM_SETSEL, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED,
        },
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::*,
        WindowsAndMessaging::*,
    },
};

const BACK: usize = 101;
const FORWARD: usize = 102;
const RELOAD: usize = 103;
pub(super) const ADDRESS: usize = 104;
const GO: usize = 105;
const SELECT: usize = 106;
const REFRESH: usize = 107;
const RESTORE: usize = 108;
const CLOSE: usize = 109;
const DEVTOOLS: usize = 110;
const STAR: usize = 111;
const BOOKMARKS: usize = 112;
const HISTORY: usize = 113;
const NEW: usize = 114;
const NEXT: usize = 115;
const PREVIOUS: usize = 116;
const LARGER: usize = 117;
const SMALLER: usize = 118;
const ACTUAL: usize = 119;
const MORE: usize = 120;
const DOWNLOADS: usize = 121;
const BUTTONS: [usize; 8] = [BACK, FORWARD, RELOAD, GO, STAR, BOOKMARKS, HISTORY, MORE];

thread_local! {
    static FONT: Cell<HFONT> = const { Cell::new(null_mut()) };
    static LOADING: Cell<bool> = const { Cell::new(false) };
    static PALETTE: Cell<[u32; 5]> = const { Cell::new([0; 5]) };
}

fn luminosity(color: u32) -> f32 {
    let channel = |shift: u32| {
        let value = ((color >> shift) & 255) as f32 / 255.;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(0) + 0.7152 * channel(8) + 0.0722 * channel(16)
}

fn contrast(first: u32, second: u32) -> f32 {
    let first = luminosity(first) + 0.05;
    let second = luminosity(second) + 0.05;
    first.max(second) / first.min(second)
}

fn palette(raw: &str) -> [u32; 5] {
    let mut colors = [0x242120, 0xf4f1ef, 0x353231, 0xecbb8a, 0xa7a09b];
    for (index, text) in raw.split(',').take(5).enumerate() {
        let text = text.trim_start_matches('#');
        if matches!(text.len(), 6 | 8) && text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            let alpha = u32::from_str_radix(&text[6..], 16).unwrap_or(255);
            let rgb = u32::from_str_radix(&text[..6], 16).unwrap().swap_bytes() >> 8;
            let base = colors[0];
            colors[index] = [0, 8, 16]
                .into_iter()
                .map(|shift| {
                    let channel = |color: u32| (color >> shift) & 255u32;
                    ((channel(rgb) * alpha + channel(base) * (255 - alpha) + 127) / 255) << shift
                })
                .sum();
        }
    }
    let fallback = if luminosity(colors[0]) > 0.179 {
        0
    } else {
        0xffffff
    };
    for index in [1, 3, 4] {
        if contrast(colors[0], colors[index]) < if index == 1 { 4.5 } else { 3.0 } {
            colors[index] = fallback;
        }
    }
    if contrast(colors[2], colors[1]) < 4.5 || contrast(colors[2], colors[0]) < 1.05 {
        colors[2] = if luminosity(colors[1]) < 0.18 {
            0xffffff
        } else {
            0x191715
        };
        if contrast(colors[2], colors[1]) < 4.5 {
            colors[2] = colors[0];
        }
    }
    colors
}

fn control(hwnd: HWND, id: usize) -> HWND {
    unsafe { GetDlgItem(hwnd, id as i32) }
}

pub fn set_colors(raw: &str) {
    PALETTE.set(palette(raw));
}

pub fn create(hwnd: HWND, external: bool) -> Result<()> {
    if PALETTE.get() == [0; 5] {
        set_colors("");
    }
    LOADING.set(false);
    for (id, label) in [
        (BACK, "←"),
        (FORWARD, "→"),
        (RELOAD, "刷新"),
        (ADDRESS, ""),
        (GO, "前往"),
        (STAR, "☆"),
        (BOOKMARKS, "收藏"),
        (HISTORY, "历史"),
        (MORE, "…"),
    ] {
        if external && id != ADDRESS {
            continue;
        }
        let (class, style) = if id == ADDRESS {
            ("EDIT", ES_AUTOHSCROLL)
        } else {
            ("BUTTON", BS_OWNERDRAW)
        };
        unsafe {
            let item = CreateWindowExW(
                0,
                wide(class).as_ptr(),
                wide(label).as_ptr(),
                WS_VISIBLE
                    | WS_CHILD
                    | WS_TABSTOP
                    | style as u32
                    | if external { ES_READONLY as u32 } else { 0 },
                0,
                0,
                0,
                0,
                hwnd,
                id as HMENU,
                null_mut(),
                std::ptr::null(),
            );
            if item.is_null() {
                return Err(io::Error::last_os_error().into());
            }
            if matches!(id, BACK | FORWARD) {
                EnableWindow(item, 0);
            }
            if id == ADDRESS {
                SendMessageW(item, EM_SETLIMITTEXT, 8192, 0);
            }
        }
    }
    font(hwnd, unsafe { GetDpiForWindow(hwnd) } as i32);
    layout(hwnd);
    Ok(())
}

pub fn font(hwnd: HWND, dpi: i32) {
    unsafe {
        let next = CreateFontW(
            -((14 * dpi + 48) / 96),
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            CLEARTYPE_QUALITY as u32,
            0,
            wide("Microsoft YaHei UI").as_ptr(),
        );
        if next.is_null() {
            return;
        }
        for id in BUTTONS.into_iter().chain([ADDRESS]) {
            SendMessageW(control(hwnd, id), WM_SETFONT, next as usize, 1);
        }
        let old = FONT.replace(next);
        if !old.is_null() {
            DeleteObject(old);
        }
    }
}

pub fn reset() {
    strip::reset();
    let old = FONT.replace(null_mut());
    if !old.is_null() {
        unsafe {
            DeleteObject(old);
        }
    }
}

pub fn layout(hwnd: HWND) -> i32 {
    unsafe {
        let mut rect = RECT::default();
        GetClientRect(hwnd, &mut rect);
        let dpi = GetDpiForWindow(hwnd) as i32;
        let px = |value: i32| (value * dpi + 48) / 96;
        let height = px(STRIP + 40);
        if control(hwnd, BACK).is_null() {
            MoveWindow(
                control(hwnd, ADDRESS),
                px(8),
                px(10),
                (rect.right - px(16)).max(1),
                px(24),
                1,
            );
            return height;
        }
        for (id, left, width) in [
            (BACK, px(4), px(32)),
            (FORWARD, px(36), px(32)),
            (RELOAD, px(68), px(50)),
            (GO, rect.right - px(218), px(48)),
            (STAR, rect.right - px(170), px(32)),
            (BOOKMARKS, rect.right - px(138), px(50)),
            (HISTORY, rect.right - px(88), px(50)),
            (MORE, rect.right - px(38), px(34)),
        ] {
            MoveWindow(control(hwnd, id), left, px(STRIP + 4), width, px(32), 1);
        }
        MoveWindow(
            control(hwnd, ADDRESS),
            px(130),
            px(STRIP + 10),
            (rect.right - px(360)).max(1),
            px(22),
            1,
        );
        let strip = RECT {
            bottom: height,
            ..rect
        };
        InvalidateRect(hwnd, &strip, 1);
        height
    }
}

pub fn paint(hwnd: HWND, message: u32, key: WPARAM, data: LPARAM) -> LRESULT {
    let [background, foreground, field, accent, muted] = PALETTE.get();
    unsafe {
        let brush = GetStockObject(DC_BRUSH);
        if matches!(message, WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC) {
            let dc = key as HDC;
            SetTextColor(dc, foreground);
            SetBkColor(dc, field);
            SetDCBrushColor(dc, field);
            return brush as isize;
        }
        if message == WM_ERASEBKGND {
            let dc = key as HDC;
            let mut rect = RECT::default();
            GetClientRect(hwnd, &mut rect);
            let px = |n: i32| (n * GetDpiForWindow(hwnd) as i32 + 48) / 96;
            if control(hwnd, BACK).is_null() {
                SetDCBrushColor(dc, field);
                FillRect(dc, &rect, brush);
                return 1;
            }
            if CONTROLLER.with_borrow(Option::is_none) {
                SetDCBrushColor(dc, field);
                FillRect(dc, &rect, brush);
                let mut hint = rect;
                hint.top = px(STRIP + 40);
                SetTextColor(dc, muted);
                SetBkMode(dc, TRANSPARENT as i32);
                DrawTextW(
                    dc,
                    wide("输入远程地址后按 Enter").as_ptr(),
                    -1,
                    &mut hint,
                    DT_SINGLELINE | DT_CENTER | DT_VCENTER,
                );
            }
            rect.bottom = px(STRIP + 40);
            SetDCBrushColor(dc, background);
            FillRect(dc, &rect, brush);
            strip::draw(hwnd, dc, rect.right);
            let input = RECT {
                left: px(122),
                top: px(STRIP + 5),
                right: rect.right - px(222),
                bottom: px(STRIP + 35),
            };
            SetDCBrushColor(dc, field);
            FillRect(dc, &input, brush);
            if LOADING.get() {
                rect.top = rect.bottom - px(2);
                SetDCBrushColor(dc, accent);
                FillRect(dc, &rect, brush);
            }
            return 1;
        }
        let item = &*(data as *const DRAWITEMSTRUCT);
        let dc = item.hDC;
        let saved = SaveDC(dc);
        let active = item.itemState & (ODS_SELECTED | ODS_FOCUS) != 0;
        SetDCBrushColor(dc, if active { field } else { background });
        FillRect(dc, &item.rcItem, brush);
        SetBkMode(dc, TRANSPARENT as i32);
        SelectObject(dc, FONT.get());
        let ink = if item.itemState & ODS_DISABLED != 0 {
            muted
        } else if item.CtlID as usize == GO || item.CtlID as usize == STAR && strip::saved() {
            accent
        } else {
            foreground
        };
        SetTextColor(dc, ink);
        let mut label = [0u16; 32];
        let len = GetWindowTextW(item.hwndItem, label.as_mut_ptr(), label.len() as i32);
        let mut rect = item.rcItem;
        DrawTextW(
            dc,
            label.as_ptr(),
            len,
            &mut rect,
            DT_SINGLELINE | DT_CENTER | DT_VCENTER,
        );
        RestoreDC(dc, saved);
        1
    }
}

pub fn loading(hwnd: HWND, value: bool) {
    if LOADING.replace(value) != value {
        unsafe {
            let reload = control(hwnd, RELOAD);
            SetWindowTextW(reload, wide(if value { "停止" } else { "刷新" }).as_ptr());
            InvalidateRect(reload, std::ptr::null(), 1);
            InvalidateRect(hwnd, std::ptr::null(), 1);
        }
    }
}

fn sync_address(hwnd: HWND, web: &ICoreWebView2) -> windows::core::Result<()> {
    unsafe {
        let mut value = PWSTR::null();
        web.Source(&mut value)?;
        let url = take_pwstr(value);
        let address = if input::page(&url).is_ok() {
            url.as_str()
        } else {
            ""
        };
        SetWindowTextW(control(hwnd, ADDRESS), wide(address).as_ptr());
    }
    Ok(())
}

fn shortcut(key: u32) -> Option<usize> {
    let down = |code: u16| unsafe { GetKeyState(code as i32) < 0 };
    if down(VK_SHIFT) && down(VK_CONTROL) && key as u16 == VK_TAB {
        return Some(PREVIOUS);
    }
    if down(VK_SHIFT) && key as u16 != VK_OEM_PLUS {
        return None;
    }
    match (down(VK_CONTROL), down(VK_MENU), key as u16) {
        (true, false, VK_L) => Some(SELECT),
        (true, false, VK_R) | (false, false, VK_F5) => Some(REFRESH),
        (true, false, VK_W) => Some(CLOSE),
        (true, false, VK_T) => Some(NEW),
        (true, false, VK_TAB) => Some(NEXT),
        (true, false, VK_D) => Some(STAR),
        (true, false, VK_H) => Some(HISTORY),
        (true, false, VK_J) => Some(DOWNLOADS),
        (false, true, VK_F) => Some(MORE),
        (true, false, VK_OEM_PLUS | VK_ADD) => Some(LARGER),
        (true, false, VK_OEM_MINUS | VK_SUBTRACT) => Some(SMALLER),
        (true, false, VK_0 | VK_NUMPAD0) => Some(ACTUAL),
        (false, true, VK_LEFT) => Some(BACK),
        (false, true, VK_RIGHT) => Some(FORWARD),
        (false, false, VK_F12) => Some(DEVTOOLS),
        _ => None,
    }
}

pub fn key_message(message: &MSG) -> bool {
    if !matches!(message.message, WM_KEYDOWN | WM_SYSKEYDOWN) {
        return false;
    }
    unsafe {
        let hwnd = GetParent(message.hwnd);
        if control(hwnd, BACK).is_null() {
            return false;
        }
        if hwnd.is_null()
            || !BUTTONS
                .into_iter()
                .chain([ADDRESS])
                .any(|id| control(hwnd, id) == message.hwnd)
        {
            return false;
        }
        let action = match message.wParam as u16 {
            VK_RETURN if message.hwnd == control(hwnd, ADDRESS) => Some(GO),
            VK_ESCAPE if message.hwnd == control(hwnd, ADDRESS) => Some(RESTORE),
            _ => shortcut(message.wParam as u32),
        };
        if let Some(action) = action {
            command(hwnd, action);
            return true;
        }
    }
    false
}

pub fn command(hwnd: HWND, id: usize) {
    let action = match id {
        ADDRESS => return,
        NEW => Some(Action::Draft),
        CLOSE => Some(Action::Close),
        NEXT | PREVIOUS => Some(Action::Cycle(id == PREVIOUS)),
        STAR => Some(Action::Bookmark),
        MORE => Some(Action::Tools),
        DOWNLOADS => Some(Action::Downloads),
        HISTORY | BOOKMARKS => Some(Action::Menu(id == HISTORY)),
        _ => None,
    };
    if let Some(action) = action {
        tabs::emit(action);
        return;
    }
    let edit = control(hwnd, ADDRESS);
    if id == SELECT {
        unsafe {
            SetFocus(edit);
            SendMessageW(edit, EM_SETSEL, 0, -1);
        }
        return;
    }
    let mut address = None;
    if id == GO {
        let mut text = [0u16; 8193];
        let len = unsafe { GetWindowTextW(edit, text.as_mut_ptr(), text.len() as i32) };
        let raw = String::from_utf16_lossy(&text[..len as usize]);
        match input::page(raw.trim()) {
            Ok(page) => address = Some(page),
            Err(_) => {
                command(hwnd, SELECT);
                return;
            }
        }
    }
    let Some(controller) = CONTROLLER.with_borrow(Clone::clone) else {
        if let Some(page) = address {
            tabs::emit(Action::New(page));
        }
        if id == RESTORE {
            tabs::emit(Action::Close);
        }
        return;
    };
    unsafe {
        let Ok(web) = controller.CoreWebView2() else {
            return;
        };
        let result = match id {
            BACK => web.GoBack(),
            FORWARD => web.GoForward(),
            RELOAD if LOADING.get() => web.Stop(),
            RELOAD | REFRESH => web.Reload(),
            DEVTOOLS => web.OpenDevToolsWindow(),
            RESTORE => sync_address(hwnd, &web),
            GO => web.Navigate(PCWSTR(wide(address.unwrap().as_str()).as_ptr())),
            LARGER | SMALLER | ACTUAL => {
                let mut zoom = 1.;
                let _ = controller.ZoomFactor(&mut zoom);
                let next = match id {
                    LARGER => zoom * 1.1,
                    SMALLER => zoom / 1.1,
                    _ => 1.,
                };
                controller.SetZoomFactor(next.clamp(0.25, 5.))
            }
            _ => return,
        };
        if result.is_ok() {
            let _ = controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
        }
    }
}

pub fn tools(hwnd: HWND, local: bool, busy: bool) -> Option<Action> {
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return None;
        }
        let disabled = if !local || busy {
            MF_GRAYED
        } else {
            MF_ENABLED
        };
        for (id, label, flags) in [
            (1, "复制原始地址", MF_ENABLED),
            (2, "固定转发并复制本地地址", disabled),
            (3, "系统浏览器打开（单端口）", disabled),
            (0, "", MF_SEPARATOR),
            (4, "下载\tCtrl+J", MF_ENABLED),
            (5, "开发者工具\tF12", MF_ENABLED),
            (0, "", MF_SEPARATOR),
            (6, "放大\tCtrl++", MF_ENABLED),
            (7, "缩小\tCtrl+-", MF_ENABLED),
            (8, "重置缩放\tCtrl+0", MF_ENABLED),
        ] {
            AppendMenuW(menu, MF_STRING | flags, id, wide(label).as_ptr());
        }
        let mut rect = RECT::default();
        GetWindowRect(control(hwnd, MORE), &mut rect);
        let choice = TrackPopupMenu(
            menu,
            TPM_RIGHTALIGN | TPM_RETURNCMD | TPM_NONOTIFY,
            rect.right,
            rect.bottom,
            0,
            hwnd,
            null_mut(),
        );
        DestroyMenu(menu);
        match choice {
            1 => return Some(Action::Copy),
            2 | 3 => return Some(Action::Share(choice == 3)),
            4 => return Some(Action::Downloads),
            5 => command(hwnd, DEVTOOLS),
            6 => command(hwnd, LARGER),
            7 => command(hwnd, SMALLER),
            8 => command(hwnd, ACTUAL),
            _ => (),
        }
        None
    }
}

fn selected(web: &ICoreWebView2) -> bool {
    CONTROLLER
        .with_borrow(Clone::clone)
        .and_then(|ctrl| unsafe { ctrl.CoreWebView2().ok() })
        .as_ref()
        == Some(web)
}

fn arrows(hwnd: HWND, web: &ICoreWebView2) -> windows::core::Result<()> {
    unsafe {
        let mut back = BOOL::default();
        let mut forward = BOOL::default();
        web.CanGoBack(&mut back)?;
        web.CanGoForward(&mut forward)?;
        EnableWindow(control(hwnd, BACK), back.0);
        EnableWindow(control(hwnd, FORWARD), forward.0);
    }
    Ok(())
}

pub fn draft(hwnd: HWND) {
    loading(hwnd, false);
    unsafe {
        EnableWindow(control(hwnd, BACK), 0);
        EnableWindow(control(hwnd, FORWARD), 0);
        EnableWindow(control(hwnd, MORE), 0);
        SetWindowTextW(control(hwnd, ADDRESS), wide("").as_ptr());
    }
    command(hwnd, SELECT);
}

pub fn sync(hwnd: HWND, events: &Events) -> Result<()> {
    unsafe {
        EnableWindow(control(hwnd, MORE), 1);
    }
    sync_address(hwnd, &events.web)?;
    arrows(hwnd, &events.web)?;
    loading(hwnd, events.busy.get());
    Ok(())
}

pub struct Events {
    pub web: ICoreWebView2,
    controller: ICoreWebView2Controller,
    source: i64,
    history: i64,
    complete: i64,
    key: i64,
    popup: i64,
    close: i64,
    navigation: i64,
    failure: i64,
    title: i64,
    busy: Rc<Cell<bool>>,
    pub failed: Rc<Cell<bool>>,
}

impl Events {
    pub fn subscribe(
        hwnd: HWND,
        controller: &ICoreWebView2Controller,
        web: &ICoreWebView2,
        page_id: u64,
        popup: bool,
    ) -> Result<Self> {
        let mut events = Self {
            web: web.clone(),
            controller: controller.clone(),
            source: 0,
            history: 0,
            complete: 0,
            key: 0,
            popup: 0,
            close: 0,
            navigation: 0,
            failure: 0,
            title: 0,
            busy: Rc::default(),
            failed: Rc::default(),
        };
        unsafe {
            web.add_NewWindowRequested(
                &NewWindowRequestedEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        return tabs::Popup::request(page_id, args);
                    }
                    Ok(())
                })),
                &mut events.popup,
            )?;
            web.add_WindowCloseRequested(
                &WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
                    if popup {
                        tabs::emit(Action::ClosePopup(page_id));
                    }
                    Ok(())
                })),
                &mut events.close,
            )?;
            let busy = events.busy.clone();
            web.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |web, args| {
                    if let Some(args) = args {
                        let mut uri = PWSTR::null();
                        args.Uri(&mut uri)?;
                        let uri = take_pwstr(uri);
                        if !(popup && uri == "about:blank") && input::page(&uri).is_err() {
                            args.SetCancel(true)?;
                        } else {
                            busy.set(true);
                            if web.as_ref().is_some_and(selected) {
                                loading(hwnd, true);
                            }
                        }
                    }
                    Ok(())
                })),
                &mut events.navigation,
            )?;
            web.add_ProcessFailed(
                &ProcessFailedEventHandler::create(Box::new(|_, _| {
                    super::CLOSING.set(true);
                    Ok(())
                })),
                &mut events.failure,
            )?;
            web.add_DocumentTitleChanged(
                &DocumentTitleChangedEventHandler::create(Box::new(|_, _| {
                    tabs::emit(Action::Update);
                    Ok(())
                })),
                &mut events.title,
            )?;
            web.add_SourceChanged(
                &SourceChangedEventHandler::create(Box::new(move |web, _| {
                    if let Some(web) = web
                        && selected(&web)
                    {
                        sync_address(hwnd, &web)?;
                    }
                    tabs::emit(Action::Update);
                    Ok(())
                })),
                &mut events.source,
            )?;
            web.add_HistoryChanged(
                &HistoryChangedEventHandler::create(Box::new(move |web, _| {
                    if let Some(web) = web
                        && selected(&web)
                    {
                        arrows(hwnd, &web)?;
                    }
                    Ok(())
                })),
                &mut events.history,
            )?;
            let busy = events.busy.clone();
            let failed = events.failed.clone();
            web.add_NavigationCompleted(
                &NavigationCompletedEventHandler::create(Box::new(move |web, args| {
                    busy.set(false);
                    let mut ok = BOOL::default();
                    if let Some(args) = args {
                        args.IsSuccess(&mut ok)?;
                    }
                    failed.set(!ok.as_bool());
                    if let Some(web) = web {
                        if selected(&web) {
                            loading(hwnd, false);
                        }
                        if ok.as_bool() && !popup {
                            let mut uri = PWSTR::null();
                            web.Source(&mut uri)?;
                            tabs::emit(Action::Visited(take_pwstr(uri)));
                        }
                    }
                    tabs::emit(Action::Update);
                    Ok(())
                })),
                &mut events.complete,
            )?;
            controller.add_AcceleratorKeyPressed(
                &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
                        let mut key = 0;
                        args.KeyEventKind(&mut kind)?;
                        args.VirtualKey(&mut key)?;
                        if matches!(
                            kind,
                            COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                                | COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN
                        ) && let Some(action) = shortcut(key)
                        {
                            args.SetHandled(true)?;
                            PostMessageW(hwnd, WM_COMMAND, action, 0);
                        }
                    }
                    Ok(())
                })),
                &mut events.key,
            )?;
        }
        Ok(events)
    }
}

impl Drop for Events {
    fn drop(&mut self) {
        unsafe {
            let _ = self.web.remove_SourceChanged(self.source);
            let _ = self.web.remove_HistoryChanged(self.history);
            let _ = self.web.remove_NavigationCompleted(self.complete);
            let _ = self.controller.remove_AcceleratorKeyPressed(self.key);
            let _ = self.web.remove_NewWindowRequested(self.popup);
            let _ = self.web.remove_WindowCloseRequested(self.close);
            let _ = self.web.remove_NavigationStarting(self.navigation);
            let _ = self.web.remove_ProcessFailed(self.failure);
            let _ = self.web.remove_DocumentTitleChanged(self.title);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_contrast_for_dark_light_and_translucent_themes() {
        for theme in [
            "#efefef,#1b2025,#0000000c,#0066df,#737373",
            "#efefef,#1b2025,#000000,#0066df,#737373",
            "#212121,#cccccc,#ffffff10,#0077ff,#cccccc",
            "#000000,#000000,#000000",
            "",
        ] {
            let [background, ink, field, _, _] = palette(theme);
            assert!(contrast(ink, field) >= 4.5);
            assert!(contrast(ink, background) >= 4.5);
        }
    }
}
