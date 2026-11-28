//! Windows 11 Explorer (`CabinetWClass`) tab enumeration and navigation.
//!
//! Every tab is a separate `IShellWindows` item, but `IWebBrowserApp::HWND` returns the
//! same top-level `CabinetWClass` for all of them, so it cannot tell tabs apart. Each
//! tab's `IShellBrowser::GetWindow()` returns its own `ShellTabWindowClass` child, and
//! only the selected tab's child is visible. The old "window title == LocationName"
//! heuristic broke on duplicate folder names and on titles like
//! "Downloads and 2 more tabs - File Explorer", so it is now only a fallback.

use crate::plog;
use crate::win32::{get_window_class, get_window_title, is_window_elevated, url_to_windows_path};
use std::collections::HashSet;
use std::path::Path;
use windows::core::{w, Interface, PCWSTR, VARIANT};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, MAX_PATH};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IServiceProvider,
    CLSCTX_ALL, COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::{
    IFolderView, IPersistFolder2, IShellBrowser, IShellWindows, IWebBrowserApp,
    SHGetPathFromIDListW, SID_STopLevelBrowser, ShellWindows,
};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, FindWindowExW, IsWindowVisible};

#[derive(Debug, Clone)]
pub struct ExplorerTab {
    pub path: String,
    pub is_active: bool,
    pub window_hwnd: isize,
}

/// One `IShellWindows` item resolved to its window/tab handles.
struct ShellItem {
    browser: IWebBrowserApp,
    shell_browser: Option<IShellBrowser>,
    top_hwnd: isize,
    tab_hwnd: isize,
}

/// Runs `f` with COM initialised (STA) on the current thread.
fn with_com<T>(f: impl FnOnce() -> T) -> T {
    unsafe {
        let should_uninit = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let r = f();
        if should_uninit {
            CoUninitialize();
        }
        r
    }
}

unsafe fn shell_items() -> Result<Vec<ShellItem>, String> {
    let sw: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)
        .map_err(|e| format!("CoCreateInstance(ShellWindows) failed: {e}"))?;
    let count = sw.Count().map_err(|e| format!("IShellWindows::Count failed: {e}"))?;
    let mut out = Vec::new();
    for i in 0..count {
        let Ok(disp) = sw.Item(&VARIANT::from(i)) else { continue };
        let Ok(browser) = disp.cast::<IWebBrowserApp>() else { continue };
        let Ok(top) = browser.HWND() else { continue };
        let shell_browser = browser
            .cast::<IServiceProvider>()
            .ok()
            .and_then(|sp| sp.QueryService::<IShellBrowser>(&SID_STopLevelBrowser).ok());
        let tab_hwnd = shell_browser
            .as_ref()
            .and_then(|sb| sb.GetWindow().ok())
            .map_or(0, |h| h.0 as isize);
        out.push(ShellItem { browser, shell_browser, top_hwnd: top.0 as isize, tab_hwnd });
    }
    Ok(out)
}

/// The selected tab of an Explorer window: the first visible `ShellTabWindowClass` child.
pub fn active_tab_hwnd(explorer: HWND) -> Option<isize> {
    unsafe {
        let mut first = None;
        let mut after = HWND::default();
        for _ in 0..64 {
            let Ok(tab) = FindWindowExW(explorer, after, w!("ShellTabWindowClass"), PCWSTR::null())
            else {
                break;
            };
            if tab.0.is_null() {
                break;
            }
            if IsWindowVisible(tab).as_bool() {
                return Some(tab.0 as isize);
            }
            first.get_or_insert(tab.0 as isize);
            after = tab;
        }
        first
    }
}

/// Picks the active item among one window's items: `ShellTabWindowClass` match first,
/// then the title/LocationName heuristic QuickSwitch uses.
fn pick_active_index(
    active_tab: Option<isize>,
    tab_hwnds: &[isize],
    win_title: &str,
    location_names: &[String],
) -> Option<usize> {
    if let Some(t) = active_tab {
        if let Some(i) = tab_hwnds.iter().position(|h| *h == t) {
            return Some(i);
        }
    }
    let bare = win_title.strip_suffix(" - File Explorer").unwrap_or(win_title);
    location_names
        .iter()
        .position(|n| !n.is_empty() && (n == win_title || n == bare))
}

/// Enumerates open Explorer tabs, front window first and each window's selected tab first.
pub fn enumerate_explorer_tabs() -> Vec<ExplorerTab> {
    let windows = collect_explorer_windows_z_order();
    if windows.is_empty() {
        return Vec::new();
    }
    with_com(|| unsafe {
        let items = match shell_items() {
            Ok(v) => v,
            Err(e) => {
                plog!("explorer: {e}");
                return Vec::new();
            }
        };

        let mut result = Vec::new();
        let mut seen = HashSet::new();
        for &win in &windows {
            let win_id = win.0 as isize;
            let mine: Vec<&ShellItem> = items.iter().filter(|i| i.top_hwnd == win_id).collect();
            let tab_hwnds: Vec<isize> = mine.iter().map(|i| i.tab_hwnd).collect();
            let names: Vec<String> = mine
                .iter()
                .map(|i| i.browser.LocationName().map(|b| b.to_string()).unwrap_or_default())
                .collect();
            let active_tab = active_tab_hwnd(win);
            let title = get_window_title(win);
            let active_idx = pick_active_index(active_tab, &tab_hwnds, &title, &names);

            let mut order: Vec<usize> = (0..mine.len()).collect();
            if let Some(a) = active_idx {
                order.retain(|&i| i != a);
                order.insert(0, a);
            }
            for i in order {
                let item = mine[i];
                let path = item
                    .shell_browser
                    .as_ref()
                    .and_then(|sb| path_from_shell_browser(sb))
                    .or_else(|| {
                        item.browser
                            .LocationURL()
                            .ok()
                            .and_then(|u| url_to_windows_path(&u.to_string()))
                    });
                let Some(path) = path.filter(|p| Path::new(p).exists()) else { continue };
                if seen.insert(path.to_ascii_lowercase()) {
                    result.push(ExplorerTab {
                        path,
                        is_active: Some(i) == active_idx,
                        window_hwnd: win_id,
                    });
                }
            }
            plog!(
                "explorer: window {win_id} '{title}' items={} active_tab={active_tab:?} active_idx={active_idx:?}",
                mine.len()
            );
        }
        result
    })
}

unsafe fn path_from_shell_browser(sb: &IShellBrowser) -> Option<String> {
    let sv = sb.QueryActiveShellView().ok()?;
    let fv: IFolderView = sv.cast().ok()?;
    let pf: IPersistFolder2 = fv.GetFolder().ok()?;
    let pidl = pf.GetCurFolder().ok()?;
    let mut buf = [0u16; MAX_PATH as usize];
    let ok = SHGetPathFromIDListW(pidl, &mut buf).as_bool();
    CoTaskMemFree(Some(pidl as *const _));
    if !ok {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let path = String::from_utf16_lossy(&buf[..len]);
    (!path.is_empty()).then_some(path)
}

fn collect_explorer_windows_z_order() -> Vec<HWND> {
    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if IsWindowVisible(hwnd).as_bool()
            && get_window_class(hwnd) == "CabinetWClass"
            && !is_window_elevated(hwnd)
        {
            (*(lparam.0 as *mut Vec<HWND>)).push(hwnd);
        }
        BOOL(1)
    }
    let mut list: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut list as *mut _ as isize));
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_tab_prefers_shell_tab_hwnd_over_title() {
        let names = vec!["Docs".to_string(), "Docs".to_string(), "Downloads".to_string()];
        // Two tabs both named "Docs": the HWND match picks the right one.
        assert_eq!(
            pick_active_index(Some(22), &[11, 22, 33], "Docs - File Explorer", &names),
            Some(1)
        );
        // Win11 multi-tab title still resolves through the HWND.
        assert_eq!(
            pick_active_index(
                Some(33),
                &[11, 22, 33],
                "Downloads and 2 more tabs - File Explorer",
                &names
            ),
            Some(2)
        );
        // No HWND info: fall back to the title heuristic.
        assert_eq!(
            pick_active_index(None, &[0, 0, 0], "Downloads - File Explorer", &names),
            Some(2)
        );
        assert_eq!(pick_active_index(None, &[0, 0, 0], "Something else", &names), None);
    }
}
