//! Notification-area icon: a drawn PathSnap glyph (white folder on a blue rounded
//! square), added with result logging, retried while Explorer is not ready, and
//! re-added when Explorer restarts (`TaskbarCreated`).

use crate::plog;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use windows::core::w;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, LoadIconW, RegisterWindowMessageW, HICON, ICONINFO, IDI_APPLICATION,
};

const ICON_ID: u32 = 1;
const SIZE: usize = 32;
static ICON: AtomicIsize = AtomicIsize::new(0);
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

/// Message id Explorer broadcasts after (re)starting the taskbar.
pub fn taskbar_created_msg() -> u32 {
    let v = TASKBAR_CREATED.load(Ordering::Relaxed);
    if v != 0 {
        return v;
    }
    let v = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    TASKBAR_CREATED.store(v, Ordering::Relaxed);
    v
}

/// BGRA pixels (straight alpha) for the PathSnap glyph.
pub fn glyph_pixels() -> Vec<u8> {
    let mut px = vec![0u8; SIZE * SIZE * 4];
    let inside_rounded = |x: f32, y: f32, l: f32, t: f32, r: f32, b: f32, rad: f32| -> bool {
        let cx = x.clamp(l + rad, r - rad);
        let cy = y.clamp(t + rad, b - rad);
        x >= l && x <= r && y >= t && y <= b && (x - cx).powi(2) + (y - cy).powi(2) <= rad * rad
    };
    for yi in 0..SIZE {
        for xi in 0..SIZE {
            // 4x4 supersampling for smooth edges.
            let (mut bg, mut fg) = (0u32, 0u32);
            for sy in 0..4 {
                for sx in 0..4 {
                    let x = xi as f32 + (sx as f32 + 0.5) / 4.0;
                    let y = yi as f32 + (sy as f32 + 0.5) / 4.0;
                    if inside_rounded(x, y, 0.5, 0.5, 31.5, 31.5, 7.0) {
                        bg += 1;
                        let tab = inside_rounded(x, y, 6.0, 8.0, 15.0, 13.0, 1.5);
                        let body = inside_rounded(x, y, 6.0, 11.0, 26.0, 24.0, 2.0);
                        if tab || body {
                            fg += 1;
                        }
                    }
                }
            }
            let (a_bg, a_fg) = (bg as f32 / 16.0, fg as f32 / 16.0);
            // Blue #2F6FDB background, white folder.
            let mix = |c: f32| (c * (1.0 - a_fg / a_bg.max(1e-6)) + 255.0 * (a_fg / a_bg.max(1e-6))) as u8;
            let i = (yi * SIZE + xi) * 4;
            px[i] = mix(219.0);
            px[i + 1] = mix(111.0);
            px[i + 2] = mix(47.0);
            px[i + 3] = (a_bg * 255.0) as u8;
        }
    }
    px
}

fn icon_handle() -> HICON {
    let cached = ICON.load(Ordering::Relaxed);
    if cached != 0 {
        return HICON(cached as *mut _);
    }
    let icon = unsafe {
        let px = glyph_pixels();
        let color = CreateBitmap(SIZE as i32, SIZE as i32, 1, 32, Some(px.as_ptr() as *const _));
        let mask_bits = vec![0u8; SIZE * SIZE / 8];
        let mask = CreateBitmap(SIZE as i32, SIZE as i32, 1, 1, Some(mask_bits.as_ptr() as *const _));
        let info = ICONINFO { fIcon: true.into(), xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
        let made = CreateIconIndirect(&info);
        let _ = DeleteObject(color);
        let _ = DeleteObject(mask);
        made.unwrap_or_else(|e| {
            plog!("tray: CreateIconIndirect failed ({e}); using the stock icon");
            LoadIconW(None, IDI_APPLICATION).unwrap_or_default()
        })
    };
    ICON.store(icon.0 as isize, Ordering::Relaxed);
    icon
}

fn base_data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: ICON_ID,
        ..Default::default()
    }
}

/// Adds the icon. Returns false (and logs) when Explorer refuses, e.g. not running yet.
pub fn add(hwnd: HWND, callback_msg: u32) -> bool {
    let mut nid = base_data(hwnd);
    nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    nid.uCallbackMessage = callback_msg;
    nid.hIcon = icon_handle();
    let tip: Vec<u16> = "PathSnap - Quick Folder Switcher".encode_utf16().collect();
    let n = tip.len().min(nid.szTip.len() - 1);
    nid.szTip[..n].copy_from_slice(&tip[..n]);
    unsafe {
        // Drop a stale entry first (e.g. after a crash left a ghost icon).
        let _ = Shell_NotifyIconW(NIM_DELETE, &base_data(hwnd));
        let ok = Shell_NotifyIconW(NIM_ADD, &nid).as_bool();
        plog!("tray: NIM_ADD ok={ok}");
        ok
    }
}

pub fn remove(hwnd: HWND) {
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &base_data(hwnd));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyph_has_opaque_body_transparent_corners_and_white_folder() {
        let px = glyph_pixels();
        let at = |x: usize, y: usize| &px[(y * SIZE + x) * 4..(y * SIZE + x) * 4 + 4];
        assert_eq!(at(0, 0)[3], 0, "corner should be transparent");
        assert_eq!(at(28, 4), &[219, 111, 47, 255], "background should be opaque blue");
        assert_eq!(at(16, 18), &[255, 255, 255, 255], "folder body should be white");
    }
}
