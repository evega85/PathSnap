use crate::plog;
use std::mem::size_of;
use std::time::{Duration, Instant};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW,
    GetWindowLongPtrW, PeekMessageW, RegisterClassW, SendMessageTimeoutW, SetWindowLongPtrW,
    TranslateMessage, GWLP_USERDATA, HWND_MESSAGE, MSG, PM_REMOVE, SMTO_ABORTIFHUNG, WM_COPYDATA,
    WM_USER, WNDCLASSW,
};

const EVERYTHING_IPC_COPYDATA_QUERYW: usize = 2;
const REPLY_MSG_ID: u32 = WM_USER + 101;
const SEND_TIMEOUT_MS: u32 = 1000;
const REPLY_TIMEOUT_MS: u64 = 1500;

#[repr(C)]
struct EverythingIpcQueryHeader {
    reply_hwnd: u32,
    reply_copydata_message: u32,
    search_flags: u32,
    offset: u32,
    max_results: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct EverythingIpcListHeader {
    totfolders: u32,
    totfiles: u32,
    totitems: u32,
    numfolders: u32,
    numfiles: u32,
    numitems: u32,
    offset: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct EverythingIpcItem {
    flags: u32,
    name_offset: u32,
    path_offset: u32,
}

pub fn build_folder_query(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.chars().count() < 2 {
        return None;
    }
    Some(format!("folder: {trimmed}"))
}

/// Everything 1.4 uses `EVERYTHING_TASKBAR_NOTIFICATION`; 1.5 alpha runs as the
/// `1.5a` instance, whose IPC window class carries the instance-name suffix.
const IPC_CLASSES: [PCWSTR; 2] = [
    w!("EVERYTHING_TASKBAR_NOTIFICATION"),
    w!("EVERYTHING_TASKBAR_NOTIFICATION_(1.5a)"),
];

fn find_everything_window() -> Option<HWND> {
    IPC_CLASSES.iter().find_map(|cls| {
        unsafe { FindWindowW(*cls, PCWSTR::null()) }
            .ok()
            .filter(|h| !h.0.is_null())
    })
}

pub fn is_everything_running() -> bool {
    find_everything_window().is_some()
}

/// Queries the running Everything instance live via `WM_COPYDATA` IPC (`folder: <query>`).
/// Returns an empty vector silently if Everything is not running or query < 2 chars.
pub fn query_everything_folders(raw_query: &str, max_results: u32) -> Vec<String> {
    match build_folder_query(raw_query) {
        Some(q) => query_everything(&q, max_results),
        None => Vec::new(),
    }
}

/// File categories for the detailed file search, as Everything search filters.
/// `doc:`, `pic:`, `audio:`, `video:`, `zip:` and `exe:` are Everything 1.4 built-ins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FileCategory {
    #[default]
    All,
    Documents,
    Pdf,
    Cad,
    Pictures,
    Audio,
    Video,
    Archives,
    Programs,
}

impl FileCategory {
    pub const ALL: [FileCategory; 9] = [
        FileCategory::All,
        FileCategory::Documents,
        FileCategory::Pdf,
        FileCategory::Cad,
        FileCategory::Pictures,
        FileCategory::Audio,
        FileCategory::Video,
        FileCategory::Archives,
        FileCategory::Programs,
    ];

    pub fn label(self) -> &'static str {
        match self {
            FileCategory::All => "All",
            FileCategory::Documents => "Documents",
            FileCategory::Pdf => "PDF",
            FileCategory::Cad => "CAD",
            FileCategory::Pictures => "Pictures",
            FileCategory::Audio => "Audio",
            FileCategory::Video => "Video",
            FileCategory::Archives => "Archives",
            FileCategory::Programs => "Programs",
        }
    }

    fn filter(self) -> &'static str {
        match self {
            FileCategory::All => "",
            FileCategory::Documents => " doc:",
            FileCategory::Pdf => " ext:pdf",
            FileCategory::Cad => " ext:dwg;dxf;dwf;rvt;rfa;rte;ifc;nwd;nwc;skp;3dm;step;stp",
            FileCategory::Pictures => " pic:",
            FileCategory::Audio => " audio:",
            FileCategory::Video => " ext:mp4;mkv;mov;avi;wmv;webm;m4v;mpg;mpeg;flv",
            FileCategory::Archives => " zip:",
            FileCategory::Programs => " exe:",
        }
    }
}

/// `file: <query> <category filter>`; None under 2 characters.
pub fn build_file_query(raw: &str, category: FileCategory) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.chars().count() < 2 {
        return None;
    }
    Some(format!("file: {trimmed}{}", category.filter()))
}

/// Runs one raw Everything search (full search syntax) over WM_COPYDATA IPC.
/// Returns an empty vector silently if Everything is not running.
pub fn query_everything(query_str: &str, max_results: u32) -> Vec<String> {
    let header = EverythingIpcQueryHeader {
        reply_hwnd: 0,
        reply_copydata_message: REPLY_MSG_ID,
        search_flags: 0,
        offset: 0,
        max_results,
    };
    let started = Instant::now();
    let bytes = ipc_roundtrip(EVERYTHING_IPC_COPYDATA_QUERYW, as_bytes(&header), query_str);
    let results = bytes.as_deref().map(parse_everything_list_bytes).unwrap_or_default();
    plog!(
        "everything: '{query_str}' -> {} results in {} ms (replied={})",
        results.len(),
        started.elapsed().as_millis(),
        bytes.is_some()
    );
    results
}

/// One file from the detailed search.
#[derive(Debug, Clone, PartialEq)]
pub struct FileHit {
    pub path: String,
    pub size: Option<u64>,
    /// Last modified, as seconds since the Unix epoch.
    pub modified: Option<i64>,
}

const EVERYTHING_IPC_COPYDATA_QUERY2W: usize = 18;
const REQUEST_FULL_PATH: u32 = 0x4;
const REQUEST_SIZE: u32 = 0x10;
const REQUEST_DATE_MODIFIED: u32 = 0x40;
const SORT_DATE_MODIFIED_DESCENDING: u32 = 14;

#[repr(C)]
struct EverythingIpcQuery2Header {
    reply_hwnd: u32,
    reply_copydata_message: u32,
    search_flags: u32,
    offset: u32,
    max_results: u32,
    request_flags: u32,
    sort_type: u32,
}

/// Files matching `raw_query` in `category`, newest first, with size and modified date,
/// via Everything QUERY2 (1.4.1+). Falls back to the plain query (paths only) if needed.
pub fn query_everything_files_detailed(raw_query: &str, category: FileCategory, max_results: u32) -> Vec<FileHit> {
    let Some(q) = build_file_query(raw_query, category) else { return Vec::new() };
    let header = EverythingIpcQuery2Header {
        reply_hwnd: 0,
        reply_copydata_message: REPLY_MSG_ID,
        search_flags: 0,
        offset: 0,
        max_results,
        request_flags: REQUEST_FULL_PATH | REQUEST_SIZE | REQUEST_DATE_MODIFIED,
        sort_type: SORT_DATE_MODIFIED_DESCENDING,
    };
    let started = Instant::now();
    match ipc_roundtrip(EVERYTHING_IPC_COPYDATA_QUERY2W, as_bytes(&header), &q).and_then(|b| parse_list2_bytes(&b)) {
        Some(hits) => {
            plog!("everything: QUERY2 '{q}' -> {} files in {} ms", hits.len(), started.elapsed().as_millis());
            hits
        }
        None => {
            plog!("everything: QUERY2 unavailable, falling back to plain query for '{q}'");
            query_everything(&q, max_results)
                .into_iter()
                .map(|path| FileHit { path, size: None, modified: None })
                .collect()
        }
    }
}

fn as_bytes<T>(v: &T) -> &[u8] {
    unsafe { std::slice::from_raw_parts(v as *const T as *const u8, size_of::<T>()) }
}

/// Sends one query (`header` with its reply_hwnd filled in, then the UTF-16 search) and
/// waits for Everything's WM_COPYDATA reply. Returns the raw reply bytes.
fn ipc_roundtrip(dw_data: usize, header: &[u8], query_str: &str) -> Option<Vec<u8>> {
    let Some(everything_hwnd) = find_everything_window() else {
        plog!("everything: IPC window not found (Everything not running?)");
        return None;
    };
    let mut reply_state = Box::new(ReplyState { done: false, bytes: Vec::new() });
    let reply_hwnd = create_reply_window(&mut *reply_state)?;

    let wide_query: Vec<u16> = query_str.encode_utf16().chain(std::iter::once(0)).collect();
    let mut payload = header.to_vec();
    // Every header starts with the reply window handle as a DWORD.
    payload[..4].copy_from_slice(&(reply_hwnd.0 as usize as u32).to_le_bytes());
    for u in &wide_query {
        payload.extend_from_slice(&u.to_le_bytes());
    }

    let cds = COPYDATASTRUCT {
        dwData: dw_data,
        cbData: payload.len() as u32,
        lpData: payload.as_mut_ptr() as *mut _,
    };
    let mut _res = 0usize;
    let sent = unsafe {
        SendMessageTimeoutW(
            everything_hwnd,
            WM_COPYDATA,
            WPARAM(reply_hwnd.0 as usize),
            LPARAM(&cds as *const _ as isize),
            SMTO_ABORTIFHUNG,
            SEND_TIMEOUT_MS,
            Some(&mut _res),
        )
    };

    if sent.0 == 0 || _res == 0 {
        plog!("everything: WM_COPYDATA send failed/refused for '{query_str}' (type {dw_data})");
    } else {
        // Everything answers with its own WM_COPYDATA, sometimes during the send above,
        // sometimes later once the search finishes (cold index, big result sets).
        let deadline = Instant::now() + Duration::from_millis(REPLY_TIMEOUT_MS);
        let mut msg = MSG::default();
        while !reply_state.done && Instant::now() < deadline {
            unsafe {
                while PeekMessageW(&mut msg, reply_hwnd, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            if !reply_state.done {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
    unsafe {
        let _ = DestroyWindow(reply_hwnd);
    }
    reply_state.done.then(|| std::mem::take(&mut reply_state.bytes))
}

struct ReplyState {
    done: bool,
    bytes: Vec<u8>,
}

fn create_reply_window(state: *mut ReplyState) -> Option<HWND> {
    unsafe {
        let hinstance = GetModuleHandleW(PCWSTR::null()).ok()?;
        let class_name = w!("PathSnapEverythingReply");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(reply_wnd_proc),
            hInstance: hinstance.into(),
            lpszClassName: class_name,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            Default::default(),
            class_name,
            w!(""),
            Default::default(),
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            None,
            hinstance,
            None,
        )
        .ok()?;

        SetWindowLongPtrW(hwnd, GWLP_USERDATA, state as isize);
        Some(hwnd)
    }
}

unsafe extern "system" fn reply_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_COPYDATA {
        let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ReplyState;
        if !state_ptr.is_null() {
            let cds = &*(lparam.0 as *const COPYDATASTRUCT);
            if cds.dwData == REPLY_MSG_ID as usize && !cds.lpData.is_null() && cds.cbData > 0 {
                let bytes = std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize);
                (*state_ptr).bytes = bytes.to_vec();
                (*state_ptr).done = true;
                return LRESULT(1);
            }
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

/// Parses an EVERYTHING_IPC_LIST2 reply: header {totitems, numitems, offset,
/// request_flags, sort_type}, then numitems x {flags, data_offset}. Each item's data
/// holds the requested fields in flag order: text = DWORD length + WCHARs + NUL,
/// size = 8 bytes, dates = FILETIME. Returns None if the reply is not a LIST2.
pub fn parse_list2_bytes(bytes: &[u8]) -> Option<Vec<FileHit>> {
    let dword = |at: usize| -> Option<u32> {
        bytes.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()))
    };
    let qword = |at: usize| -> Option<u64> {
        bytes.get(at..at + 8).map(|b| u64::from_le_bytes(b.try_into().unwrap()))
    };
    let numitems = dword(4)? as usize;
    let flags = dword(12)?;
    if flags & REQUEST_FULL_PATH == 0 {
        return None;
    }
    let mut out = Vec::with_capacity(numitems);
    for i in 0..numitems {
        let item_at = 20 + i * 8;
        let mut p = dword(item_at + 4)? as usize;
        let mut path = None;
        let (mut size, mut modified) = (None, None);
        // Fields come in ascending flag-bit order; walk the ones that were returned.
        for bit in 0..32u32 {
            let f = 1u32 << bit;
            if flags & f == 0 {
                continue;
            }
            match f {
                0x1 | 0x2 | 0x4 | 0x8 => {
                    let len = dword(p)? as usize;
                    let start = p + 4;
                    let chars: Vec<u16> = bytes
                        .get(start..start + len * 2)?
                        .chunks_exact(2)
                        .map(|c| u16::from_le_bytes([c[0], c[1]]))
                        .collect();
                    if f == REQUEST_FULL_PATH {
                        path = Some(String::from_utf16_lossy(&chars));
                    }
                    p = start + (len + 1) * 2;
                }
                REQUEST_SIZE => {
                    let v = qword(p)?;
                    size = (v != u64::MAX).then_some(v);
                    p += 8;
                }
                0x20 | REQUEST_DATE_MODIFIED | 0x80 | 0x100 => {
                    let ft = qword(p)?;
                    if f == REQUEST_DATE_MODIFIED && ft != 0 && ft != u64::MAX {
                        modified = Some(filetime_to_unix(ft));
                    }
                    p += 8;
                }
                // Anything else we did not ask for: cannot know its size, stop safely.
                _ => return Some(out),
            }
        }
        if let Some(path) = path {
            out.push(FileHit { path, size, modified });
        }
    }
    Some(out)
}

/// FILETIME (100 ns ticks since 1601-01-01) to Unix seconds.
fn filetime_to_unix(ft: u64) -> i64 {
    (ft / 10_000_000) as i64 - 11_644_473_600
}

pub fn parse_everything_list_bytes(bytes: &[u8]) -> Vec<String> {
    if bytes.len() < size_of::<EverythingIpcListHeader>() {
        return Vec::new();
    }
    let header = unsafe { *(bytes.as_ptr() as *const EverythingIpcListHeader) };
    let count = header.numitems as usize;
    let items_start = size_of::<EverythingIpcListHeader>();
    let item_size = size_of::<EverythingIpcItem>();

    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let offset = items_start + i * item_size;
        if offset + item_size > bytes.len() {
            break;
        }
        let item = unsafe { *(bytes.as_ptr().add(offset) as *const EverythingIpcItem) };
        let name = read_utf16_at(bytes, item.name_offset as usize);
        let path = read_utf16_at(bytes, item.path_offset as usize);
        let full = if path.is_empty() {
            name
        } else if path.ends_with('\\') {
            format!("{path}{name}")
        } else {
            format!("{path}\\{name}")
        };
        if !full.is_empty() {
            out.push(full);
        }
    }
    out
}

fn read_utf16_at(bytes: &[u8], byte_offset: usize) -> String {
    if byte_offset >= bytes.len() {
        return String::new();
    }
    let mut u16s = Vec::new();
    let mut pos = byte_offset;
    while pos + 1 < bytes.len() {
        let ch = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]);
        if ch == 0 {
            break;
        }
        u16s.push(ch);
        pos += 2;
    }
    String::from_utf16_lossy(&u16s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_query2_reply_with_size_and_date() {
        // header: totitems, numitems, offset, request_flags, sort_type
        let flags = REQUEST_FULL_PATH | REQUEST_SIZE | REQUEST_DATE_MODIFIED;
        let mut buf: Vec<u8> = Vec::new();
        for v in [1u32, 1, 0, flags, SORT_DATE_MODIFIED_DESCENDING] {
            buf.extend_from_slice(&v.to_le_bytes());
        }
        // one item: flags, data_offset (right after the item table)
        let data_at = (20 + 8) as u32;
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&data_at.to_le_bytes());
        let path: Vec<u16> = r"D:\Jobs\plan.pdf".encode_utf16().collect();
        buf.extend_from_slice(&(path.len() as u32).to_le_bytes());
        for u in &path {
            buf.extend_from_slice(&u.to_le_bytes());
        }
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(&123_456u64.to_le_bytes());
        // 2026-01-01T00:00:00Z = 1767225600 Unix seconds
        let ft = (1_767_225_600u64 + 11_644_473_600) * 10_000_000;
        buf.extend_from_slice(&ft.to_le_bytes());

        let hits = parse_list2_bytes(&buf).unwrap();
        assert_eq!(
            hits,
            vec![FileHit { path: r"D:\Jobs\plan.pdf".into(), size: Some(123_456), modified: Some(1_767_225_600) }]
        );
        // A plain LIST reply (no full-path flag) is rejected so we can fall back.
        assert!(parse_list2_bytes(&[0u8; 28]).is_none());
    }

    #[test]
    fn file_query_adds_category_filter() {
        assert_eq!(build_file_query("a", FileCategory::All), None);
        assert_eq!(build_file_query(" invoice ", FileCategory::All).as_deref(), Some("file: invoice"));
        assert_eq!(build_file_query("plan", FileCategory::Pdf).as_deref(), Some("file: plan ext:pdf"));
        assert!(build_file_query("plan", FileCategory::Cad).unwrap().contains("dwg;dxf"));
    }

    #[test]
    fn folder_query_requires_two_chars() {
        assert_eq!(build_folder_query(""), None);
        assert_eq!(build_folder_query("a"), None);
        assert_eq!(build_folder_query("ab"), Some("folder: ab".to_string()));
    }

    #[test]
    fn parses_everything_ipc_list_buffer() {
        let header = EverythingIpcListHeader {
            totfolders: 1,
            totfiles: 0,
            totitems: 1,
            numfolders: 1,
            numfiles: 0,
            numitems: 1,
            offset: 0,
        };
        let path_w: Vec<u16> = "C:\\Projects".encode_utf16().chain(std::iter::once(0)).collect();
        let name_w: Vec<u16> = "PathSnap".encode_utf16().chain(std::iter::once(0)).collect();

        let str_base = size_of::<EverythingIpcListHeader>() + size_of::<EverythingIpcItem>();
        let path_off = str_base as u32;
        let name_off = (str_base + path_w.len() * 2) as u32;

        let item = EverythingIpcItem {
            flags: 1,
            name_offset: name_off,
            path_offset: path_off,
        };

        let mut buf = Vec::new();
        buf.extend_from_slice(unsafe {
            std::slice::from_raw_parts(
                &header as *const _ as *const u8,
                size_of::<EverythingIpcListHeader>(),
            )
        });
        buf.extend_from_slice(unsafe {
            std::slice::from_raw_parts(
                &item as *const _ as *const u8,
                size_of::<EverythingIpcItem>(),
            )
        });
        for u in path_w {
            buf.extend_from_slice(&u.to_le_bytes());
        }
        for u in name_w {
            buf.extend_from_slice(&u.to_le_bytes());
        }

        assert_eq!(
            parse_everything_list_bytes(&buf),
            vec![r"C:\Projects\PathSnap".to_string()]
        );
    }
}
