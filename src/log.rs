//! Tiny diagnostic logger: appends to `pathsnap.log` next to the exe (portable)
//! and mirrors every line to `OutputDebugStringW` (visible in DebugView) and stderr.
//! The file is rotated to `pathsnap.log.old` once it passes 512 KB.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

static LOG_PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
static LOCK: Mutex<()> = Mutex::new(());
const MAX_BYTES: u64 = 512 * 1024;

fn log_path() -> Option<&'static PathBuf> {
    LOG_PATH
        .get_or_init(|| {
            std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.join("pathsnap.log")))
        })
        .as_ref()
}

pub fn write_line(msg: &str) {
    let ts = timestamp();
    let line = format!("{ts} [{:?}] {msg}", std::thread::current().id());
    eprintln!("{line}");

    let wide: Vec<u16> = format!("PathSnap: {line}\n")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        windows::Win32::System::Diagnostics::Debug::OutputDebugStringW(windows::core::PCWSTR(
            wide.as_ptr(),
        ));
    }

    let Some(path) = log_path() else { return };
    let _guard = LOCK.lock();
    if fs::metadata(path).map(|m| m.len() > MAX_BYTES).unwrap_or(false) {
        let _ = fs::rename(path, path.with_extension("log.old"));
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{line}");
    }
}

fn timestamp() -> String {
    let st = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond, st.wMilliseconds
    )
}

#[macro_export]
macro_rules! plog {
    ($($arg:tt)*) => { $crate::log::write_line(&format!($($arg)*)) };
}
