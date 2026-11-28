//! One PathSnap per session. A second launch would fail to register the hotkeys and
//! add a second tray icon, so it asks the running copy to open its settings and exits.

use crate::plog;
use windows::core::w;
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, LPARAM, WPARAM};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, FindWindowW, ASFW_ANY, PostMessageW, WM_COMMAND};

/// Returns true if this process is the only PathSnap; otherwise signals the running one.
pub fn acquire() -> bool {
    unsafe {
        // The handle is intentionally leaked: the mutex must live as long as the process.
        let _mutex = CreateMutexW(None, true, w!("Local\\PathSnap.SingleInstance"));
        if GetLastError() != ERROR_ALREADY_EXISTS {
            return true;
        }
        plog!("startup: PathSnap is already running; opening its settings instead");
        if let Ok(h) = FindWindowW(w!("PathSnapTrayMonitorWnd"), None) {
            if !h.0.is_null() {
                // We were just launched by the user, so we may lend foreground rights.
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                let _ = PostMessageW(
                    h,
                    WM_COMMAND,
                    WPARAM(crate::win32::tray::MENU_SETTINGS),
                    LPARAM(0),
                );
            }
        }
        false
    }
}
