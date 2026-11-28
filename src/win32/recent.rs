//! Recent folders from Windows itself: `%APPDATA%\Microsoft\Windows\Recent\*.lnk`
//! (every file or folder opened through the shell). A file's parent folder counts as
//! a recently used folder, which is what Listary's "recent folders" list shows too.

use crate::plog;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use windows::core::{Interface, HSTRING, PCWSTR};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED, STGM_READ,
};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

/// How many of the newest shortcuts to resolve (each is a small file read).
const SCAN_LINKS: usize = 80;

/// Newest-first folders taken from the Windows Recent list, existing local folders only.
pub fn windows_recent_folders(limit: usize) -> Vec<String> {
    let Some(dir) = std::env::var_os("APPDATA")
        .map(|a| PathBuf::from(a).join(r"Microsoft\Windows\Recent"))
    else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut links: Vec<(std::time::SystemTime, PathBuf)> = entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    links.sort_by(|a, b| b.0.cmp(&a.0));

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    unsafe {
        let should_uninit = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        if let Ok(link) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) {
            if let Ok(persist) = link.cast::<IPersistFile>() {
                for (_, lnk) in links.iter().take(SCAN_LINKS) {
                    if out.len() >= limit {
                        break;
                    }
                    let h = HSTRING::from(lnk.as_os_str());
                    if persist.Load(PCWSTR(h.as_ptr()), STGM_READ).is_err() {
                        continue;
                    }
                    let mut buf = [0u16; 1024];
                    if link.GetPath(&mut buf, std::ptr::null_mut(), 0).is_err() {
                        continue;
                    }
                    let len = buf.iter().position(|&c| c == 0).unwrap_or(0);
                    let target = String::from_utf16_lossy(&buf[..len]);
                    if let Some(folder) = folder_of(&target) {
                        if seen.insert(folder.to_ascii_lowercase()) {
                            out.push(folder);
                        }
                    }
                }
            }
        }
        if should_uninit {
            CoUninitialize();
        }
    }
    plog!("recent: {} Windows recent folders", out.len());
    out
}

/// The folder a recent item stands for: the item itself if it is a folder, else its parent.
/// Network paths are skipped because checking an offline share can hang for seconds.
fn folder_of(target: &str) -> Option<String> {
    if target.is_empty() || target.starts_with(r"\\") {
        return None;
    }
    let p = Path::new(target);
    let folder = if p.is_dir() { p.to_path_buf() } else { p.parent()?.to_path_buf() };
    folder.is_dir().then(|| folder.to_string_lossy().to_string())
}

/// Folder shown in a file dialog's address bar ("Address: C:\Foo" → `C:\Foo`).
pub fn folder_from_address_text(text: &str) -> Option<String> {
    let (_, rest) = text.split_once(": ")?;
    let rest = rest.trim();
    Path::new(rest).is_dir().then(|| rest.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_address_bar_text() {
        let win = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        assert_eq!(folder_from_address_text(&format!("Address: {win}")), Some(win.clone()));
        assert_eq!(folder_from_address_text("Address: Libraries"), None);
        assert_eq!(folder_from_address_text("nothing"), None);
        assert_eq!(folder_of(&format!(r"{win}\notepad.exe")), Some(win));
    }
}
