use super::*;
use std::{cell::RefCell, time::Instant};

pub const HEIGHT: i32 = 36;
const ANIMATION: usize = 1;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Hit {
    #[default]
    Empty,
    Tab(u64),
    Close(u64),
    New,
    Menu,
}

impl Hit {
    fn tab(self) -> Option<u64> {
        match self {
            Self::Tab(id) | Self::Close(id) => Some(id),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
struct Press {
    hit: Hit,
    middle: bool,
    start: i32,
    offset: i32,
}

#[derive(Default)]
struct Strip {
    labels: Vec<(u64, Rc<[u16]>)>,
    selected: usize,
    saved: bool,
    context: Vec<u16>,
    hot: Hit,
    press: Option<Press>,
    slide: Option<(Instant, i32)>,
}

thread_local! {
    static TABS: RefCell<Strip> = RefCell::default();
}

pub fn init(title: &str) {
    let context = title.strip_prefix("Porthole  ·  ").unwrap_or(title);
    TABS.with_borrow_mut(|tabs| tabs.context = wide(context));
}

pub fn reset() {
    TABS.take();
}

pub fn saved() -> bool {
    TABS.with_borrow(|bar| bar.saved)
}

// Painting, hit testing and drag targets share one layout in physical pixels.
struct Layout {
    dpi: i32,
    first: usize,
    count: usize,
    size: i32,
    limit: i32,
}

impl Layout {
    fn new(width: i32, dpi: i32, tabs: &Strip) -> Self {
        let px = |n| scaled(n, dpi);
        // Reserve the system caption controls and a draggable gap even on overflow.
        let limit = width - px(148);
        let mut available = limit - px(8 + 34 + 28);
        let minimum = px(108).max(1);
        if available < tabs.labels.len() as i32 * minimum {
            available -= px(32);
        }
        let count = ((available / minimum).max(1) as usize).min(tabs.labels.len());
        let first = (tabs.selected + 1).saturating_sub(count);
        let size = (available / count.max(1) as i32).clamp(1, px(208).max(1));
        Self {
            dpi,
            first,
            count,
            size,
            limit,
        }
    }

    fn left(&self, index: usize) -> i32 {
        scaled(8, self.dpi) + (index as i32 - self.first as i32) * self.size
    }

    fn end(&self) -> i32 {
        self.left(self.first + self.count)
    }

    fn hit(&self, tabs: &Strip, x: i32, y: i32) -> Hit {
        let px = |n| scaled(n, self.dpi);
        if y < px(5) || y >= px(HEIGHT) || x < px(8) {
            return Hit::Empty;
        }
        if x < self.end() {
            let index = self.first + ((x - px(8)) / self.size) as usize;
            let id = tabs.labels[index].0;
            let right = self.left(index + 1);
            if x >= right - px(28) && x < right - px(4) && (px(9)..px(33)).contains(&y) {
                return Hit::Close(id);
            }
            return Hit::Tab(id);
        }
        if x < self.end() + px(34) {
            Hit::New
        } else if self.count < tabs.labels.len() && x < self.end() + px(66) {
            Hit::Menu
        } else {
            Hit::Empty
        }
    }

    fn destination(&self, selected: usize, offset: i32) -> usize {
        let shift = (offset.abs() + self.size / 2) / self.size * offset.signum();
        (selected as i32 + shift).clamp(self.first as i32, (self.first + self.count) as i32 - 1)
            as usize
    }
}

fn bounds(hwnd: HWND) -> (RECT, i32) {
    let mut rect = RECT::default();
    unsafe {
        GetClientRect(hwnd, &mut rect);
        let dpi = GetDpiForWindow(hwnd) as i32;
        rect.bottom = scaled(HEIGHT, dpi);
        (rect, dpi)
    }
}

fn invalidate(hwnd: HWND) {
    unsafe {
        InvalidateRect(hwnd, &bounds(hwnd).0, 1);
    }
}

pub fn strip(
    hwnd: HWND,
    labels: Vec<(u64, Rc<[u16]>)>,
    selected: usize,
    saved: bool,
    failed: bool,
) {
    let (rect, dpi) = bounds(hwnd);
    let (changed, bookmark, animate) = TABS.with_borrow_mut(|tabs| {
        let bookmark = tabs.saved != saved;
        tabs.saved = saved;
        if tabs.labels == labels && tabs.selected == selected {
            return (false, bookmark, false);
        }
        let old = Layout::new(rect.right, dpi, tabs).left(tabs.selected);
        let switched = !tabs.labels.is_empty() && tabs.selected != selected;
        tabs.labels = labels;
        tabs.selected = selected;
        let new = Layout::new(rect.right, dpi, tabs).left(selected);
        let animate =
            switched && new != old && motion_enabled() && unsafe { IsWindowVisible(hwnd) != 0 };
        if animate {
            tabs.slide = Some((Instant::now(), old));
        }
        (true, bookmark, animate)
    });
    unsafe {
        if animate && SetTimer(hwnd, ANIMATION, 16, None) == 0 {
            TABS.with_borrow_mut(|tabs| tabs.slide = None);
        }
        if bookmark {
            let star = control(hwnd, STAR);
            SetWindowTextW(
                star,
                wide(if saved {
                    "取消收藏"
                } else {
                    "收藏此页"
                })
                .as_ptr(),
            );
            InvalidateRect(star, std::ptr::null(), 0);
        }
        if !LOADING.get() && FAILED.replace(failed) != failed {
            SetWindowTextW(
                control(hwnd, RELOAD),
                wide(if failed { "重试" } else { "刷新" }).as_ptr(),
            );
        }
        if changed {
            InvalidateRect(hwnd, &rect, 1);
        }
    }
}

fn motion_enabled() -> bool {
    let mut enabled = 0i32;
    unsafe {
        SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut enabled).cast(), 0) != 0
            && enabled != 0
    }
}

const SLIDE_SECONDS: f32 = 0.15;

pub fn tick(hwnd: HWND, timer: usize) {
    if timer != ANIMATION {
        return;
    }
    let done = TABS.with_borrow_mut(|tabs| {
        if tabs
            .slide
            .is_some_and(|(start, _)| start.elapsed().as_secs_f32() >= SLIDE_SECONDS)
        {
            tabs.slide = None;
        }
        tabs.slide.is_none()
    });
    if done {
        unsafe {
            KillTimer(hwnd, timer);
        }
    }
    invalidate(hwnd);
}

pub fn caption(hwnd: HWND, x: i32, y: i32) -> bool {
    let (rect, dpi) = bounds(hwnd);
    y < rect.bottom
        && TABS.with_borrow(|tabs| Layout::new(rect.right, dpi, tabs).hit(tabs, x, y) == Hit::Empty)
}

pub fn pointer(hwnd: HWND, message: u32, data: LPARAM) {
    if control(hwnd, BACK).is_null() {
        return;
    }
    let (rect, dpi) = bounds(hwnd);
    let x = data as i16 as i32;
    let y = (data >> 16) as i16 as i32;
    let mut capture = false;
    let mut release = false;
    let mut track = false;
    let changed = TABS.with_borrow_mut(|tabs| {
        let layout = Layout::new(rect.right, dpi, tabs);
        let hit = layout.hit(tabs, x, y);
        match message {
            WM_MOUSELEAVE => {
                let changed = tabs.hot != Hit::Empty;
                tabs.hot = Hit::Empty;
                changed
            }
            WM_CANCELMODE | WM_CAPTURECHANGED => {
                release = message == WM_CANCELMODE;
                tabs.press.take().is_some()
            }
            WM_LBUTTONDOWN | WM_MBUTTONDOWN => {
                let middle = message == WM_MBUTTONDOWN;
                if hit == Hit::Empty || middle && hit.tab().is_none() {
                    return false;
                }
                if !middle && let Hit::Tab(id) = hit {
                    tabs::emit(Action::Select(id));
                }
                tabs.press = Some(Press {
                    hit,
                    middle,
                    start: x,
                    offset: 0,
                });
                tabs.slide = None;
                capture = true;
                true
            }
            WM_MOUSEMOVE => {
                let mut changed = tabs.hot != hit;
                track = changed && tabs.hot == Hit::Empty;
                tabs.hot = hit;
                if let Some(press) = &mut tabs.press
                    && !press.middle
                    && matches!(press.hit, Hit::Tab(_))
                {
                    let delta = x - press.start;
                    let offset = if delta.abs() < scaled(5, dpi) {
                        0
                    } else {
                        delta
                    };
                    changed |= offset != press.offset;
                    press.offset = offset;
                    if offset != 0 {
                        tabs.slide = None;
                    }
                }
                changed
            }
            WM_LBUTTONUP | WM_MBUTTONUP => {
                let Some(press) = tabs.press else {
                    return false;
                };
                if press.middle != (message == WM_MBUTTONUP) {
                    return false;
                }
                tabs.press = None;
                release = true;
                if press.middle {
                    if let Some(id) = hit.tab()
                        && press.hit.tab() == Some(id)
                    {
                        tabs::emit(Action::CloseTab(id));
                    }
                } else if let Hit::Tab(id) = press.hit
                    && press.offset != 0
                {
                    if let Some(index) = tabs.labels.iter().position(|tab| tab.0 == id) {
                        let target = layout.destination(index, press.offset);
                        if index != target {
                            tabs::emit(Action::Move(id, tabs.labels[target].0));
                        }
                    }
                } else if press.hit == hit {
                    match hit {
                        Hit::Close(id) => tabs::emit(Action::CloseTab(id)),
                        Hit::New => tabs::emit(Action::Draft),
                        Hit::Menu => tabs::emit(Action::TabMenu),
                        _ => (),
                    }
                }
                true
            }
            _ => false,
        }
    });
    // ReleaseCapture sends WM_CAPTURECHANGED synchronously.
    unsafe {
        if track {
            track_leave(hwnd);
        }
        if capture {
            SetCapture(hwnd);
        }
        if release && GetCapture() == hwnd {
            ReleaseCapture();
        }
        if changed {
            InvalidateRect(hwnd, &rect, 1);
        }
    }
}

pub fn draw(hwnd: HWND, dc: HDC, width: i32) {
    let [background, ink, field, accent, muted] = PALETTE.get();
    let dpi = unsafe { GetDpiForWindow(hwnd) } as i32;
    let px = |n| scaled(n, dpi);
    let bottom = px(HEIGHT);
    let center = px(21);
    TABS.with_borrow(|tabs| unsafe {
        let saved = SaveDC(dc);
        let layout = Layout::new(width, dpi, tabs);
        SetBkMode(dc, TRANSPARENT as i32);
        SelectObject(dc, FONT.get());
        SelectObject(dc, GetStockObject(NULL_PEN));
        SelectObject(dc, GetStockObject(DC_BRUSH));
        let text = |label: &[u16], left, right, color, flags| {
            SetTextColor(dc, color);
            let mut rect = RECT {
                left,
                top: px(5),
                right,
                bottom,
            };
            DrawTextW(
                dc,
                label.as_ptr(),
                -1,
                &mut rect,
                DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX | flags,
            );
        };
        let offset = tabs
            .press
            .filter(|p| {
                tabs.labels
                    .get(tabs.selected)
                    .is_some_and(|tab| p.hit == Hit::Tab(tab.0))
            })
            .map_or(0, |p| p.offset);
        let drag = offset != 0;
        let target = if drag {
            layout.destination(tabs.selected, offset)
        } else {
            tabs.selected
        };
        let tab = |index: usize, left: i32| {
            let (id, label) = &tabs.labels[index];
            let right = left + layout.size;
            let current = index == tabs.selected;
            let hot = tabs.hot.tab() == Some(*id) && !drag;
            if current || hot {
                SetDCBrushColor(
                    dc,
                    if current {
                        field
                    } else {
                        mix(background, ink, 8)
                    },
                );
                RoundRect(dc, left, px(5), right, bottom, px(16), px(16));
                if current {
                    Rectangle(dc, left, bottom - px(9), right, bottom);
                }
                if tabs.hot == Hit::Close(*id) && !drag {
                    circle(dc, right - px(16), center, px(10), mix(field, ink, 13));
                }
                symbol(dc, '\u{e711}', right - px(16), center, muted, true);
            }
            symbol(
                dc,
                '\u{e774}',
                left + px(18),
                center,
                if current { accent } else { muted },
                false,
            );
            text(
                label,
                left + px(32),
                right - px(if current || hot { 29 } else { 8 }),
                if current { ink } else { muted },
                DT_LEFT,
            );
        };
        for index in layout.first..layout.first + layout.count {
            if index == tabs.selected {
                continue;
            }
            let pos = if index > tabs.selected && index <= target {
                index - 1
            } else if index < tabs.selected && index >= target {
                index + 1
            } else {
                index
            };
            tab(index, layout.left(pos));
        }
        if layout.count > 0 {
            let left =
                (layout.left(tabs.selected) + offset).clamp(px(8), layout.end() - layout.size);
            tab(tabs.selected, left);
            let marker = if let Some((start, from)) = tabs.slide {
                let remaining = (1. - start.elapsed().as_secs_f32() / SLIDE_SECONDS).max(0.);
                left + ((from - left) as f32 * remaining.powi(3)) as i32
            } else {
                left
            };
            SetDCBrushColor(dc, accent);
            RoundRect(
                dc,
                marker + px(10),
                px(5),
                marker + layout.size - px(10),
                px(7),
                px(2),
                px(2),
            );
        }
        let mut end = layout.end();
        for hit in [Hit::New, Hit::Menu] {
            if hit == Hit::Menu && layout.count == tabs.labels.len() {
                break;
            }
            let x = end + px(17);
            if tabs.hot == hit && !drag {
                circle(dc, x, center, px(13), mix(background, ink, 10));
            }
            if hit == Hit::New {
                let w = px(1).max(1);
                SetDCBrushColor(dc, muted);
                RoundRect(
                    dc,
                    x - px(5),
                    center - w,
                    x + px(5) + 1,
                    center + w + 1,
                    w * 2,
                    w * 2,
                );
                RoundRect(
                    dc,
                    x - w,
                    center - px(5),
                    x + w + 1,
                    center + px(5) + 1,
                    w * 2,
                    w * 2,
                );
            } else {
                symbol(dc, '\u{e70d}', x, center, muted, false);
            }
            end += px(33);
        }
        if layout.limit - end > px(100) && !tabs.context.is_empty() {
            text(
                &tabs.context,
                end + px(16),
                layout.limit - px(8),
                muted,
                DT_RIGHT,
            );
        }
        RestoreDC(dc, saved);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overflow_keeps_tabs_and_controls_clear_of_caption_buttons() {
        for dpi in [96, 120, 144, 192] {
            for selected in 0..32 {
                let tabs = Strip {
                    labels: (0..32).map(|id| (id, Rc::from(wide("tab")))).collect(),
                    selected,
                    ..Default::default()
                };
                let layout = Layout::new(scaled(480, dpi), dpi, &tabs);
                assert!((layout.first..layout.first + layout.count).contains(&selected));
                let y = scaled(20, dpi);
                assert_eq!(
                    layout.hit(&tabs, layout.left(selected) + 10, y),
                    Hit::Tab(selected as u64)
                );
                assert_eq!(layout.hit(&tabs, layout.end() + 10, y), Hit::New);
                assert_eq!(
                    layout.hit(&tabs, layout.end() + scaled(50, dpi), y),
                    Hit::Menu
                );
                assert!(layout.end() + scaled(66, dpi) < layout.limit);
                assert_eq!(layout.destination(selected, -4000), layout.first);
                assert_eq!(
                    layout.destination(selected, 4000),
                    layout.first + layout.count - 1
                );
            }
        }
    }
}
