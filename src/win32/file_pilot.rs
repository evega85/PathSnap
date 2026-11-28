//! File Pilot (`FPilot.exe`) folder discovery.
//!
//! Measured on File Pilot v0.7.0:
//! - Main window class `File Pilot`, title `"<name> (<path>) - File Pilot v0.7.0"`. This
//!   is the live active-panel folder.
//! - `%LOCALAPPDATA%\Voidstar\FilePilot\FPilot-Session.json`: `Layout.Panels[]` with
//!   `ID`, `Path` (forward slashes, bare `D:` for roots), `Hidden`, plus
//!   `Layout.SelectedPanel`. Written by File Pilot itself, so it can lag the live view.
//! - `%APPDATA%\Voidstar\FilePilot\FPilot-UserData.json`: `Recents[]` with `Path` and
//!   `Ordinal` (higher = newer).
//!
//! The old code looked in `Voidstar\File Pilot` (with a space) and its path scraper did
//! not stop at `)`, so it never returned anything.

use crate::plog;
use crate::win32::{get_process_name_for_hwnd, get_window_title};
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, IsWindowVisible};

const MAX_RECENTS: usize = 6;

#[derive(Debug, Clone)]
pub struct FilePilotPath {
    pub path: String,
    pub is_active: bool,
    /// From File Pilot's history rather than an open panel.
    pub is_recent: bool,
}

/// Returns File Pilot folders, the live active folder first. Empty if File Pilot is not running.
pub fn enumerate_file_pilot_paths() -> Vec<FilePilotPath> {
    let windows = collect_fpilot_windows();
    if windows.is_empty() {
        return Vec::new();
    }

    let mut out: Vec<FilePilotPath> = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |p: String, active: bool, recent: bool, out: &mut Vec<FilePilotPath>| {
        if Path::new(&p).is_dir() && seen.insert(p.to_ascii_lowercase()) {
            out.push(FilePilotPath { path: p, is_active: active, is_recent: recent });
        }
    };

    for hwnd in &windows {
        let title = get_window_title(*hwnd);
        match path_from_title(&title) {
            Some(p) => push(p, out.is_empty(), false, &mut out),
            None => plog!("file_pilot: no path in title '{title}'"),
        }
    }

    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let roaming = std::env::var_os("APPDATA").map(PathBuf::from);
    if let Some(text) = local
        .map(|d| d.join(r"Voidstar\FilePilot\FPilot-Session.json"))
        .and_then(|p| fs::read_to_string(p).ok())
    {
        for p in session_panel_paths(&text) {
            push(p, false, false, &mut out);
        }
    }
    if let Some(text) = roaming
        .map(|d| d.join(r"Voidstar\FilePilot\FPilot-UserData.json"))
        .and_then(|p| fs::read_to_string(p).ok())
    {
        for p in recent_paths(&text, MAX_RECENTS) {
            push(p, false, true, &mut out);
        }
    }
    plog!("file_pilot: {} windows, {} paths", windows.len(), out.len());
    out
}

/// `D:` → `D:\`, `C:/Tools/x` → `C:\Tools\x`, trailing separators removed.
pub fn normalize_fp_path(raw: &str) -> Option<String> {
    let p = raw.trim().replace('/', "\\");
    let t = p.trim_end_matches('\\');
    if t.is_empty() {
        return None;
    }
    if t.len() == 2 && t.ends_with(':') {
        return Some(format!("{t}\\"));
    }
    Some(t.to_string())
}

fn looks_like_path_start(s: &str) -> bool {
    let b = s.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/'))
        || s.starts_with(r"\\")
}

/// Parses `"<name> (<path>) - File Pilot v0.7.0"`. Handles parentheses inside the path.
pub fn path_from_title(title: &str) -> Option<String> {
    let end = title.rfind(") - File Pilot")?;
    let head = &title[..end];
    let (start, _) = head
        .match_indices('(')
        .find(|(i, _)| looks_like_path_start(&head[i + 1..]))?;
    normalize_fp_path(&head[start + 1..])
}

/// Session panels, the selected one first, hidden panels last.
pub fn session_panel_paths(json: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<Value>(json) else { return Vec::new() };
    let layout = &v["Layout"];
    let selected = layout["SelectedPanel"].as_i64();
    let Some(panels) = layout["Panels"].as_array() else { return Vec::new() };
    let mut ranked: Vec<(u8, String)> = panels
        .iter()
        .filter_map(|p| {
            let path = normalize_fp_path(p["Path"].as_str()?)?;
            let rank = if p["ID"].as_i64() == selected && selected.is_some() {
                0
            } else if p["Hidden"].as_bool() == Some(true) {
                2
            } else {
                1
            };
            Some((rank, path))
        })
        .collect();
    ranked.sort_by_key(|(r, _)| *r);
    ranked.into_iter().map(|(_, p)| p).collect()
}

/// Newest `limit` entries of `Recents` (by `Ordinal`, descending).
pub fn recent_paths(json: &str, limit: usize) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<Value>(json) else { return Vec::new() };
    let Some(recents) = v["Recents"].as_array() else { return Vec::new() };
    let mut items: Vec<(i64, String)> = recents
        .iter()
        .filter_map(|r| Some((r["Ordinal"].as_i64().unwrap_or(0), normalize_fp_path(r["Path"].as_str()?)?)))
        .collect();
    items.sort_by(|a, b| b.0.cmp(&a.0));
    items.into_iter().take(limit).map(|(_, p)| p).collect()
}

fn collect_fpilot_windows() -> Vec<HWND> {
    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if IsWindowVisible(hwnd).as_bool()
            && crate::win32::get_window_class(hwnd) == "File Pilot"
            && get_process_name_for_hwnd(hwnd).is_some_and(|n| n.eq_ignore_ascii_case("FPilot.exe"))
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
    fn parses_live_file_pilot_titles() {
        assert_eq!(
            path_from_title(r"PathSnap (C:\Tools\PathSnap) - File Pilot v0.7.0").as_deref(),
            Some(r"C:\Tools\PathSnap")
        );
        assert_eq!(
            path_from_title(r"Bar (C:\Foo (1)\Bar) - File Pilot v0.7.0").as_deref(),
            Some(r"C:\Foo (1)\Bar")
        );
        assert_eq!(path_from_title(r"C: (C:\) - File Pilot v0.7.0").as_deref(), Some(r"C:\"));
        assert_eq!(
            path_from_title(r"share (\\srv\share) - File Pilot v0.7.0").as_deref(),
            Some(r"\\srv\share")
        );
        assert_eq!(path_from_title("File Pilot"), None);
    }

    #[test]
    fn reads_session_and_recents_json() {
        let session = r#"{"Version":1,"Layout":{"Panels":[
            {"ID":1,"Path":"C:/Tools/PathSnap","Hidden":false},
            {"ID":2,"Path":"D:/VSCode/PathSnap/target","Hidden":true},
            {"ID":3,"Path":"D:","Hidden":false}],"SelectedPanel":3}}"#;
        assert_eq!(
            session_panel_paths(session),
            vec![r"D:\".to_string(), r"C:\Tools\PathSnap".into(), r"D:\VSCode\PathSnap\target".into()]
        );
        let user = r#"{"Recents":[{"Path":"D:/a","Ordinal":5},{"Path":"G:/My Drive","Ordinal":9},{"Path":"C:","Ordinal":1}]}"#;
        assert_eq!(recent_paths(user, 2), vec![r"G:\My Drive".to_string(), r"D:\a".into()]);
        assert!(session_panel_paths("not json").is_empty());
    }
}
