use super::*;
use std::cell::RefCell;

pub const HEIGHT: i32 = 34;

#[derive(Default)]
struct Strip {
    labels: Vec<String>,
    selected: usize,
    saved: bool,
}

thread_local! {
    static TABS:RefCell<Strip>=RefCell::default();
}

pub fn reset() {
    TABS.take();
}
pub fn saved() -> bool {
    TABS.with_borrow(|bar| bar.saved)
}

pub fn strip(hwnd: HWND, labels: Vec<String>, selected: usize, saved: bool, failed: bool) {
    TABS.replace(Strip {
        labels,
        selected,
        saved,
    });
    unsafe {
        SetWindowTextW(
            control(hwnd, STAR),
            wide(if saved { "★" } else { "☆" }).as_ptr(),
        );
        if !LOADING.get() {
            SetWindowTextW(
                control(hwnd, RELOAD),
                wide(if failed { "重试" } else { "刷新" }).as_ptr(),
            );
            InvalidateRect(control(hwnd, RELOAD), std::ptr::null(), 1);
        }
        InvalidateRect(control(hwnd, STAR), std::ptr::null(), 1);
        InvalidateRect(hwnd, std::ptr::null(), 1);
    }
}

fn slots(width: i32, dpi: i32, tabs: &Strip) -> (usize, usize, i32) {
    let mut available = (width - 46 * dpi / 96).max(1);
    let minimum = (106 * dpi / 96).max(1);
    if tabs.labels.len() > (available / minimum) as usize {
        available = (available - 34 * dpi / 96).max(1);
    }
    let capacity = (available / minimum).max(1) as usize;
    let count = capacity.min(tabs.labels.len());
    let first = (tabs.selected + 1).saturating_sub(count);
    let size = (available / count.max(1) as i32).min(215 * dpi / 96);
    (first, count, size.max(1))
}

pub fn tab_click(hwnd: HWND, coords: LPARAM) {
    if control(hwnd, BACK).is_null() {
        return;
    }
    let dpi = unsafe { GetDpiForWindow(hwnd) } as i32;
    let left = (coords as i16) as i32 - 6 * dpi / 96;
    let top = ((coords >> 16) as i16) as i32;
    if left < 0 || top < 0 || top >= HEIGHT * dpi / 96 {
        return;
    }
    let mut rect = RECT::default();
    unsafe {
        GetClientRect(hwnd, &mut rect);
    }
    TABS.with_borrow(|tabs| {
        let (first, count, size) = slots(rect.right, dpi, tabs);
        let index = left / size;
        if index < count as i32 {
            let selected = first + index as usize;
            if selected == tabs.selected && left % size >= size - 28 * dpi / 96 {
                tabs::emit(Action::Close);
            } else {
                tabs::emit(Action::Select(selected));
            }
        } else if left - count as i32 * size < 36 * dpi / 96 {
            tabs::emit(Action::Draft);
        } else if count < tabs.labels.len() && left - count as i32 * size < 70 * dpi / 96 {
            tabs::emit(Action::TabMenu);
        }
    });
}

pub fn draw(hwnd: HWND, dc: HDC, width: i32) {
    let [_, ink, selected, _, muted] = PALETTE.get();
    let dpi = unsafe { GetDpiForWindow(hwnd) } as i32;
    let px = |n: i32| n * dpi / 96;
    let bottom = px(HEIGHT);
    TABS.with_borrow(|tabs| unsafe {
        let save = SaveDC(dc);
        SetBkMode(dc, TRANSPARENT as i32);
        SelectObject(dc, FONT.get());
        SelectObject(dc, GetStockObject(NULL_PEN));
        SelectObject(dc, GetStockObject(DC_BRUSH));
        let text = |label: &str, left: i32, right: i32, color: u32| {
            SetTextColor(dc, color);
            let mut rect = RECT {
                left,
                top: px(4),
                right,
                bottom,
            };
            DrawTextW(
                dc,
                wide(label).as_ptr(),
                -1,
                &mut rect,
                DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
        };
        let (first, count, size) = slots(width, dpi, tabs);
        let icon = SendMessageW(hwnd, WM_GETICON, ICON_SMALL as usize, 0) as HICON;
        for index in 0..count {
            let left = px(6) + index as i32 * size;
            let right = left + size;
            let current = first + index == tabs.selected;
            if current {
                SetDCBrushColor(dc, selected);
                RoundRect(dc, left, px(4), right, bottom, px(13), px(13));
                Rectangle(dc, left, bottom - px(8), right, bottom);
                text("×", right - px(20), right, muted);
            }
            if !icon.is_null() {
                DrawIconEx(
                    dc,
                    left + px(10),
                    px(11),
                    icon,
                    px(16),
                    px(16),
                    0,
                    null_mut(),
                    DI_NORMAL,
                );
            }
            text(
                &tabs.labels[first + index],
                left + px(32),
                right - px(if current { 26 } else { 5 }),
                if current { ink } else { muted },
            );
        }
        let end = px(6) + count as i32 * size;
        text("＋", end + px(10), end + px(34), muted);
        if count < tabs.labels.len() {
            text("⌄", end + px(45), end + px(68), muted);
        }
        RestoreDC(dc, save);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overflow_keeps_current_and_menu_visible() {
        for dpi in [96, 120, 144, 192] {
            let width = 700 * dpi / 96;
            for selected in 0..32 {
                let tabs = Strip {
                    labels: vec![String::new(); 32],
                    selected,
                    saved: false,
                };
                let (first, count, size) = slots(width, dpi, &tabs);
                assert!((first..first + count).contains(&selected));
                assert!(size * count as i32 + 76 * dpi / 96 <= width);
            }
        }
    }
}
