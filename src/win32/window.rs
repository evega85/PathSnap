//! Win32-side control of the eframe main window.
//!
//! eframe 0.29 only runs `App::update` while its window is visible: a hidden window
//! gets no `WM_PAINT`, so `request_repaint()` from another thread never wakes it.
//! The tray/hotkey thread therefore shows, sizes, positions and focuses the window
//! itself through Win32, and the UI thread hides it the same way. egui never toggles
//! visibility after startup.

use crate::config::PanelSide;
use crate::plog;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, HMONITOR, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, GetCursorPos, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, GWL_EXSTYLE, HWND_TOPMOST, SWP_NOACTIVATE,
    SWP_SHOWWINDOW, SW_HIDE, SW_SHOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
/// True while Settings / Updater own the window; the dialog panel then stays away.
static MODAL: AtomicBool = AtomicBool::new(false);
static BOTTOM_EXPANDED: AtomicBool = AtomicBool::new(false);

/// Grow (search running) or shrink the bottom strip. True if the state changed.
pub fn set_bottom_expanded(expanded: bool) -> bool {
    BOTTOM_EXPANDED.swap(expanded, Ordering::SeqCst) != expanded
}

pub fn set_modal(on: bool) {
    MODAL.store(on, Ordering::SeqCst);
}

pub fn is_modal() -> bool {
    MODAL.load(Ordering::SeqCst)
}

/// Panel mode: clicks never take focus away from the file dialog.
fn set_noactivate(main: HWND, on: bool) {
    unsafe {
        let ex = GetWindowLongPtrW(main, GWL_EXSTYLE);
        let bits = (WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) as isize;
        let new = if on { ex | bits } else { ex & !bits };
        if new != ex {
            SetWindowLongPtrW(main, GWL_EXSTYLE, new);
        }
    }
}

/// Toggle only WS_EX_NOACTIVATE (keeps WS_EX_TOOLWINDOW, so no taskbar button).
fn set_activatable(main: HWND, activatable: bool) {
    unsafe {
        let ex = GetWindowLongPtrW(main, GWL_EXSTYLE);
        let bit = WS_EX_NOACTIVATE.0 as isize;
        let new = if activatable { ex & !bit } else { ex | bit };
        if new != ex {
            SetWindowLongPtrW(main, GWL_EXSTYLE, new);
        }
    }
}

/// The user clicked the panel's search box: let the panel take the keyboard.
pub fn focus_panel() -> bool {
    let Some(main) = main_hwnd() else { return false };
    set_activatable(main, true);
    force_foreground(main)
}

/// Whether the panel currently has the keyboard.
pub fn is_main_foreground() -> bool {
    main_hwnd().is_some_and(|m| unsafe { GetForegroundWindow() } == m)
}

/// Back to click-through mode; hand the keyboard back to the dialog.
pub fn return_focus(dialog: HWND) {
    if let Some(main) = main_hwnd() {
        set_activatable(main, false);
    }
    unsafe {
        if IsWindow(dialog).as_bool() {
            force_foreground(dialog);
        }
    }
}

/// Re-arm click-through after the panel lost the keyboard on its own.
pub fn restore_noactivate() {
    if let Some(main) = main_hwnd() {
        set_activatable(main, false);
    }
}

/// Visible frame of a window (without Win10/11's invisible resize borders).
pub fn frame_rect(hwnd: HWND) -> Option<RECT> {
    unsafe {
        let mut r = RECT::default();
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut _ as *mut _,
            std::mem::size_of::<RECT>() as u32,
        )
        .is_ok()
        {
            return Some(r);
        }
        GetWindowRect(hwnd, &mut r).ok().map(|_| r)
    }
}

/// Panel size in DIPs. Side panels: fixed width, height follows the dialog within
/// limits. Bottom strip: dialog width (at least `BOTTOM_MIN_W`), fixed height.
pub const SIDE_WIDTH: f32 = 320.0;
pub const SIDE_MIN_H: f32 = 360.0;
pub const SIDE_MAX_H: f32 = 640.0;
pub const BOTTOM_HEIGHT: f32 = 300.0;
/// Bottom strip before any search: half height, grows to `BOTTOM_HEIGHT` on typing.
pub const BOTTOM_COMPACT_HEIGHT: f32 = 150.0;
pub const BOTTOM_MIN_W: f32 = 760.0;

/// Bottom strip placement (physical px): below the dialog, else above it, else inside
/// its bottom edge. Spans the dialog width (at least `min_w`), kept inside `work`.
pub fn compute_dock_bottom(work: RECT, frame: RECT, min_w: i32, h: i32, gap: i32) -> (i32, i32, i32) {
    let w = (frame.right - frame.left).max(min_w).min(work.right - work.left);
    let x = frame.left.min(work.right - w).max(work.left);
    let y = if frame.bottom + gap + h <= work.bottom {
        frame.bottom + gap
    } else if frame.top - gap - h >= work.top {
        frame.top - gap - h
    } else {
        (frame.bottom - h - gap).max(work.top)
    };
    (x, y, w)
}

/// Where the panel goes (physical px): on the preferred side of the dialog, else the
/// other side, else inside the dialog's preferred edge; top-aligned with the dialog
/// and kept inside `work`.
pub fn compute_dock(work: RECT, frame: RECT, w: i32, h: i32, gap: i32, prefer_left: bool) -> (i32, i32) {
    let right = (frame.right + gap + w <= work.right).then_some(frame.right + gap);
    let left = (frame.left - gap - w >= work.left).then_some(frame.left - gap - w);
    let inside = if prefer_left {
        (frame.left + gap).min(work.right - w)
    } else {
        (frame.right - w - gap).max(work.left)
    };
    let x = if prefer_left { left.or(right) } else { right.or(left) }.unwrap_or(inside);
    let y = frame.top.min(work.bottom - h).max(work.top);
    (x, y)
}

fn monitor_info_and_scale(hwnd: HWND) -> (RECT, f32) {
    unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(monitor, &mut mi);
        let (mut dx, mut dy) = (96u32, 96u32);
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).is_err() {
            dx = 96;
        }
        (mi.rcWork, dx as f32 / 96.0)
    }
}

/// Shows the folder panel docked beside `dialog` without activating it.
/// Height follows the dialog, clamped to `min_h..=max_h` DIPs.
pub fn present_panel(dialog: HWND, side: PanelSide) {
    let Some(main) = main_hwnd() else { return };
    let Some(frame) = frame_rect(dialog) else { return };
    let (work, scale) = monitor_info_and_scale(dialog);
    let gap = (10.0 * scale) as i32;
    let px = |dip: f32| (dip * scale).round() as i32;
    let (x, y, w, h) = if side == PanelSide::Bottom {
        let h = px(if BOTTOM_EXPANDED.load(Ordering::SeqCst) { BOTTOM_HEIGHT } else { BOTTOM_COMPACT_HEIGHT });
        let (x, y, w) = compute_dock_bottom(work, frame, px(BOTTOM_MIN_W), h, gap);
        (x, y, w, h)
    } else {
        let w = px(SIDE_WIDTH);
        let h = ((frame.bottom - frame.top) as f32)
            .clamp(SIDE_MIN_H * scale, SIDE_MAX_H * scale)
            .round() as i32;
        let (x, y) = compute_dock(work, frame, w, h, gap, side == PanelSide::Left);
        (x, y, w, h)
    };
    set_noactivate(main, true);
    unsafe {
        let visible = IsWindowVisible(main).as_bool();
        let passes = if visible { 1 } else { 2 };
        for _ in 0..passes {
            let _ = SetWindowPos(main, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
        if !visible {
            plog!("panel: shown for dialog {} at ({x},{y},{w}x{h})", dialog.0 as isize);
        }
    }
}

pub fn set_main_hwnd(hwnd: isize) {
    MAIN_HWND.store(hwnd, Ordering::SeqCst);
}

pub fn main_hwnd() -> Option<HWND> {
    match MAIN_HWND.load(Ordering::SeqCst) {
        0 => None,
        v => Some(HWND(v as *mut _)),
    }
}

pub fn is_main_window(hwnd: HWND) -> bool {
    main_hwnd().is_some_and(|m| m == hwnd)
}

pub fn is_main_visible() -> bool {
    main_hwnd().is_some_and(|m| unsafe { IsWindowVisible(m).as_bool() })
}

/// Pure placement math (physical pixels): centre `size` over `anchor` (or the upper
/// third of `work` when there is no anchor) and clamp it inside `work`.
pub fn compute_placement(work: RECT, anchor: Option<RECT>, w: i32, h: i32) -> (i32, i32) {
    let (mut x, mut y) = match anchor {
        Some(a) => (a.left + (a.right - a.left - w) / 2, a.top + (a.bottom - a.top - h) / 2),
        None => (
            work.left + (work.right - work.left - w) / 2,
            work.top + (work.bottom - work.top) / 4,
        ),
    };
    x = x.min(work.right - w).max(work.left);
    y = y.min(work.bottom - h).max(work.top);
    (x, y)
}

/// Shows the main window at `logical` size (DIPs) over `anchor`, topmost and focused.
pub fn present(anchor: Option<HWND>, logical: (f32, f32)) {
    let Some(main) = main_hwnd() else {
        plog!("present: main HWND not known yet");
        return;
    };
    set_noactivate(main, false);
    unsafe {
        let anchor = anchor.filter(|a| IsWindow(*a).as_bool() && !IsIconic(*a).as_bool());
        let monitor: HMONITOR = match anchor {
            Some(a) => MonitorFromWindow(a, MONITOR_DEFAULTTONEAREST),
            None => {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)
            }
        };
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(monitor, &mut mi);
        let (mut dpi_x, mut dpi_y) = (96u32, 96u32);
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_err() {
            dpi_x = 96;
        }
        let scale = dpi_x as f32 / 96.0;
        let w = (logical.0 * scale).round() as i32;
        let h = (logical.1 * scale).round() as i32;

        let anchor_rect = anchor.and_then(|a| {
            let mut r = RECT::default();
            GetWindowRect(a, &mut r).ok().map(|_| r)
        });
        let (x, y) = compute_placement(mi.rcWork, anchor_rect, w, h);

        // Twice: the first move may cross monitors and trigger WM_DPICHANGED, which
        // makes winit apply its own suggested rect; the second pins ours.
        for _ in 0..2 {
            let _ = SetWindowPos(main, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE);
        }
        let _ = SetWindowPos(main, HWND_TOPMOST, x, y, w, h, SWP_SHOWWINDOW);
        let _ = ShowWindow(main, SW_SHOW);
        let focused = force_foreground(main);
        plog!(
            "present: anchor={:?} rect=({x},{y},{w}x{h}) dpi={dpi_x} foreground={focused}",
            anchor.map(|a| a.0 as isize)
        );
    }
}

/// Hides the main window and hands focus back to `restore_to` (dialog / Explorer).
#[track_caller]
pub fn hide(restore_to: Option<isize>) {
    let Some(main) = main_hwnd() else { return };
    BOTTOM_EXPANDED.store(false, Ordering::SeqCst);
    unsafe {
        if IsWindowVisible(main).as_bool() {
            plog!("window: hide (from {})", std::panic::Location::caller());
        }
        let _ = ShowWindow(main, SW_HIDE);
        if let Some(t) = restore_to.map(|v| HWND(v as *mut _)) {
            if IsWindow(t).as_bool() {
                let _ = SetForegroundWindow(t);
            }
        }
    }
}

/// `SetForegroundWindow` with the AttachThreadInput fallback for when Windows'
/// foreground lock refuses a plain call. Returns whether `hwnd` ended up foreground.
pub fn force_foreground(hwnd: HWND) -> bool {
    unsafe {
        if SetForegroundWindow(hwnd).as_bool() && GetForegroundWindow() == hwnd {
            return true;
        }
        let fg = GetForegroundWindow();
        let fg_tid = GetWindowThreadProcessId(fg, None);
        let cur_tid = GetCurrentThreadId();
        let attached = fg_tid != 0
            && fg_tid != cur_tid
            && windows::Win32::System::Threading::AttachThreadInput(cur_tid, fg_tid, true).as_bool();
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(hwnd);
        if attached {
            let _ = windows::Win32::System::Threading::AttachThreadInput(cur_tid, fg_tid, false);
        }
        GetForegroundWindow() == hwnd
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(l: i32, t: i32, rt: i32, b: i32) -> RECT {
        RECT { left: l, top: t, right: rt, bottom: b }
    }

    #[test]
    fn docks_beside_dialog_or_falls_back() {
        let work = r(0, 0, 1920, 1040);
        // Room on the right.
        assert_eq!(compute_dock(work, r(100, 100, 900, 700), 300, 600, 8, false), (908, 100));
        // Dialog hugging the right edge: dock left.
        assert_eq!(compute_dock(work, r(1000, 100, 1900, 700), 300, 600, 8, false), (692, 100));
        // Maximised dialog: overlay inside its right edge, clamped vertically.
        assert_eq!(compute_dock(work, r(0, 0, 1920, 1040), 300, 600, 8, false), (1612, 0));
        assert_eq!(compute_dock(work, r(100, 800, 900, 1000), 300, 600, 8, false), (908, 440));
        // Left preferred: left when it fits, right when it does not, inside-left when neither.
        assert_eq!(compute_dock(work, r(1000, 100, 1900, 700), 300, 600, 8, true), (692, 100));
        assert_eq!(compute_dock(work, r(100, 100, 900, 700), 300, 600, 8, true), (908, 100));
        assert_eq!(compute_dock(work, r(0, 0, 1920, 1040), 300, 600, 8, true), (8, 0));
    }

    #[test]
    fn docks_below_above_or_inside_bottom_edge() {
        let work = r(0, 0, 1920, 1040);
        // Room below: full dialog width, just under it.
        assert_eq!(compute_dock_bottom(work, r(100, 100, 1100, 700), 640, 230, 8), (100, 708, 1000));
        // Narrow dialog: strip widened to the minimum, shifted to stay on screen.
        assert_eq!(compute_dock_bottom(work, r(1500, 100, 1800, 500), 640, 230, 8), (1280, 508, 640));
        // Dialog near the bottom: strip goes above it.
        assert_eq!(compute_dock_bottom(work, r(100, 600, 1100, 1000), 640, 230, 8), (100, 362, 1000));
        // Maximised: inside its bottom edge.
        assert_eq!(compute_dock_bottom(work, r(0, 0, 1920, 1040), 640, 230, 8), (0, 802, 1920));
    }

    #[test]
    fn centres_over_anchor_and_clamps_to_work_area() {
        let work = r(0, 0, 1920, 1040);
        assert_eq!(compute_placement(work, Some(r(100, 100, 900, 700)), 600, 400), (200, 200));
        // Anchor hanging off the right edge: clamp inside the work area.
        assert_eq!(compute_placement(work, Some(r(1700, 900, 2100, 1100)), 600, 400), (1320, 640));
        // No anchor: horizontally centred, upper third.
        assert_eq!(compute_placement(work, None, 600, 400), (660, 260));
        // Secondary monitor with negative coordinates.
        let w2 = r(-1920, 0, 0, 1080);
        assert_eq!(compute_placement(w2, None, 600, 400), (-1260, 270));
    }
}
