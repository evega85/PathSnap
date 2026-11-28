//! Command-line diagnostics for live testing without the UI:
//!
//! ```text
//! pathsnap --diag                      list Explorer tabs, File Pilot paths, open file dialogs
//! pathsnap --everything <query>        run one Everything IPC folder query
//! pathsnap --inject <title> <folder>   navigate the open file dialog whose title contains <title>
//! ```
//! Output goes to the console (and pathsnap.log).

use crate::win32::dialogs::{detect_file_dialog, inject_path_into_dialog, read_address_bar};
use crate::win32::everything::query_everything_folders;
use crate::win32::explorer::enumerate_explorer_tabs;
use crate::win32::file_pilot::enumerate_file_pilot_paths;
use crate::win32::get_window_class;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, IsWindowVisible};

pub fn run(args: &[String]) -> i32 {
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
    match args[0].as_str() {
        "--diag" => {
            println!("== Explorer tabs (front window first, active tab first)");
            for t in enumerate_explorer_tabs() {
                println!("  active={:<5} win={:<10} {}", t.is_active, t.window_hwnd, t.path);
            }
            println!("== File Pilot");
            for p in enumerate_file_pilot_paths() {
                println!("  active={:<5} {}", p.is_active, p.path);
            }
            println!("== Open file dialogs");
            for h in file_dialog_windows() {
                if let Some(d) = detect_file_dialog(h) {
                    println!(
                        "  hwnd={} kind={:?} edit={} proc={} title='{}' address='{}'",
                        d.hwnd,
                        d.kind,
                        d.edit_hwnd,
                        d.process_name,
                        d.title,
                        read_address_bar(h).unwrap_or_default()
                    );
                }
            }
            0
        }
        "--everything" => {
            let q = args.get(1).map(String::as_str).unwrap_or("Windows");
            let res = query_everything_folders(q, 25);
            println!("== Everything 'folder: {q}' -> {} results", res.len());
            for r in res {
                println!("  {r}");
            }
            0
        }
        "--files" => {
            use crate::win32::everything::{query_everything_files_detailed, FileCategory};
            let q = args.get(1).map(String::as_str).unwrap_or("report");
            let cat = args
                .get(2)
                .and_then(|c| FileCategory::ALL.into_iter().find(|k| k.label().eq_ignore_ascii_case(c)))
                .unwrap_or_default();
            let res = query_everything_files_detailed(q, cat, 300);
            println!("== Everything files '{q}' [{}] -> {} results", cat.label(), res.len());
            for r in res.iter().take(8) {
                println!("  {:?} {:?} {}", r.modified, r.size, r.path);
            }
            0
        }
        "--inject" => {
            let (Some(title), Some(path)) = (args.get(1), args.get(2)) else {
                eprintln!("usage: pathsnap --inject <dialog title substring> <folder>");
                return 2;
            };
            let Some(d) = file_dialog_windows()
                .into_iter()
                .filter_map(detect_file_dialog)
                .find(|d| d.title.contains(title.as_str()))
            else {
                eprintln!("no open file dialog with '{title}' in its title");
                return 1;
            };
            match inject_path_into_dialog(&d, path, true, false, 3) {
                Ok(()) => {
                    println!(
                        "ok: address now '{}'",
                        read_address_bar(HWND(d.hwnd as *mut _)).unwrap_or_default()
                    );
                    0
                }
                Err(e) => {
                    eprintln!("failed: {e}");
                    1
                }
            }
        }
        other => {
            eprintln!("unknown option {other}; try --diag, --everything <q>, --inject <title> <folder>");
            2
        }
    }
}

fn file_dialog_windows() -> Vec<HWND> {
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        if IsWindowVisible(h).as_bool() && get_window_class(h) == "#32770" {
            (*(l.0 as *mut Vec<HWND>)).push(h);
        }
        BOOL(1)
    }
    let mut v = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut v as *mut _ as isize));
    }
    v
}
