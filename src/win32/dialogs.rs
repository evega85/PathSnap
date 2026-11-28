//! `#32770` file-dialog detection and folder navigation.
//!
//! Control layout measured live on Windows 11 (see docs/worklog/2026-11-27-live-fixes.md):
//! - IFileDialog **Open**: `ComboBoxEx32 > ComboBox > Edit`, all id 0x47C.
//! - IFileDialog **Save**: `FloatNotifySink > ComboBox > Edit` with Edit id 0x3E9 (no 0x47C).
//! - Both also hold a hidden address-bar Edit (id 0xA205) under `Address Band Root`.
//! - Legacy **Browse For Folder** (`SHBrowseForFolder`): SysTreeView32 plus an Edit
//!   (id 0x3744) that is hidden unless BIF_EDITBOX; its OK button *accepts* the dialog.
//!
//! Navigation: put `X:\folder\` in the filename Edit and send a synchronous
//! `WM_COMMAND(IDOK)`. Both Open and Save dialogs treat a folder path as "go there"
//! and stay open. Synchronous matters: the old posted-Enter + 50 ms sleep could restore
//! the filename before the dialog handled Enter, which then *submitted* the dialog.
//! The folder browser is navigated with `BFFM_SETSELECTIONW` and is never submitted.

use crate::plog;
use crate::win32::{get_process_name_for_hwnd, get_window_class, get_window_title};
use std::thread;
use std::time::{Duration, Instant};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM, WPARAM};
use windows::Win32::System::Diagnostics::Debug::WriteProcessMemory;
use windows::Win32::System::Memory::{
    VirtualAllocEx, VirtualFreeEx, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE,
};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_VM_OPERATION, PROCESS_VM_WRITE};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, GetDlgCtrlID, GetDlgItem, GetParent,
    GetWindowThreadProcessId, IsWindow, IsWindowVisible, SendMessageTimeoutW, SMTO_ABORTIFHUNG,
    WM_COMMAND, WM_GETTEXT, WM_GETTEXTLENGTH, WM_SETTEXT, WM_USER,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogKind {
    /// Vista+ IFileDialog (ToolbarWindow32 + DirectUIHWND).
    Modern,
    /// Pre-Vista GetOpenFileName (SysListView32 + SysHeader32 + ToolbarWindow32).
    Legacy,
    /// SHBrowseForFolder (SysTreeView32 only).
    FolderBrowser,
}

#[derive(Debug, Clone)]
pub struct DetectedDialog {
    pub hwnd: isize,
    /// Filename Edit (0 when the dialog has no usable one, e.g. a folder browser).
    pub edit_hwnd: isize,
    pub kind: DialogKind,
    pub process_name: String,
    pub title: String,
    pub fingerprint: String,
}

#[derive(Default)]
struct ChildScan {
    filename_edit: Option<HWND>,
    first_visible_edit: Option<HWND>,
    mask: u32,
}

const MASK_SYS_LIST_VIEW: u32 = 1;
const MASK_SYS_TREE_VIEW: u32 = 2;
const MASK_SYS_HEADER: u32 = 4;
const MASK_TOOLBAR: u32 = 8;
const MASK_DIRECT_UI: u32 = 16;

const IDOK: i32 = 1;
const BN_CLICKED: usize = 0;
/// Filename-box control ids: cmb13 (Open), Save-dialog Edit, legacy edt1, folder-browser edit.
const FILENAME_EDIT_IDS: [i32; 4] = [0x47C, 0x3E9, 0x480, 0x3744];
const BFFM_SETSELECTIONW: u32 = WM_USER + 103;
const SEND_TIMEOUT_MS: u32 = 3000;

/// Classifies a `#32770` control bitmask, matching QuickSwitch's `IsFileDialog`
/// rules (`Lib/FileDialogs.ahk:48-65`).
pub fn classify_dialog_mask(mask: u32) -> Option<DialogKind> {
    if (mask & MASK_TOOLBAR != 0) && (mask & MASK_DIRECT_UI != 0) {
        Some(DialogKind::Modern)
    } else if (mask & MASK_SYS_LIST_VIEW != 0)
        && (mask & MASK_SYS_HEADER != 0)
        && (mask & MASK_TOOLBAR != 0)
    {
        Some(DialogKind::Legacy)
    } else if mask == MASK_SYS_TREE_VIEW {
        Some(DialogKind::FolderBrowser)
    } else {
        None
    }
}

/// Normalises a folder for the filename box: trailing backslash so a Save dialog can
/// never read it as a file name (`D:\Docs` → `D:\Docs\`, `D:` → `D:\`).
pub fn folder_for_filename_box(path: &str) -> String {
    let p = path.trim().trim_matches('"').replace('/', "\\");
    if p.ends_with('\\') {
        p
    } else {
        format!("{p}\\")
    }
}

/// Folder form for `BFFM_SETSELECTIONW`: no trailing backslash except on drive roots.
pub fn folder_for_browse_dialog(path: &str) -> String {
    let p = path.trim().trim_matches('"').replace('/', "\\");
    let t = p.trim_end_matches('\\');
    if t.len() == 2 && t.ends_with(':') {
        format!("{t}\\")
    } else {
        t.to_string()
    }
}

fn is_inside_address_band(mut hwnd: HWND, dialog: HWND) -> bool {
    unsafe {
        for _ in 0..8 {
            let Ok(parent) = GetParent(hwnd) else { return false };
            if parent.0.is_null() || parent == dialog {
                return false;
            }
            if get_window_class(parent) == "Address Band Root" {
                return true;
            }
            hwnd = parent;
        }
    }
    false
}

/// Checks whether `hwnd` is a `#32770` / `IFileDialog` file dialog.
pub fn detect_file_dialog(hwnd: HWND) -> Option<DetectedDialog> {
    if hwnd.0.is_null() || get_window_class(hwnd) != "#32770" {
        return None;
    }

    struct Ctx {
        scan: ChildScan,
        dialog: HWND,
    }

    unsafe extern "system" fn enum_child(child: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut Ctx);
        match get_window_class(child).as_str() {
            "Edit" => {
                if !is_inside_address_band(child, ctx.dialog) {
                    let id = GetDlgCtrlID(child);
                    if ctx.scan.filename_edit.is_none() && FILENAME_EDIT_IDS.contains(&id) {
                        ctx.scan.filename_edit = Some(child);
                    }
                    if ctx.scan.first_visible_edit.is_none() && IsWindowVisible(child).as_bool() {
                        ctx.scan.first_visible_edit = Some(child);
                    }
                }
            }
            "SysListView32" => ctx.scan.mask |= MASK_SYS_LIST_VIEW,
            "SysTreeView32" => ctx.scan.mask |= MASK_SYS_TREE_VIEW,
            "SysHeader32" => ctx.scan.mask |= MASK_SYS_HEADER,
            "ToolbarWindow32" => ctx.scan.mask |= MASK_TOOLBAR,
            "DirectUIHWND" => ctx.scan.mask |= MASK_DIRECT_UI,
            _ => {}
        }
        BOOL(1)
    }

    let mut ctx = Ctx { scan: ChildScan::default(), dialog: hwnd };
    unsafe {
        let _ = EnumChildWindows(hwnd, Some(enum_child), LPARAM(&mut ctx as *mut _ as isize));
        // Every file dialog has an OK/Open/Save button with id IDOK.
        if GetDlgItem(hwnd, IDOK).map_or(true, |b| b.0.is_null()) {
            return None;
        }
    }
    let kind = classify_dialog_mask(ctx.scan.mask)?;
    let edit = ctx.scan.filename_edit.or(ctx.scan.first_visible_edit);
    if kind != DialogKind::FolderBrowser && edit.is_none() {
        return None;
    }

    let process_name = get_process_name_for_hwnd(hwnd).unwrap_or_else(|| "unknown.exe".to_string());
    let title = get_window_title(hwnd);
    let fingerprint = format!("{process_name}___{title}");

    Some(DetectedDialog {
        hwnd: hwnd.0 as isize,
        edit_hwnd: edit.map_or(0, |e| e.0 as isize),
        kind,
        process_name,
        title,
        fingerprint,
    })
}

/// Navigates `dialog` to `target_path` without submitting it.
///
/// `submit_legacy` mirrors the `send_enter` setting for pre-Vista dialogs (IFileDialog
/// is always navigated; QuickSwitch does the same). `is_first_open` waits for a freshly
/// opened dialog's shell view to exist first (QuickSwitch issue #77).
pub fn inject_path_into_dialog(
    dialog: &DetectedDialog,
    target_path: &str,
    submit_legacy: bool,
    is_first_open: bool,
    attempts: u32,
) -> Result<(), String> {
    let dlg = HWND(dialog.hwnd as *mut _);
    if !unsafe { IsWindow(dlg).as_bool() } {
        return Err("Target dialog is gone".into());
    }
    plog!(
        "inject: kind={:?} proc={} title='{}' path='{}' first_open={is_first_open}",
        dialog.kind,
        dialog.process_name,
        dialog.title,
        target_path
    );
    // A missing folder would make the dialog pop its own modal error box (and block
    // the IDOK send for the full timeout), so refuse it up front.
    if !std::path::Path::new(target_path.trim().trim_matches('"')).is_dir() {
        return Err(format!("Folder not found: {target_path}"));
    }
    if is_first_open {
        wait_until_ready(dlg, dialog.kind);
    }

    if dialog.kind == DialogKind::FolderBrowser {
        return browse_for_folder_select(dlg, &folder_for_browse_dialog(target_path));
    }

    let edit = HWND(dialog.edit_hwnd as *mut _);
    let folder = folder_for_filename_box(target_path);
    let saved = get_control_text(edit).unwrap_or_default();

    let mut set_ok = false;
    for attempt in 0..attempts.max(1) {
        set_control_text(edit, &folder);
        if get_control_text(edit).as_deref() == Some(folder.as_str()) {
            set_ok = true;
            break;
        }
        plog!("inject: WM_SETTEXT not applied (attempt {})", attempt + 1);
        thread::sleep(Duration::from_millis(30));
    }
    if !set_ok {
        return Err("Could not write to the dialog's filename box (is the app elevated?)".into());
    }

    let submit = dialog.kind == DialogKind::Modern || submit_legacy;
    if !submit {
        plog!("inject: path placed in filename box, not submitted (send_enter=false)");
        return Ok(());
    }

    if !click_ok(dlg) {
        // Most likely an error box ("path not found") is up. Leave the text alone.
        plog!("inject: IDOK timed out / dialog busy");
        return Err("Dialog did not respond (an error message may be open)".into());
    }

    // The dialog restores / clears the filename box itself shortly after navigating
    // (measured: Save puts the old name back, Open clears it). Only step in if it didn't.
    let deadline = Instant::now() + Duration::from_millis(600);
    let mut now_text = get_control_text(edit).unwrap_or_default();
    while now_text == folder && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(25));
        now_text = get_control_text(edit).unwrap_or_default();
    }
    if now_text == folder || (now_text.is_empty() && !saved.is_empty()) {
        set_control_text(edit, &saved);
    }
    plog!(
        "inject: done; filename box='{}' (was '{}'), address='{}'",
        get_control_text(edit).unwrap_or_default(),
        saved,
        read_address_bar(dlg).unwrap_or_default()
    );
    Ok(())
}

/// Clicks the dialog's OK/Open/Save button synchronously. False if it did not answer.
fn click_ok(dlg: HWND) -> bool {
    let ok_btn = unsafe { GetDlgItem(dlg, IDOK).unwrap_or_default() };
    let mut result = 0usize;
    let sent = unsafe {
        SendMessageTimeoutW(
            dlg,
            WM_COMMAND,
            WPARAM((BN_CLICKED << 16) | IDOK as usize),
            LPARAM(ok_btn.0 as isize),
            SMTO_ABORTIFHUNG,
            SEND_TIMEOUT_MS,
            Some(&mut result),
        )
    };
    sent.0 != 0
}

/// Picks a file found by search. `open = false`: go to its folder and put its name in
/// File name (the user confirms). `open = true`: put the full path in File name and
/// press OK, which opens it (a Save dialog asks before replacing, as usual).
pub fn pick_file_in_dialog(
    dialog: &DetectedDialog,
    file_path: &str,
    open: bool,
    submit_legacy: bool,
    is_first_open: bool,
    attempts: u32,
) -> Result<(), String> {
    let path = std::path::Path::new(file_path);
    let folder = path.parent().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    if dialog.kind == DialogKind::FolderBrowser {
        return inject_path_into_dialog(dialog, &folder, submit_legacy, is_first_open, attempts);
    }
    if !path.is_file() {
        return Err(format!("File not found: {file_path}"));
    }
    let dlg = HWND(dialog.hwnd as *mut _);
    let edit = HWND(dialog.edit_hwnd as *mut _);
    plog!("pick: '{file_path}' open={open}");
    if open {
        set_control_text(edit, file_path);
        if get_control_text(edit).as_deref() != Some(file_path) {
            return Err("Could not write to the dialog's filename box".into());
        }
        if !click_ok(dlg) {
            return Err("Dialog did not respond (an error message may be open)".into());
        }
        return Ok(());
    }
    inject_path_into_dialog(dialog, &folder, submit_legacy, is_first_open, attempts)?;
    set_control_text(edit, &name);
    Ok(())
}

/// Waits (≤1.5 s) until a freshly opened dialog has built its shell view.
fn wait_until_ready(dlg: HWND, kind: DialogKind) {
    let wanted = match kind {
        DialogKind::Modern => "SHELLDLL_DefView",
        DialogKind::Legacy => "SysListView32",
        DialogKind::FolderBrowser => "SysTreeView32",
    };
    let start = Instant::now();
    thread::sleep(Duration::from_millis(120));
    while start.elapsed() < Duration::from_millis(1500) && !has_descendant_class(dlg, wanted) {
        thread::sleep(Duration::from_millis(40));
    }
    plog!("inject: dialog ready after {} ms", start.elapsed().as_millis());
}

fn has_descendant_class(parent: HWND, class: &str) -> bool {
    struct Find<'a> {
        class: &'a str,
        found: bool,
    }
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let f = &mut *(l.0 as *mut Find);
        if get_window_class(h) == f.class {
            f.found = true;
            return BOOL(0);
        }
        BOOL(1)
    }
    let mut f = Find { class, found: false };
    unsafe {
        let _ = EnumChildWindows(parent, Some(cb), LPARAM(&mut f as *mut _ as isize));
    }
    f.found
}

/// Reads the breadcrumb toolbar text ("Address: C:\Foo") for diagnostics.
pub fn read_address_bar(dlg: HWND) -> Option<String> {
    struct Find(Option<String>);
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let f = &mut *(l.0 as *mut Find);
        if get_window_class(h) == "ToolbarWindow32" {
            if let Ok(p) = GetParent(h) {
                if get_window_class(p) == "Breadcrumb Parent" {
                    f.0 = Some(get_window_title(h));
                    return BOOL(0);
                }
            }
        }
        BOOL(1)
    }
    let mut f = Find(None);
    unsafe {
        let _ = EnumChildWindows(dlg, Some(cb), LPARAM(&mut f as *mut _ as isize));
    }
    f.0
}

/// SHBrowseForFolder: select `folder` via `BFFM_SETSELECTIONW`. lParam must point into
/// the dialog's own process, so the string is copied there with WriteProcessMemory.
fn browse_for_folder_select(dlg: HWND, folder: &str) -> Result<(), String> {
    let wide: Vec<u16> = folder.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = wide.len() * 2;
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(dlg, Some(&mut pid));
        let process = OpenProcess(PROCESS_VM_OPERATION | PROCESS_VM_WRITE, false, pid)
            .map_err(|e| format!("Cannot open dialog process (elevated?): {e}"))?;
        let remote = VirtualAllocEx(process, None, bytes, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
        if remote.is_null() {
            let _ = CloseHandle(process);
            return Err("VirtualAllocEx failed".into());
        }
        let wrote = WriteProcessMemory(process, remote, wide.as_ptr() as *const _, bytes, None);
        let mut res = 0usize;
        let sent = if wrote.is_ok() {
            SendMessageTimeoutW(
                dlg,
                BFFM_SETSELECTIONW,
                WPARAM(1),
                LPARAM(remote as isize),
                SMTO_ABORTIFHUNG,
                SEND_TIMEOUT_MS,
                Some(&mut res),
            )
            .0
        } else {
            0
        };
        let _ = VirtualFreeEx(process, remote, 0, MEM_RELEASE);
        let _ = CloseHandle(process);
        plog!("inject: BFFM_SETSELECTIONW '{folder}' sent={}", sent != 0);
        if sent == 0 {
            return Err("Folder browser did not accept the selection".into());
        }
    }
    Ok(())
}

pub fn get_control_text(hwnd: HWND) -> Option<String> {
    unsafe {
        let mut len = 0usize;
        if SendMessageTimeoutW(hwnd, WM_GETTEXTLENGTH, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, SEND_TIMEOUT_MS, Some(&mut len)).0 == 0 {
            return None;
        }
        if len == 0 {
            return Some(String::new());
        }
        let mut buf = vec![0u16; len + 2];
        let mut copied = 0usize;
        if SendMessageTimeoutW(
            hwnd,
            WM_GETTEXT,
            WPARAM(buf.len()),
            LPARAM(buf.as_mut_ptr() as isize),
            SMTO_ABORTIFHUNG,
            SEND_TIMEOUT_MS,
            Some(&mut copied),
        )
        .0 == 0
        {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..copied.min(buf.len())]))
    }
}

fn set_control_text(hwnd: HWND, text: &str) {
    let h = HSTRING::from(text);
    unsafe {
        let mut r = 0usize;
        let _ = SendMessageTimeoutW(
            hwnd,
            WM_SETTEXT,
            WPARAM(0),
            LPARAM(PCWSTR(h.as_ptr()).0 as isize),
            SMTO_ABORTIFHUNG,
            SEND_TIMEOUT_MS,
            Some(&mut r),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_modern_xp_and_folder_dialogs_accurately() {
        assert_eq!(classify_dialog_mask(MASK_TOOLBAR | MASK_DIRECT_UI), Some(DialogKind::Modern));
        // Modern dialogs also contain a SysTreeView32 (navigation pane).
        assert_eq!(
            classify_dialog_mask(MASK_TOOLBAR | MASK_DIRECT_UI | MASK_SYS_TREE_VIEW),
            Some(DialogKind::Modern)
        );
        assert_eq!(
            classify_dialog_mask(MASK_SYS_LIST_VIEW | MASK_SYS_HEADER | MASK_TOOLBAR),
            Some(DialogKind::Legacy)
        );
        assert_eq!(classify_dialog_mask(MASK_SYS_TREE_VIEW), Some(DialogKind::FolderBrowser));
        assert_eq!(classify_dialog_mask(0), None);
        assert_eq!(classify_dialog_mask(MASK_TOOLBAR), None);
    }

    #[test]
    fn normalises_folder_paths_for_each_dialog_kind() {
        assert_eq!(folder_for_filename_box(r"D:\Docs"), r"D:\Docs\");
        assert_eq!(folder_for_filename_box(r"D:\Docs\"), r"D:\Docs\");
        assert_eq!(folder_for_filename_box("D:/a/b"), r"D:\a\b\");
        assert_eq!(folder_for_filename_box("\"C:\\x\""), r"C:\x\");
        assert_eq!(folder_for_browse_dialog(r"D:\Docs\"), r"D:\Docs");
        assert_eq!(folder_for_browse_dialog("D:"), r"D:\");
        assert_eq!(folder_for_browse_dialog(r"\\srv\share\"), r"\\srv\share");
    }
}
