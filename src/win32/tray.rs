//! Background thread: tray icon, file-dialog tracking and the docked folder panel.
//!
//! When an Open/Save dialog comes to the front, the folder panel docks beside it
//! (without taking focus), follows it when it moves, and hides when the user switches
//! away. Typing in the dialog's own File name box is forwarded to the UI as an
//! Everything folder search. When the dialog closes, its last folder is remembered.

use crate::config::{AppConfig, DialogAction, PortableStore};
use crate::plog;
use crate::startup;
use crate::win32::dialogs::{
    detect_file_dialog, get_control_text, inject_path_into_dialog, read_address_bar,
    DetectedDialog,
};
use crate::win32::explorer::enumerate_explorer_tabs;
use crate::win32::file_pilot::enumerate_file_pilot_paths;
use crate::win32::hotkey::{parse_hotkey, to_win32_modifiers};
use crate::win32::recent::folder_from_address_text;
use crate::win32::{tray_icon, window};
use std::cell::Cell;
use std::sync::{mpsc::Sender, Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DestroyMenu, DestroyWindow, DispatchMessageW,
    GetCursorPos, GetForegroundWindow, GetMessageW, GetWindowLongPtrW, GetWindowThreadProcessId,
    IsIconic, IsWindow, KillTimer, PostMessageW, RegisterClassW, SetForegroundWindow, SetTimer,
    SetWindowLongPtrW, TrackPopupMenu, EVENT_OBJECT_LOCATIONCHANGE, EVENT_SYSTEM_FOREGROUND,
    GWLP_USERDATA, MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG, OBJID_WINDOW,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_APP,
    WM_COMMAND, WM_DESTROY, WM_HOTKEY, WM_LBUTTONDBLCLK, WM_NULL, WM_RBUTTONUP, WM_TIMER,
    WNDCLASSW,
};

const WM_TRAY_ICON: u32 = WM_APP + 1;
const TIMER_POLL: usize = 1;
const TIMER_TRAY_RETRY: usize = 2;
const HOTKEY_DIALOG_ID: i32 = 1001;

pub const MENU_SETTINGS: usize = 2002;
const MENU_CHECK_UPDATES: usize = 2003;
const MENU_TOGGLE_STARTUP: usize = 2004;
const MENU_EXIT: usize = 2005;

/// A dialog counts as "freshly opened" (QuickSwitch issue #77 delays) for this long.
const FIRST_OPEN_WINDOW: Duration = Duration::from_millis(2000);

pub const SETTINGS_SIZE: (f32, f32) = (560.0, 460.0);
pub const UPDATER_SIZE: (f32, f32) = (480.0, 320.0);

#[derive(Debug, Clone)]
pub enum AppEvent {
    /// A file dialog is in front and the panel is (being) shown beside it.
    DialogActive {
        dialog: DetectedDialog,
        is_first_open: bool,
        current_folder: Option<String>,
    },
    /// The dialog navigated (address bar changed).
    DialogFolder(Option<String>),
    /// Text typed in the dialog's File name box ("" = nothing typed by the user).
    DialogQuery(String),
    /// Panel hidden (dialog closed, user switched away, or Ctrl+Q).
    DialogInactive,
    OpenSettings,
    OpenUpdater,
    StartupChanged(bool),
}

struct Tracked {
    dlg: DetectedDialog,
    since: Instant,
    panel_shown: bool,
    user_hidden: bool,
    initial_text: Option<String>,
    last_text: Option<String>,
    folder: Option<String>,
    move_hook: HWINEVENTHOOK,
}

struct TrayThreadState {
    tx: Sender<AppEvent>,
    config: Arc<Mutex<AppConfig>>,
    repaint_cb: Arc<dyn Fn() + Send + Sync>,
    store: PortableStore,
    dialog_hotkey_active: bool,
    tracked: Option<Tracked>,
}

impl TrayThreadState {
    fn send(&self, ev: AppEvent) {
        if !matches!(ev, AppEvent::DialogQuery(_)) {
            plog!("monitor: event {ev:?}");
        }
        let _ = self.tx.send(ev);
        (self.repaint_cb)();
    }
}

thread_local! {
    /// The monitor window, for WinEvent callbacks (they run on this thread).
    static MONITOR_HWND: Cell<isize> = const { Cell::new(0) };
}

fn state_from(hwnd: HWND) -> Option<&'static mut TrayThreadState> {
    let p = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut TrayThreadState;
    (!p.is_null()).then(|| unsafe { &mut *p })
}

pub fn spawn_win32_monitor_thread(
    tx: Sender<AppEvent>,
    config: Arc<Mutex<AppConfig>>,
    repaint_cb: Arc<dyn Fn() + Send + Sync>,
) {
    std::thread::spawn(move || unsafe {
        let Ok(hinstance) = GetModuleHandleW(PCWSTR::null()) else {
            return;
        };
        let class_name = w!("PathSnapTrayMonitorWnd");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(tray_wnd_proc),
            hInstance: hinstance.into(),
            lpszClassName: class_name,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let Ok(hwnd) = CreateWindowExW(
            Default::default(),
            class_name,
            w!("PathSnap Monitor"),
            Default::default(),
            0,
            0,
            0,
            0,
            None,
            None,
            hinstance,
            None,
        ) else {
            plog!("monitor: CreateWindowExW failed");
            return;
        };
        MONITOR_HWND.with(|c| c.set(hwnd.0 as isize));

        let mut state = Box::new(TrayThreadState {
            tx,
            config,
            repaint_cb,
            store: PortableStore::new_portable(),
            dialog_hotkey_active: false,
            tracked: None,
        });
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, &mut *state as *mut TrayThreadState as isize);

        let _ = tray_icon::taskbar_created_msg();
        if !tray_icon::add(hwnd, WM_TRAY_ICON) {
            // Explorer not ready yet (e.g. launched at sign-in): retry every 2 s.
            let _ = SetTimer(hwnd, TIMER_TRAY_RETRY, 2000, None);
        }

        // React the moment a window comes to the front, not only on the poll tick.
        let fg_hook = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(win_event_proc),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );
        // Poll for things without events (filename typing, address changes, closes).
        let _ = SetTimer(hwnd, TIMER_POLL, 150, None);
        plog!("monitor: started (foreground hook ok={})", !fg_hook.is_invalid());

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            DispatchMessageW(&msg);
        }

        let _ = UnhookWinEvent(fg_hook);
        tray_icon::remove(hwnd);
        let _ = UnregisterHotKey(hwnd, HOTKEY_DIALOG_ID);
        let _ = DestroyWindow(hwnd);
        drop(state);
    });
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    let monitor = HWND(MONITOR_HWND.with(|c| c.get()) as *mut _);
    let Some(state) = state_from(monitor) else { return };
    if event == EVENT_SYSTEM_FOREGROUND {
        sync(monitor, state);
    } else if event == EVENT_OBJECT_LOCATIONCHANGE && id_object == OBJID_WINDOW.0 {
        if let Some(t) = &state.tracked {
            if t.panel_shown && t.dlg.hwnd == hwnd.0 as isize && !window::is_modal() {
                if IsIconic(hwnd).as_bool() {
                    hide_panel(state);
                } else {
                    let side = state.config.lock().map(|c| c.panel_side).unwrap_or_default();
                    window::present_panel(hwnd, side);
                }
            }
        }
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some(state) = state_from(hwnd) else {
        return windows::Win32::UI::WindowsAndMessaging::DefWindowProcW(hwnd, msg, wparam, lparam);
    };

    match msg {
        WM_TIMER if wparam.0 == TIMER_POLL => {
            sync(hwnd, state);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_TRAY_RETRY => {
            if tray_icon::add(hwnd, WM_TRAY_ICON) {
                let _ = KillTimer(hwnd, TIMER_TRAY_RETRY);
            }
            LRESULT(0)
        }
        m if m != 0 && m == tray_icon::taskbar_created_msg() => {
            plog!("tray: Explorer restarted, re-adding icon");
            if !tray_icon::add(hwnd, WM_TRAY_ICON) {
                let _ = SetTimer(hwnd, TIMER_TRAY_RETRY, 2000, None);
            }
            LRESULT(0)
        }
        WM_HOTKEY if wparam.0 as i32 == HOTKEY_DIALOG_ID => {
            // Ctrl+Q: show/hide the panel for the current dialog.
            let hide = state.tracked.as_ref().is_some_and(|t| t.panel_shown);
            if let Some(t) = state.tracked.as_mut() {
                t.user_hidden = hide;
                plog!("monitor: hotkey -> panel {}", if hide { "hidden" } else { "shown" });
            }
            if hide {
                hide_panel(state);
            } else {
                sync(hwnd, state);
            }
            LRESULT(0)
        }
        WM_TRAY_ICON => {
            match lparam.0 as u32 {
                WM_RBUTTONUP => show_tray_menu(hwnd),
                WM_LBUTTONDBLCLK => open_window(state, AppEvent::OpenSettings, SETTINGS_SIZE),
                _ => {}
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            match wparam.0 & 0xFFFF {
                MENU_SETTINGS => open_window(state, AppEvent::OpenSettings, SETTINGS_SIZE),
                MENU_CHECK_UPDATES => open_window(state, AppEvent::OpenUpdater, UPDATER_SIZE),
                MENU_TOGGLE_STARTUP => {
                    let new_val = !startup::is_startup_enabled();
                    if startup::set_startup_enabled(new_val).is_ok() {
                        state.send(AppEvent::StartupChanged(new_val));
                    }
                }
                MENU_EXIT => {
                    // eframe's loop does not run while its window is hidden, so a
                    // Close command would never be processed: remove the icon and exit.
                    plog!("monitor: exit requested from tray");
                    tray_icon::remove(hwnd);
                    std::process::exit(0);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_DESTROY => LRESULT(0),
        _ => windows::Win32::UI::WindowsAndMessaging::DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Settings / Updater: a normal, focusable window centred on screen.
fn open_window(state: &mut TrayThreadState, ev: AppEvent, size: (f32, f32)) {
    window::set_modal(true);
    if let Some(t) = state.tracked.as_mut() {
        t.panel_shown = false;
    }
    state.send(ev);
    window::present(None, size);
}

fn dialog_action(cfg: &AppConfig, dlg: &DetectedDialog) -> DialogAction {
    let rule = cfg
        .dialog_rules
        .get(&dlg.process_name)
        .or_else(|| cfg.dialog_rules.get(&dlg.fingerprint))
        .copied();
    match rule {
        Some(DialogAction::Default) | None => {
            if cfg.auto_switch {
                DialogAction::AutoSwitch
            } else {
                DialogAction::Default
            }
        }
        Some(a) => a,
    }
}

unsafe fn set_dialog_hotkey(hwnd: HWND, state: &mut TrayThreadState, on: bool, spec: &str) {
    if on == state.dialog_hotkey_active {
        return;
    }
    if on {
        if let Some(hk) = parse_hotkey(spec) {
            match RegisterHotKey(hwnd, HOTKEY_DIALOG_ID, to_win32_modifiers(hk.modifiers), hk.vk) {
                Ok(()) => state.dialog_hotkey_active = true,
                Err(e) => plog!("monitor: RegisterHotKey('{spec}') failed: {e}"),
            }
        }
    } else {
        let _ = UnregisterHotKey(hwnd, HOTKEY_DIALOG_ID);
        state.dialog_hotkey_active = false;
    }
}

fn hide_panel(state: &mut TrayThreadState) {
    match state.tracked.as_mut() {
        Some(t) if t.panel_shown => t.panel_shown = false,
        _ => return,
    }
    if !window::is_modal() {
        window::hide(None);
    }
    state.send(AppEvent::DialogInactive);
}

/// Forget the tracked dialog, remembering the folder it was last showing.
fn finish_tracking(state: &mut TrayThreadState) {
    let Some(t) = state.tracked.take() else { return };
    unsafe {
        let _ = UnhookWinEvent(t.move_hook);
    }
    if let Some(folder) = &t.folder {
        let max = state.config.lock().map(|c| c.max_recent).unwrap_or(15);
        state.store.push_recent(folder, max);
        plog!("monitor: dialog {} done, remembered '{folder}'", t.dlg.hwnd);
    }
    if t.panel_shown {
        if !window::is_modal() {
            window::hide(None);
        }
        state.send(AppEvent::DialogInactive);
    }
}

unsafe fn dialog_folder(dlg: &DetectedDialog) -> Option<String> {
    read_address_bar(HWND(dlg.hwnd as *mut _)).and_then(|t| folder_from_address_text(&t))
}

/// Brings panel state in line with whatever is in the foreground right now.
unsafe fn sync(hwnd: HWND, state: &mut TrayThreadState) {
    let fg = GetForegroundWindow();
    // Our own window in front (Settings): leave everything alone.
    if window::is_main_window(fg) || window::is_modal() {
        return;
    }

    if let Some(t) = &state.tracked {
        if !IsWindow(HWND(t.dlg.hwnd as *mut _)).as_bool() {
            finish_tracking(state);
        }
    }

    let Some(dlg) = detect_file_dialog(fg) else {
        set_dialog_hotkey(hwnd, state, false, "");
        hide_panel(state);
        return;
    };

    let cfg = state.config.lock().unwrap().clone();
    let action = dialog_action(&cfg, &dlg);
    if action == DialogAction::Blacklist {
        set_dialog_hotkey(hwnd, state, false, "");
        hide_panel(state);
        return;
    }
    set_dialog_hotkey(hwnd, state, true, &cfg.dialog_hotkey);

    if state.tracked.as_ref().map_or(true, |t| t.dlg.hwnd != dlg.hwnd) {
        finish_tracking(state);
        plog!(
            "monitor: new dialog hwnd={} kind={:?} proc={} title='{}' action={action:?}",
            dlg.hwnd,
            dlg.kind,
            dlg.process_name,
            dlg.title
        );
        let mut pid = 0u32;
        let tid = GetWindowThreadProcessId(fg, Some(&mut pid));
        let move_hook = SetWinEventHook(
            EVENT_OBJECT_LOCATIONCHANGE,
            EVENT_OBJECT_LOCATIONCHANGE,
            None,
            Some(win_event_proc),
            pid,
            tid,
            WINEVENT_OUTOFCONTEXT,
        );
        let text = (dlg.edit_hwnd != 0)
            .then(|| get_control_text(HWND(dlg.edit_hwnd as *mut _)))
            .flatten();
        state.tracked = Some(Tracked {
            dlg: dlg.clone(),
            since: Instant::now(),
            panel_shown: false,
            user_hidden: false,
            initial_text: text.clone(),
            last_text: text,
            folder: dialog_folder(&dlg),
            move_hook,
        });

        if action == DialogAction::AutoSwitch {
            let target = cfg
                .enable_explorer
                .then(|| enumerate_explorer_tabs().into_iter().next().map(|t| t.path))
                .flatten()
                .or_else(|| {
                    cfg.enable_file_pilot
                        .then(|| enumerate_file_pilot_paths().into_iter().next().map(|p| p.path))
                        .flatten()
                });
            plog!("monitor: AutoSwitch target={target:?}");
            if let Some(path) = target {
                if let Err(e) =
                    inject_path_into_dialog(&dlg, &path, cfg.send_enter, true, cfg.select_path_attempts)
                {
                    plog!("monitor: AutoSwitch failed: {e}");
                }
            }
        }
    }

    let mut events = Vec::new();
    {
        let t = state.tracked.as_mut().unwrap();

        let folder = dialog_folder(&t.dlg);
        if folder.is_some() && folder != t.folder {
            t.folder = folder.clone();
            events.push(AppEvent::DialogFolder(folder));
        }

        if !t.user_hidden && !t.panel_shown && !IsIconic(fg).as_bool() {
            t.panel_shown = true;
            events.insert(
                0,
                AppEvent::DialogActive {
                    dialog: t.dlg.clone(),
                    is_first_open: t.since.elapsed() < FIRST_OPEN_WINDOW,
                    current_folder: t.folder.clone(),
                },
            );
        }

        // Typing in the dialog's own File name box drives the Everything search.
        if t.dlg.edit_hwnd != 0 {
            let text = get_control_text(HWND(t.dlg.edit_hwnd as *mut _));
            if text.is_some() && text != t.last_text {
                t.last_text = text.clone();
                let typed = if text == t.initial_text { String::new() } else { text.unwrap_or_default() };
                events.push(AppEvent::DialogQuery(typed));
            }
        }
    }

    let show = matches!(events.first(), Some(AppEvent::DialogActive { .. }));
    for ev in events {
        state.send(ev);
    }
    if show {
        window::present_panel(fg, cfg.panel_side);
    }
}

unsafe fn show_tray_menu(hwnd: HWND) {
    let Ok(menu) = CreatePopupMenu() else {
        return;
    };
    let _ = AppendMenuW(menu, MF_STRING, MENU_SETTINGS, w!("Settings..."));
    let _ = AppendMenuW(menu, MF_STRING, MENU_CHECK_UPDATES, w!("Check for Updates..."));
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());

    let startup_flag = if startup::is_startup_enabled() {
        MF_CHECKED
    } else {
        MF_UNCHECKED
    };
    let _ = AppendMenuW(
        menu,
        MF_STRING | startup_flag,
        MENU_TOGGLE_STARTUP,
        w!("Start with Windows"),
    );
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    let _ = AppendMenuW(menu, MF_STRING, MENU_EXIT, w!("Exit PathSnap"));

    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(hwnd);
    let _ = TrackPopupMenu(menu, TPM_LEFTALIGN | TPM_BOTTOMALIGN, pt.x, pt.y, 0, hwnd, None);
    // Documented TrackPopupMenu quirk: without this the menu may not close on outside clicks.
    let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
    let _ = DestroyMenu(menu);
}
