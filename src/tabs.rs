use super::*;
use crate::profile::Library;
use std::collections::VecDeque;

pub enum Action {
    Draft,
    New(url::Url),
    Popup(Popup),
    CloseTab(u64),
    Close,
    Select(u64),
    Move(u64, u64),
    Cycle(bool),
    Update,
    Changed(u64),
    Visited(String),
    Bookmark,
    Tools,
    Copy,
    Share(bool),
    Downloads,
    TabMenu,
    Menu(bool),
}

thread_local! {
    static PENDING: RefCell<VecDeque<Action>> = const {RefCell::new(VecDeque::new())};
    static NEXT_PAGE: Cell<u64> = const {Cell::new(1)};
}

pub fn emit(action: Action) {
    let queued = PENDING.with_borrow(|queue| {
        queue.len() < 64
            && match (&action, queue.back()) {
                (Action::Update, Some(Action::Update)) => false,
                (Action::Changed(id), Some(Action::Changed(last))) => id != last,
                _ => true,
            }
    });
    if queued {
        PENDING.with_borrow_mut(|queue| queue.push_back(action));
    }
}

pub fn reset() {
    drop(PENDING.take());
}

pub struct Popup {
    opener: u64,
    request: ICoreWebView2NewWindowRequestedEventArgs,
    deferral: ICoreWebView2Deferral,
    ask: Option<String>,
}

impl Popup {
    pub fn request(
        opener: u64,
        request: ICoreWebView2NewWindowRequestedEventArgs,
    ) -> windows::core::Result<()> {
        unsafe {
            request.SetHandled(true)?;
            let mut uri = PWSTR::null();
            request.Uri(&mut uri)?;
            let uri = take_pwstr(uri);
            let destination = if uri == "about:blank" || uri.is_empty() {
                "空白页（随后可能跳转）".to_owned()
            } else if let Ok(url) = input::page(&uri) {
                url.origin().ascii_serialization()
            } else {
                return Ok(());
            };
            let mut initiated = windows::core::BOOL::default();
            request.IsUserInitiated(&mut initiated)?;
            let deferral = request.GetDeferral()?;
            emit(Action::Popup(Self {
                opener,
                request,
                deferral,
                ask: (!initiated.as_bool()).then_some(destination),
            }));
        }
        Ok(())
    }
}

impl Drop for Popup {
    fn drop(&mut self) {
        unsafe {
            let _ = self.deferral.Complete();
        }
    }
}

pub struct Page {
    pub events: toolbar::Events,
    controller: Controller,
    opener: Option<u64>,
    prompted: bool,
}

impl Page {
    #[cfg(test)]
    pub fn create(env: &ICoreWebView2Environment, hwnd: HWND, handles: &[HANDLE]) -> Result<Self> {
        Self::create_for(env, hwnd, handles, next_id(), None)
    }
    fn create_for(
        env: &ICoreWebView2Environment,
        hwnd: HWND,
        handles: &[HANDLE],
        id: u64,
        opener: Option<u64>,
    ) -> Result<Self> {
        let controller = attach(env, hwnd, handles)?;
        let web = unsafe { controller.0.CoreWebView2()? };
        let events = toolbar::Events::subscribe(hwnd, &controller.0, &web, id, opener.is_some())?;
        unsafe {
            controller.0.SetIsVisible(true)?;
        }
        Ok(Self {
            events,
            controller,
            opener,
            prompted: false,
        })
    }
    fn hide(&self, suspend: bool) {
        unsafe {
            let _ = self.controller.0.SetIsVisible(false);
            // A suspended renderer may defer memory pressure until it resumes.
            memory_target(&self.events.web, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW);
            if suspend && let Ok(control) = self.events.web.cast::<ICoreWebView2_3>() {
                let _ = control
                    .TrySuspend(&TrySuspendCompletedHandler::create(Box::new(|_, _| Ok(()))));
            }
        }
    }
    fn url(&self) -> Option<url::Url> {
        let mut text = PWSTR::null();
        unsafe {
            self.events.web.Source(&mut text).ok()?;
        }
        input::page(&take_pwstr(text)).ok()
    }
    fn label(&self) -> String {
        let mut text = PWSTR::null();
        if unsafe { self.events.web.DocumentTitle(&mut text) }.is_ok() {
            let title = take_pwstr(text);
            if !title.trim().is_empty() {
                return title.chars().filter(|c| !c.is_control()).take(96).collect();
            }
        }
        self.url()
            .and_then(|url| url.host_str().map(str::to_owned))
            .unwrap_or_else(|| "加载中…".to_owned())
    }
}

fn next_id() -> u64 {
    NEXT_PAGE.replace(NEXT_PAGE.get() + 1)
}

struct Tab {
    id: u64,
    page: Option<Page>,
    label: Rc<[u16]>,
    draft: String,
}

impl Tab {
    fn blank() -> Self {
        Self {
            id: next_id(),
            page: None,
            label: wide("新标签页").into(),
            draft: String::new(),
        }
    }
    fn opened(id: u64, page: Page) -> Self {
        Self {
            id,
            label: wide(page.label()).into(),
            page: Some(page),
            draft: String::new(),
        }
    }
}

pub struct Deck<'a> {
    hwnd: HWND,
    environment: &'a ICoreWebView2Environment,
    handles: &'a [HANDLE],
    library: &'a mut Library,
    pages: Vec<Tab>,
    active: usize,
    tools: actions::Tools,
}

impl<'a> Deck<'a> {
    pub fn new(
        hwnd: HWND,
        environment: &'a ICoreWebView2Environment,
        handles: &'a [HANDLE],
        library: &'a mut Library,
    ) -> Self {
        reset();
        Self {
            hwnd,
            environment,
            handles,
            library,
            pages: Vec::new(),
            active: 0,
            tools: actions::Tools::default(),
        }
    }
    pub fn bind(&mut self, scope: Option<(u32, String)>) {
        self.tools.scope = scope;
    }
    fn active(&self) -> Option<&Page> {
        self.pages.get(self.active)?.page.as_ref()
    }
    fn index(&self, id: u64) -> Option<usize> {
        self.pages.iter().position(|tab| tab.id == id)
    }
    #[cfg(test)]
    pub fn wait_for_title(&mut self, title: &str) -> Result<()> {
        pump(self.handles, Some(Duration::from_secs(8)), || {
            PENDING.with_borrow(|queue| {
                queue
                    .iter()
                    .any(|action| matches!(action, Action::Visited(_)))
            })
        })?;
        while let Some(action) = PENDING.with_borrow_mut(VecDeque::pop_front) {
            self.perform(action)?;
        }
        if self.active().is_none_or(|page| page.label() != title) {
            return Err("unexpected benchmark page".into());
        }
        self.redraw(&mut |_, _, _| {});
        Ok(())
    }
    pub fn probe(&self, report: &mut impl FnMut(u32, Option<url::Url>, u32)) -> Result<()> {
        pump(self.handles, Some(Duration::from_secs(12)), || {
            PENDING.with_borrow(|queue| {
                queue
                    .iter()
                    .any(|action| matches!(action, Action::Visited(_)))
            })
        })?;
        if !self
            .active()
            .is_some_and(|page| page.label() == "stress:localhost")
        {
            return Err("未收到测试页".into());
        }
        self.redraw(report);
        unsafe {
            PostMessageW(self.hwnd, WM_CLOSE, 0, 0);
        }
        pump(self.handles, Some(Duration::from_secs(2)), || CLOSING.get())
    }
    fn suspend(&mut self) {
        let Some(tab) = self.pages.get_mut(self.active) else {
            return;
        };
        if tab.page.is_none() {
            tab.draft = toolbar::address_text(self.hwnd);
            return;
        }
        let id = tab.id;
        if let Some(page) = self.active() {
            let has_child = self
                .pages
                .iter()
                .filter_map(|tab| tab.page.as_ref())
                .any(|child| child.opener == Some(id));
            page.hide(!has_child && page.opener.is_none());
        }
    }
    fn activate(&mut self, index: usize) -> Result<()> {
        if index >= self.pages.len() {
            return Ok(());
        }
        if self.active != index {
            self.suspend();
        }
        self.active = index;
        if let Some(page) = self.active() {
            unsafe {
                // A fresh controller was already sized and made visible by create_for.
                if CONTROLLER.with_borrow(|active| active.as_ref() != Some(&page.controller.0)) {
                    CONTROLLER.set(Some(page.controller.0.clone()));
                    memory_target(
                        &page.events.web,
                        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
                    );
                    if let Ok(control) = page.events.web.cast::<ICoreWebView2_3>() {
                        let _ = control.Resume();
                    }
                    resize_page(self.hwnd, &page.controller.0);
                    page.controller.0.SetIsVisible(IsIconic(self.hwnd) == 0)?;
                }
                let _ = page
                    .controller
                    .0
                    .MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
            }
            toolbar::sync(self.hwnd, &page.events)?;
        } else {
            CONTROLLER.take();
            toolbar::draft(self.hwnd, &self.pages[index].draft);
        }
        Ok(())
    }
    pub fn add(&mut self, url: url::Url) -> Result<()> {
        if url.as_str() == "about:blank" {
            return self.perform(Action::Draft);
        }
        if self.pages.len() >= 32 && self.active().is_some() {
            return Err("单个窗口最多 32 个标签".into());
        }
        let draft = self
            .pages
            .get(self.active)
            .filter(|tab| tab.page.is_none())
            .map(|tab| tab.id);
        let id = draft.unwrap_or_else(next_id);
        let page = Page::create_for(self.environment, self.hwnd, self.handles, id, None)?;
        unsafe {
            page.events
                .web
                .Navigate(PCWSTR(wide(url.as_str()).as_ptr()))?;
        }
        // Keep the previous page visible while the next controller is being created.
        self.suspend();
        if draft.is_some() {
            self.pages[self.active] = Tab::opened(id, page);
        } else {
            self.active = self.pages.len();
            self.pages.push(Tab::opened(id, page));
        }
        self.activate(self.active)
    }
    fn popup(&mut self, popup: Popup) -> Result<()> {
        if self.pages.len() >= 32 || CLOSING.get() {
            return Ok(());
        }
        let Some(parent) = self
            .pages
            .get_mut(self.active)
            .filter(|tab| tab.id == popup.opener)
            .and_then(|tab| tab.page.as_mut())
        else {
            return Ok(());
        };
        if let Some(destination) = &popup.ask {
            if parent.prompted {
                return Ok(());
            }
            parent.prompted = true;
            let Some(origin) = parent.url().map(|url| url.origin().ascii_serialization()) else {
                return Ok(());
            };
            let message = format!(
                "{origin} 请求打开新标签：\n{destination}\n\n如果你刚刚点击了登录，可允许本次弹窗。"
            );
            if unsafe {
                MessageBoxW(
                    self.hwnd,
                    wide(message).as_ptr(),
                    wide("Porthole · 允许弹窗？").as_ptr(),
                    MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
                )
            } != IDYES
            {
                return Ok(());
            }
            parent.prompted = false;
        }
        let id = next_id();
        let child = Page::create_for(
            self.environment,
            self.hwnd,
            self.handles,
            id,
            Some(popup.opener),
        )?;
        unsafe {
            popup.request.SetNewWindow(&child.events.web)?;
        }
        self.pages.push(Tab::opened(id, child));
        self.activate(self.pages.len() - 1)?;
        drop(popup);
        Ok(())
    }
    fn close(&mut self) -> Result<()> {
        self.close_at(self.active)
    }
    fn close_at(&mut self, index: usize) -> Result<()> {
        if self.pages.len() == 1 {
            CLOSING.set(true);
            return Ok(());
        }
        if index != self.active {
            self.pages.remove(index);
            if index < self.active {
                self.active -= 1;
            }
            return Ok(());
        }
        CONTROLLER.take();
        let opener = self.pages.remove(index).page.and_then(|page| page.opener);
        self.active = opener
            .and_then(|id| self.index(id))
            .unwrap_or_else(|| index.min(self.pages.len() - 1));
        self.activate(self.active)
    }
    fn perform(&mut self, action: Action) -> Result<()> {
        match action {
            Action::Draft => {
                if self.pages.len() < 32 {
                    self.pages.push(Tab::blank());
                    self.activate(self.pages.len() - 1)?;
                }
            }
            Action::New(url) => {
                if (self.pages.len() < 32 || self.active().is_none())
                    && let Err(error) = self.add(url)
                {
                    self.recover(error)?;
                }
            }
            Action::Close => self.close()?,
            Action::Popup(popup) => {
                if let Err(error) = self.popup(popup) {
                    self.recover(error)?;
                }
            }
            Action::CloseTab(id) => {
                if let Some(index) = self.index(id) {
                    self.close_at(index)?;
                }
            }
            Action::Select(id) => {
                if let Some(index) = self.index(id)
                    && index != self.active
                {
                    self.activate(index)?;
                }
            }
            Action::Move(id, target) => {
                if let (Some(from), Some(to)) = (self.index(id), self.index(target)) {
                    let active = self.pages[self.active].id;
                    let moved = self.pages.remove(from);
                    self.pages.insert(to, moved);
                    self.active = self.index(active).unwrap();
                }
            }
            Action::Changed(id) => {
                if let Some(index) = self.index(id) {
                    let tab = &mut self.pages[index];
                    if let Some(page) = &tab.page {
                        tab.label = wide(page.label()).into();
                    }
                }
            }
            Action::Cycle(reverse) => {
                let count = self.pages.len();
                self.activate((self.active + if reverse { count - 1 } else { 1 }) % count)?;
            }
            Action::Visited(url) => self.library.visit(&url),
            Action::Bookmark => {
                if let Some(url) = self.active().and_then(Page::url) {
                    self.library.toggle(url.as_str());
                }
            }
            Action::Tools => {
                let local = self.tools.scope.is_some()
                    && self
                        .active()
                        .and_then(Page::url)
                        .is_some_and(|page| Kind::local(&page).is_ok());
                if let Some(action) = toolbar::tools(self.hwnd, local, self.tools.busy()) {
                    self.perform(action)?;
                }
            }
            Action::Copy => {
                if let Some(url) = self.active().and_then(Page::url) {
                    actions::copy(self.hwnd, url.as_str());
                }
            }
            Action::Share(external) => {
                if let Some(url) = self.active().and_then(Page::url)
                    && let Err(error) = self.tools.start(url, external)
                {
                    actions::warn(self.hwnd, &error.to_string());
                }
            }
            Action::Downloads => {
                if let Some(page) = self.active()
                    && let Err(error) = actions::downloads(&page.events.web)
                {
                    actions::warn(self.hwnd, &error.to_string());
                }
            }
            Action::TabMenu => {
                let labels = self
                    .pages
                    .iter()
                    .map(|tab| String::from_utf16_lossy(&tab.label[..tab.label.len() - 1]))
                    .collect::<Vec<_>>();
                if let Some(index) = pick(self.hwnd, &labels, "", Some(self.active))? {
                    self.activate(index)?;
                }
            }
            Action::Menu(history) => {
                let links = if history {
                    &self.library.history
                } else {
                    &self.library.bookmarks
                };
                let empty = if history {
                    "暂无历史记录"
                } else {
                    "暂无收藏 · Ctrl+D 添加"
                };
                if let Some(index) = pick(self.hwnd, links, empty, None)?
                    && let Ok(url) = input::page(&links[index])
                {
                    self.perform(Action::New(url))?;
                }
            }
            Action::Update => (),
        }
        Ok(())
    }
    fn recover(&mut self, error: Box<dyn std::error::Error>) -> Result<()> {
        if CLOSING.get()
            || self.handles.iter().any(|handle| unsafe {
                windows_sys::Win32::System::Threading::WaitForSingleObject(*handle, 0)
                    != WAIT_TIMEOUT
            })
        {
            return Err(error);
        }
        self.activate(self.active)?;
        actions::warn(self.hwnd, &format!("无法打开新标签：{error}"));
        Ok(())
    }
    fn redraw(&self, report: &mut impl FnMut(u32, Option<url::Url>, u32)) {
        let mut pid = 0;
        if let Some(page) = self.pages.iter().find_map(|tab| tab.page.as_ref()) {
            unsafe {
                let _ = page.events.web.BrowserProcessId(&mut pid);
            }
        }
        let labels = self
            .pages
            .iter()
            .map(|tab| (tab.id, tab.label.clone()))
            .collect();
        let url = self
            .active()
            .filter(|page| page.opener.is_none())
            .and_then(Page::url);
        let saved = url.as_ref().is_some_and(|page| {
            self.library
                .bookmarks
                .iter()
                .any(|item| item == page.as_str())
        });
        let failed = self.active().is_some_and(|page| page.events.failed.get());
        toolbar::strip(self.hwnd, labels, self.active, saved, failed);
        // A zero count tells the manager to terminate the renderer.
        report(self.pages.len() as u32, url, pid);
    }
    pub fn run(
        &mut self,
        inbox: &Mailbox,
        mut report: impl FnMut(u32, Option<url::Url>, u32),
    ) -> Result<()> {
        while !CLOSING.get() {
            self.tools.finish(self.hwnd);
            self.redraw(&mut report);
            let hwnd = self.hwnd;
            dispatch(
                self.handles,
                None,
                || CLOSING.get() || PENDING.with_borrow(|queue| !queue.is_empty()),
                Some(inbox),
                |page| {
                    unsafe {
                        if IsIconic(hwnd) != 0 {
                            ShowWindow(hwnd, SW_RESTORE);
                        }
                        if IsWindowVisible(hwnd) != 0 {
                            SetForegroundWindow(hwnd);
                        }
                    }
                    emit(Action::New(page));
                    Ok(())
                },
            )?;
            while !CLOSING.get()
                && let Some(action) = PENDING.with_borrow_mut(VecDeque::pop_front)
            {
                self.perform(action)?;
            }
        }
        report(0, None, 0);
        Ok(())
    }
}

fn pick(
    hwnd: HWND,
    labels: &[String],
    empty: &str,
    current: Option<usize>,
) -> Result<Option<usize>> {
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        if labels.is_empty() {
            AppendMenuW(menu, MF_GRAYED, 0, wide(empty).as_ptr());
        }
        for (index, link) in labels.iter().enumerate() {
            let label = link
                .chars()
                .take(100)
                .collect::<String>()
                .replace('&', "&&");
            let checked = if current == Some(index) {
                MF_CHECKED
            } else {
                0
            };
            AppendMenuW(menu, MF_STRING | checked, index + 1, wide(label).as_ptr());
        }
        let mut point = POINT::default();
        GetCursorPos(&mut point);
        let choice = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY,
            point.x,
            point.y,
            0,
            hwnd,
            null(),
        );
        DestroyMenu(menu);
        Ok((choice as usize)
            .checked_sub(1)
            .filter(|index| *index < labels.len()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires Windows WebView2"]
    fn drafts_keep_input_and_reopen_after_last_controller_closes() -> Result<()> {
        let trap = std::net::TcpListener::bind(("127.0.0.1", 0))?;
        let port = trap.local_addr()?.port();
        let fixture = super::super::probe::Fixture::start(port, "draft")?;
        let mut library = Library::default();
        with_environment(fixture.port, "Draft fixture", &[], None, |hwnd, env| {
            let mut deck = Deck::new(hwnd, env, &[], &mut library);
            deck.add(input::launch_page("about:blank")?)?;
            let first = deck.pages[0].id;
            let edit = unsafe { GetDlgItem(hwnd, toolbar::ADDRESS as i32) };
            let address = format!("localhost:{port}/probe?test=1#fragment");
            unsafe {
                SetWindowTextW(edit, wide(&address).as_ptr());
            }
            deck.perform(Action::Draft)?;
            let other = deck.pages[1].id;
            assert!(toolbar::address_text(hwnd).is_empty());
            deck.perform(Action::Move(other, first))?;
            assert_eq!(deck.active, 0);
            deck.perform(Action::Select(first))?;
            assert_eq!(toolbar::address_text(hwnd), address);
            deck.redraw(&mut |count, _, pid| assert_eq!((count, pid), (2, 0)));

            let enter = MSG {
                hwnd: edit,
                message: WM_KEYDOWN,
                wParam: 13,
                ..Default::default()
            };
            assert!(toolbar::key_message(&enter));
            deck.perform(PENDING.with_borrow_mut(VecDeque::pop_front).unwrap())?;
            deck.wait_for_title("draft:localhost")?;
            deck.perform(Action::Select(other))?;
            deck.perform(Action::CloseTab(first))?;
            assert!(!CLOSING.get());
            assert!(deck.active().is_none());
            pump(&[], Some(Duration::from_secs(6)), || BROWSER_EXITED.get())?;
            deck.add(input::page(&format!(
                "http://127.0.0.1:{port}/probe?test=1#fragment"
            ))?)?;
            deck.wait_for_title("draft:127.0.0.1")?;
            assert_eq!(deck.pages.len(), 1);
            Ok(())
        })
    }

    #[test]
    #[ignore = "requires Windows WebView2"]
    fn popup_returns_to_opener() -> Result<()> {
        let trap = std::net::TcpListener::bind(("127.0.0.1", 0))?;
        let port = trap.local_addr()?.port();
        let fixture = super::super::probe::Fixture::start(port, "popup")?;
        let mut library = Library::default();
        with_environment(fixture.port, "Popup fixture", &[], None, |hwnd, env| {
            let mut deck = Deck::new(hwnd, env, &[], &mut library);
            deck.add(input::page(&format!(
                "http://localhost:{port}/probe?test=1#fragment"
            ))?)?;
            deck.wait_for_title("popup:localhost")?;
            let script = r#"window.addEventListener('message', event => { if(event.origin === location.origin && event.data === 'done') document.title='returned'; }); const child = window.open('about:blank'); if(child) child.location.href='/probe?test=1#return';"#;
            let params = serde_json::json!({"expression":script,"userGesture":true});
            unsafe {
                deck.active()
                    .unwrap()
                    .events
                    .web
                    .CallDevToolsProtocolMethod(
                        PCWSTR(wide("Runtime.evaluate").as_ptr()),
                        PCWSTR(wide(params.to_string()).as_ptr()),
                        &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(
                            |_, _| Ok(()),
                        )),
                    )?;
            }
            let end = Instant::now() + Duration::from_secs(10);
            loop {
                pump(
                    &[],
                    Some(end.saturating_duration_since(Instant::now())),
                    || PENDING.with_borrow(|queue| !queue.is_empty()),
                )?;
                while let Some(action) = PENDING.with_borrow_mut(VecDeque::pop_front) {
                    if let Action::Popup(popup) = &action {
                        assert!(popup.ask.is_none());
                    }
                    deck.perform(action)?;
                }
                if deck.pages.len() == 1 && deck.active().unwrap().label() == "returned" {
                    break;
                }
                if Instant::now() >= end {
                    return Err("popup did not return to opener".into());
                }
            }
            assert_eq!(deck.active, 0);
            assert_eq!(deck.library.history.len(), 1);
            Ok(())
        })
    }

    #[test]
    #[ignore = "requires Windows WebView2"]
    fn shared_environment_and_tab_lifetime() -> Result<()> {
        let trap = std::net::TcpListener::bind(("127.0.0.1", 0))?;
        let port = trap.local_addr()?.port();
        let fixture = super::super::probe::Fixture::start(port, "tabs")?;
        let mut library = Library::default();
        with_environment(fixture.port, "Tab fixture", &[], None, |hwnd, env| {
            for slot in [ICON_BIG, ICON_SMALL] {
                assert_ne!(
                    unsafe { SendMessageW(hwnd, WM_GETICON, slot as usize, 0) },
                    0
                );
            }
            let mut deck = Deck::new(hwnd, env, &[], &mut library);
            let mut pid = 0;
            for (index, host) in ["localhost", "127.0.0.1", "internal.example.test"]
                .into_iter()
                .enumerate()
            {
                deck.add(input::page(&format!(
                    "http://{host}:{port}/probe?test=1#fragment"
                ))?)?;
                pump(&[], Some(Duration::from_secs(12)), || {
                    PENDING.with_borrow(|queue| {
                        queue
                            .iter()
                            .any(|action| matches!(action, Action::Visited(_)))
                    })
                })?;
                while let Some(action) = PENDING.with_borrow_mut(VecDeque::pop_front) {
                    deck.perform(action)?;
                }
                assert_eq!(deck.active().unwrap().label(), format!("tabs:{host}"));
                deck.redraw(&mut |count, _, browser_pid| {
                    assert_eq!(count, index as u32 + 1);
                    assert_ne!(browser_pid, 0);
                    if pid == 0 {
                        pid = browser_pid;
                    }
                    assert_eq!(pid, browser_pid);
                });
            }
            deck.perform(Action::Cycle(false))?;
            assert_eq!(deck.active, 0);
            deck.perform(Action::Bookmark)?;
            deck.perform(Action::Draft)?;
            assert!(deck.active().is_none());
            deck.perform(Action::Close)?;
            assert_eq!(deck.pages.len(), 3);
            deck.perform(Action::Close)?;
            deck.perform(Action::Close)?;
            deck.redraw(&mut |count, _, browser_pid| {
                assert_eq!(count, 1);
                assert_eq!(pid, browser_pid);
            });
            deck.perform(Action::Close)?;
            assert!(CLOSING.get());
            Ok(())
        })?;
        assert_eq!(library.bookmarks.len(), 1);
        assert_eq!(library.history.len(), 3);
        Ok(())
    }
}
