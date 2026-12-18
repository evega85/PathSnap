#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod diag;
mod log;
mod startup;
mod ui;
mod win32;

use crate::config::{AppConfig, FavoriteEntry, PanelSide, PortableStore};
use crate::ui::palette::{make_display_name, PaletteItem, PathSource};
use crate::ui::panel::{self, FileSort, PanelAction, PanelModel, PanelSections, Theme};
use crate::ui::settings::{render_settings_panel, SettingsViewState};
use crate::ui::updater::{render_updater_modal, UpdaterState};
use crate::win32::dialogs::{inject_path_into_dialog, pick_file_in_dialog, DetectedDialog};
use crate::win32::everything::{
    query_everything_files_detailed, query_everything_folders, FileCategory, FileHit,
};
use crate::win32::explorer::enumerate_explorer_tabs;
use crate::win32::file_pilot::enumerate_file_pilot_paths;
use crate::win32::recent::windows_recent_folders;
use crate::win32::tray::{spawn_win32_monitor_thread, AppEvent, SETTINGS_SIZE};
use crate::win32::window;
use eframe::egui;
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MAX_OPEN: usize = 8;
const MAX_RECENT: usize = 12;
const EVERYTHING_DEBOUNCE: Duration = Duration::from_millis(150);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveView {
    Hidden,
    Panel,
    Settings,
    Updater,
}

struct PathSnapApp {
    store: PortableStore,
    config: Arc<Mutex<AppConfig>>,
    rx: Receiver<AppEvent>,
    view: ActiveView,
    theme: Theme,

    target_dialog: Option<DetectedDialog>,
    is_first_open: bool,
    current_folder: Option<String>,

    sections: Arc<Mutex<PanelSections>>,
    /// Bumped per dialog so a slow loader can't overwrite a newer dialog's lists.
    sections_generation: Arc<AtomicU64>,
    favorites: Vec<FavoriteEntry>,

    query: String,
    query_changed_at: Option<Instant>,
    query_dispatched: bool,
    everything_items: Arc<Mutex<Vec<PaletteItem>>>,
    /// Bumped per query so a slow Everything reply cannot overwrite a newer one.
    ev_generation: Arc<AtomicU64>,

    settings_state: SettingsViewState,
    updater_state: UpdaterState,
    status_toast: Option<(String, Instant)>,
    /// Scroll the panel lists back to the top on the next frame.
    reset_scroll: bool,
    /// Caret goes into the search box on the next frame.
    focus_search: bool,
    /// The panel took the keyboard for its search box.
    panel_has_keyboard: bool,

    // Detailed file search (bottom strip).
    file_category: FileCategory,
    file_hits: Arc<Mutex<Vec<FileHit>>>,
    file_generation: Arc<AtomicU64>,
    files_dispatched: bool,
    file_sort: FileSort,
    file_sort_desc: bool,
}

impl PathSnapApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let store = PortableStore::new_portable();
        let cfg = store.load_config();
        let favorites = store.load_favorites();
        let settings_state = SettingsViewState::from_config(&cfg);
        let (check_upd, repo) = (cfg.check_updates_on_start, cfg.github_repo.clone());
        let config = Arc::new(Mutex::new(cfg));
        let theme = Theme::system();
        apply_theme(&cc.egui_ctx, &theme);

        // The monitor thread must start here, not in `ui()`: eframe stops calling
        // `ui()` once the window is hidden, so the monitor shows it via Win32.
        match main_hwnd_from(cc) {
            Some(h) => window::set_main_hwnd(h),
            None => plog!("startup: could not read the main window HWND"),
        }
        let (tx, rx) = mpsc::channel();
        let ctx_clone = cc.egui_ctx.clone();
        spawn_win32_monitor_thread(
            tx,
            config.clone(),
            Arc::new(move || ctx_clone.request_repaint()),
        );
        plog!(
            "startup: PathSnap {} hwnd={:?}",
            env!("CARGO_PKG_VERSION"),
            window::main_hwnd().map(|h| h.0 as isize)
        );

        let updater_state = UpdaterState::default();
        if check_upd {
            updater_state.check_async(repo, Some(cc.egui_ctx.clone()));
        }

        Self {
            store,
            config,
            rx,
            view: ActiveView::Hidden,
            theme,
            target_dialog: None,
            is_first_open: false,
            current_folder: None,
            sections: Arc::new(Mutex::new(PanelSections::default())),
            sections_generation: Arc::new(AtomicU64::new(0)),
            favorites,
            query: String::new(),
            query_changed_at: None,
            query_dispatched: true,
            everything_items: Arc::new(Mutex::new(Vec::new())),
            ev_generation: Arc::new(AtomicU64::new(0)),
            settings_state,
            updater_state,
            status_toast: None,
            reset_scroll: true,
            focus_search: false,
            panel_has_keyboard: false,
            file_category: FileCategory::All,
            file_hits: Arc::new(Mutex::new(Vec::new())),
            file_generation: Arc::new(AtomicU64::new(0)),
            files_dispatched: true,
            file_sort: FileSort::Modified,
            file_sort_desc: true,
        }
    }

    fn fav_set(&self) -> HashSet<String> {
        self.favorites.iter().map(|f| f.path.to_ascii_lowercase()).collect()
    }

    fn pinned_items(&self) -> Vec<PaletteItem> {
        self.favorites
            .iter()
            .map(|f| PaletteItem {
                display_name: f.label.clone().unwrap_or_else(|| make_display_name(&f.path)),
                path: f.path.clone(),
                source: PathSource::Favorite,
                is_favorite: true,
            })
            .collect()
    }

    /// Loads Open / Recent folders on a worker thread (COM + .lnk reads take a moment).
    fn load_sections(&self, ctx: &egui::Context) {
        let cfg = self.config.lock().unwrap().clone();
        let store = self.store.clone();
        let fav = self.fav_set();
        let out = self.sections.clone();
        let gen = self.sections_generation.fetch_add(1, Ordering::SeqCst) + 1;
        let gen_arc = self.sections_generation.clone();
        let ctx = ctx.clone();
        {
            // Keep showing the previous lists until the new ones arrive (no flicker).
            let mut s = out.lock().unwrap();
            s.loaded = false;
        }

        std::thread::spawn(move || {
            let started = Instant::now();
            let mut seen: HashSet<String> = fav.clone();
            let item = |path: String, source: PathSource| PaletteItem {
                display_name: make_display_name(&path),
                is_favorite: fav.contains(&path.to_ascii_lowercase()),
                path,
                source,
            };

            let mut open = Vec::new();
            let mut fp_recent = Vec::new();
            if cfg.enable_explorer {
                for t in enumerate_explorer_tabs() {
                    if seen.insert(t.path.to_ascii_lowercase()) {
                        open.push(item(t.path, PathSource::Explorer));
                    }
                }
            }
            if cfg.enable_file_pilot {
                for p in enumerate_file_pilot_paths() {
                    if p.is_recent {
                        fp_recent.push(p.path);
                    } else if seen.insert(p.path.to_ascii_lowercase()) {
                        open.push(item(p.path, PathSource::FilePilot));
                    }
                }
            }
            open.truncate(MAX_OPEN);

            // Recent: folders dialogs ended in (PathSnap's own history), then the folders
            // of files Windows lists as recent, then File Pilot's history.
            let mut recent = Vec::new();
            let candidates = store
                .load_recent()
                .into_iter()
                .chain(windows_recent_folders(MAX_RECENT * 2))
                .chain(fp_recent);
            for p in candidates {
                if recent.len() >= MAX_RECENT {
                    break;
                }
                if std::path::Path::new(&p).is_dir() && seen.insert(p.to_ascii_lowercase()) {
                    recent.push(item(p, PathSource::Recent));
                }
            }

            plog!(
                "panel: loaded {} open, {} recent in {} ms",
                open.len(),
                recent.len(),
                started.elapsed().as_millis()
            );
            if gen_arc.load(Ordering::SeqCst) == gen {
                *out.lock().unwrap() = PanelSections { open, recent, loaded: true };
                ctx.request_repaint();
            }
        });
    }

    fn activate_path(&mut self, path: &str) {
        let Some(dlg) = self.target_dialog.clone() else { return };
        let cfg = self.config.lock().unwrap().clone();
        plog!("activate: '{path}' dialog={}", dlg.hwnd);
        match inject_path_into_dialog(
            &dlg,
            path,
            cfg.send_enter,
            self.is_first_open,
            cfg.select_path_attempts,
        ) {
            Ok(()) => {
                self.store.push_recent(path, cfg.max_recent);
                self.current_folder = Some(path.to_string());
                self.is_first_open = false;
                self.status_toast = None;
            }
            Err(e) => {
                plog!("activate: dialog inject failed: {e}");
                self.status_toast = Some((e, Instant::now()));
            }
        }
    }

    fn return_keyboard(&mut self) {
        if !self.panel_has_keyboard {
            return;
        }
        self.panel_has_keyboard = false;
        if let Some(d) = &self.target_dialog {
            window::return_focus(windows::Win32::Foundation::HWND(d.hwnd as *mut _));
        } else {
            window::restore_noactivate();
        }
    }

    fn toggle_favorite(&mut self, path: &str) {
        let key = path.to_ascii_lowercase();
        if let Some(pos) = self.favorites.iter().position(|f| f.path.to_ascii_lowercase() == key) {
            self.favorites.remove(pos);
        } else {
            self.favorites.push(FavoriteEntry { path: path.to_string(), label: None });
        }
        let _ = self.store.save_favorites(&self.favorites);
        let fav = self.fav_set();
        let mut s = self.sections.lock().unwrap();
        // A newly pinned folder moves to Pinned rather than showing twice.
        s.open.retain(|i| !fav.contains(&i.path.to_ascii_lowercase()));
        s.recent.retain(|i| !fav.contains(&i.path.to_ascii_lowercase()));
        drop(s);
        for i in self.everything_items.lock().unwrap().iter_mut() {
            i.is_favorite = fav.contains(&i.path.to_ascii_lowercase());
        }
    }

    fn poll_events(&mut self, ctx: &egui::Context) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                AppEvent::DialogActive { dialog, is_first_open, current_folder } => {
                    let same = self.target_dialog.as_ref().is_some_and(|d| d.hwnd == dialog.hwnd);
                    self.target_dialog = Some(dialog);
                    self.is_first_open = is_first_open;
                    self.current_folder = current_folder;
                    self.view = ActiveView::Panel;
                    self.status_toast = None;
                    self.favorites = self.store.load_favorites();
                    let theme = Theme::system();
                    if theme.dark != self.theme.dark {
                        self.theme = theme;
                        apply_theme(ctx, &self.theme);
                    }
                    if !same {
                        self.set_query(String::new());
                    }
                    self.load_sections(ctx);
                    self.reset_scroll = true;
                }
                AppEvent::DialogFolder(folder) => self.current_folder = folder,
                AppEvent::DialogInactive => {
                    if self.view == ActiveView::Panel {
                        self.view = ActiveView::Hidden;
                    }
                }
                AppEvent::OpenSettings => {
                    let cfg = self.config.lock().unwrap().clone();
                    self.settings_state = SettingsViewState::from_config(&cfg);
                    self.view = ActiveView::Settings;
                }
                AppEvent::OpenUpdater => {
                    let repo = self.config.lock().unwrap().github_repo.clone();
                    self.updater_state.check_async(repo, Some(ctx.clone()));
                    self.view = ActiveView::Updater;
                }
                AppEvent::StartupChanged(enabled) => {
                    self.settings_state.startup_enabled = enabled;
                }
            }
        }
    }

    fn set_query(&mut self, q: String) {
        if q == self.query {
            return;
        }
        self.query = q;
        self.reset_scroll = true;
        self.query_changed_at = Some(Instant::now());
        self.query_dispatched = false;
        self.ev_generation.fetch_add(1, Ordering::SeqCst);
        self.everything_items.lock().unwrap().clear();
        self.restart_file_search();
    }

    fn restart_file_search(&mut self) {
        self.files_dispatched = false;
        self.file_generation.fetch_add(1, Ordering::SeqCst);
        self.file_hits.lock().unwrap().clear();
    }

    /// Detailed Everything file search for the bottom strip, newest first.
    fn maybe_search_files(&mut self, ctx: &egui::Context) {
        if self.files_dispatched {
            return;
        }
        let q = self.query.trim().to_string();
        let cfg = self.config.lock().unwrap().clone();
        if cfg.panel_side != PanelSide::Bottom || !cfg.enable_everything || q.chars().count() < 2 {
            self.files_dispatched = true;
            return;
        }
        let waited = self.query_changed_at.map_or(EVERYTHING_DEBOUNCE, |t| t.elapsed());
        if waited < EVERYTHING_DEBOUNCE {
            ctx.request_repaint_after(EVERYTHING_DEBOUNCE - waited);
            return;
        }
        self.files_dispatched = true;
        let out = self.file_hits.clone();
        let gen_arc = self.file_generation.clone();
        let my_gen = gen_arc.load(Ordering::SeqCst);
        let category = self.file_category;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let hits: Vec<FileHit> = query_everything_files_detailed(&q, category, 300)
                .into_iter()
                .filter(|h| !is_noise_file(&h.path))
                .take(60)
                .collect();
            if gen_arc.load(Ordering::SeqCst) == my_gen {
                *out.lock().unwrap() = hits;
                ctx.request_repaint();
            }
        });
    }

    fn pick_file(&mut self, path: &str, open: bool) {
        let Some(dlg) = self.target_dialog.clone() else { return };
        let cfg = self.config.lock().unwrap().clone();
        match pick_file_in_dialog(&dlg, path, open, cfg.send_enter, self.is_first_open, cfg.select_path_attempts) {
            Ok(()) => {
                if let Some(folder) = std::path::Path::new(path).parent() {
                    let folder = folder.to_string_lossy().to_string();
                    self.store.push_recent(&folder, cfg.max_recent);
                    self.current_folder = Some(folder);
                }
                self.is_first_open = false;
                self.status_toast = None;
            }
            Err(e) => {
                plog!("pick: failed: {e}");
                self.status_toast = Some((e, Instant::now()));
            }
        }
    }

    /// Searches Everything for folders matching the File name box text, once typing pauses.
    fn maybe_search_everything(&mut self, ctx: &egui::Context) {
        if self.query_dispatched {
            return;
        }
        let q = self.query.trim().to_string();
        if !self.config.lock().unwrap().enable_everything || !is_searchable(&q) {
            self.query_dispatched = true;
            return;
        }
        let waited = self.query_changed_at.map_or(EVERYTHING_DEBOUNCE, |t| t.elapsed());
        if waited < EVERYTHING_DEBOUNCE {
            ctx.request_repaint_after(EVERYTHING_DEBOUNCE - waited);
            return;
        }
        self.query_dispatched = true;
        let out = self.everything_items.clone();
        let gen_arc = self.ev_generation.clone();
        let my_gen = gen_arc.load(Ordering::SeqCst);
        let fav = self.fav_set();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let items: Vec<PaletteItem> = rank_folder_matches(&q, query_everything_folders(&q, 300))
                .into_iter()
                .take(15)
                .map(|p| PaletteItem {
                    display_name: make_display_name(&p),
                    is_favorite: fav.contains(&p.to_ascii_lowercase()),
                    path: p,
                    source: PathSource::Everything,
                })
                .collect();
            if gen_arc.load(Ordering::SeqCst) == my_gen {
                *out.lock().unwrap() = items;
                ctx.request_repaint();
            }
        });
    }

    fn close_modal(&mut self) {
        self.view = ActiveView::Hidden;
        window::set_modal(false);
        window::hide(None);
    }
}

/// Worth an Everything folder search: 2+ characters and not a path being typed.
fn is_searchable(q: &str) -> bool {
    q.chars().count() >= 2 && !q.contains(['\\', '/', ':', '*', '?', '"'])
}

/// Files nobody picks in a file dialog: app caches, temp copies, build output.
fn is_noise_file(p: &str) -> bool {
    is_noise_folder(p) || p.to_ascii_lowercase().contains("\\appdata\\")
}

/// Build / dependency / temp folders that drown real results.
fn is_noise_folder(p: &str) -> bool {
    let l = p.to_ascii_lowercase();
    [
        "\\node_modules",
        "\\.git",
        "\\.pnpm",
        "\\target\\debug",
        "\\target\\release",
        "\\appdata\\local\\temp",
        "\\__pycache__",
        "\\.venv",
        "\\$recycle.bin",
        "\\.gradle",
        "\\.nuget",
        "\\.cargo\\registry",
        "\\winsxs",
    ]
    .iter()
    .any(|n| l.contains(n))
}

/// Orders Everything's (name-sorted) folder hits by usefulness: exact name, then name
/// prefix, then name contains; shallower paths first; system / app-data / package
/// folders pushed to the bottom and build junk dropped.
fn rank_folder_matches(query: &str, paths: Vec<String>) -> Vec<String> {
    const BURIED: [&str; 8] = [
        "\\appdata\\",
        "\\program files",
        "\\programdata\\",
        ":\\windows\\",
        "\\site-packages",
        "\\lib\\",
        "\\.",
        "\\start menu\\",
    ];
    let q = query.trim().to_lowercase();
    let mut scored: Vec<(i32, String)> = paths
        .into_iter()
        .filter(|p| !is_noise_folder(p))
        .map(|p| {
            let lower = p.to_lowercase();
            let name = lower.trim_end_matches('\\').rsplit('\\').next().unwrap_or("");
            let mut score = if name == q {
                300
            } else if name.starts_with(&q) {
                200
            } else if name.contains(&q) {
                100
            } else {
                0
            };
            score -= 4 * lower.matches('\\').count() as i32;
            if BURIED.iter().any(|n| lower.contains(n)) {
                score -= 150;
            }
            (score, p)
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.len().cmp(&b.1.len())));
    scored.into_iter().map(|(_, p)| p).collect()
}

impl eframe::App for PathSnapApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_events(ctx);

        if self.view == ActiveView::Hidden {
            // eframe calls set_visible(true) after its first frame; undo that at startup.
            if window::is_main_visible() && !window::is_modal() {
                window::hide(None);
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if self.view == ActiveView::Hidden {
            return;
        }

        let ctx = &ui.ctx().clone();
        if self.view != ActiveView::Panel && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.close_modal();
            return;
        }

        let t = self.theme;
        let frame = egui::Frame::new()
            .fill(t.bg)
            .stroke(egui::Stroke::new(1.0_f32, t.border))
            .corner_radius(12)
            .inner_margin(egui::Margin::symmetric(10, 10));

        egui::CentralPanel::default().frame(frame).show(ui, |ui| match self.view {
            ActiveView::Hidden => {}
            ActiveView::Settings => {
                let mut save_cfg = None;
                let mut close = false;
                render_settings_panel(ui, &mut self.settings_state, &self.store, &mut save_cfg, &mut close);
                if let Some(new_cfg) = save_cfg {
                    *self.config.lock().unwrap() = new_cfg;
                }
                if close {
                    self.close_modal();
                }
            }
            ActiveView::Updater => {
                let repo = self.config.lock().unwrap().github_repo.clone();
                let mut close = false;
                render_updater_modal(ui, &self.updater_state, &repo, &mut close);
                if close {
                    self.close_modal();
                }
            }
            ActiveView::Panel => {
                self.maybe_search_everything(ctx);
                self.maybe_search_files(ctx);
                let side = self.config.lock().unwrap().panel_side;
                if side == PanelSide::Bottom {
                    let want = self.query.trim().chars().count() >= 2;
                    if window::set_bottom_expanded(want) {
                        if let Some(d) = &self.target_dialog {
                            window::present_panel(windows::Win32::Foundation::HWND(d.hwnd as *mut _), side);
                        }
                    }
                }
                let mut files = self.file_hits.lock().unwrap().clone();
                panel::sort_files(&mut files, self.file_sort, self.file_sort_desc);
                let files_pending = !self.files_dispatched
                    || (files.is_empty()
                        && self.query_changed_at.is_some_and(|c| c.elapsed() < Duration::from_millis(1200)));
                let sections = self.sections.lock().unwrap().clone();
                let pinned = self.pinned_items();
                let everything = self.everything_items.lock().unwrap().clone();
                let toast = self
                    .status_toast
                    .as_ref()
                    .filter(|(_, at)| at.elapsed() < Duration::from_secs(5))
                    .map(|(m, _)| m.clone());
                let searching = is_searchable(self.query.trim())
                    && everything.is_empty()
                    && self.query_changed_at.is_some_and(|c| c.elapsed() < Duration::from_millis(1200));
                if searching {
                    ctx.request_repaint_after(Duration::from_millis(200));
                }
                let model = PanelModel {
                    theme: t,
                    sections: &sections,
                    pinned: &pinned,
                    everything: &everything,
                    everything_pending: searching,
                    query: &self.query,
                    current_folder: self.current_folder.as_deref(),
                    toast: toast.as_deref(),
                    horizontal: self.config.lock().unwrap().panel_side == PanelSide::Bottom,
                    reset_scroll: std::mem::take(&mut self.reset_scroll),
                    files: &files,
                    files_pending,
                    category: self.file_category,
                    sort: self.file_sort,
                    sort_desc: self.file_sort_desc,
                    focus_search: std::mem::take(&mut self.focus_search),
                };
                // User clicked back into the dialog (or elsewhere): panel is click-through again.
                if self.panel_has_keyboard && !window::is_main_foreground() {
                    self.panel_has_keyboard = false;
                    window::restore_noactivate();
                }
                let action = panel::render(ui, &model);
                // Picking something hands the keyboard straight back to the dialog.
                if matches!(
                    action,
                    PanelAction::Navigate(_) | PanelAction::PickFile { .. } | PanelAction::SearchDone
                ) {
                    self.return_keyboard();
                }
                match action {
                    PanelAction::SetQuery(q) => self.set_query(q),
                    PanelAction::FocusSearch => {
                        if !self.panel_has_keyboard {
                            self.panel_has_keyboard = window::focus_panel();
                            plog!("panel: search box took keyboard={}", self.panel_has_keyboard);
                        }
                        self.focus_search = true;
                        ctx.request_repaint();
                    }
                    PanelAction::SearchDone => {}
                    PanelAction::Navigate(p) => self.activate_path(&p),
                    PanelAction::TogglePin(p) => self.toggle_favorite(&p),
                    PanelAction::OpenSettings => {
                        let cfg = self.config.lock().unwrap().clone();
                        self.settings_state = SettingsViewState::from_config(&cfg);
                        self.view = ActiveView::Settings;
                        window::set_modal(true);
                        window::present(None, SETTINGS_SIZE);
                    }
                    PanelAction::PickFile { path, open } => self.pick_file(&path, open),
                    PanelAction::SetCategory(c) => {
                        self.file_category = c;
                        self.reset_scroll = true;
                        self.restart_file_search();
                        self.query_changed_at = Some(Instant::now() - EVERYTHING_DEBOUNCE);
                    }
                    PanelAction::SortFiles(col) => {
                        if col == self.file_sort {
                            self.file_sort_desc = !self.file_sort_desc;
                        } else {
                            self.file_sort = col;
                            self.file_sort_desc = col.default_desc();
                        }
                        self.reset_scroll = true;
                    }
                    PanelAction::None => {}
                }
            }
        });
    }
}

fn apply_theme(ctx: &egui::Context, t: &Theme) {
    let mut visuals = if t.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    visuals.window_corner_radius = egui::CornerRadius::same(12);
    visuals.panel_fill = t.bg;
    visuals.override_text_color = Some(t.text);
    visuals.selection.bg_fill = t.accent;
    ctx.set_visuals(visuals);
}

fn main_hwnd_from(cc: &eframe::CreationContext<'_>) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match cc.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a.starts_with("--")) {
        std::process::exit(diag::run(&args));
    }
    if !win32::single_instance::acquire() {
        return Ok(());
    }
    crate::ui::updater::cleanup_old_exe();
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([320.0, 480.0])
            .with_decorations(false)
            .with_always_on_top()
            .with_transparent(true)
            .with_taskbar(false)
            .with_active(false)
            .with_visible(false)
            // eframe shows the window after its first frame; keep that flash off-screen.
            .with_position([-32000.0, -32000.0]),
        ..Default::default()
    };

    eframe::run_native(
        "PathSnap",
        native_options,
        Box::new(|cc| Ok(Box::new(PathSnapApp::new(cc)))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decides_what_to_search_and_what_to_hide() {
        assert!(is_searchable("invoices"));
        assert!(!is_searchable("a"));
        assert!(!is_searchable(r"C:\Users"));
        assert!(!is_searchable("*.pdf"));
        assert!(is_noise_folder(r"D:\proj\node_modules\.pnpm\x"));
        assert!(is_noise_folder(r"D:\proj\node_modules"));
        assert!(is_noise_folder(r"D:\VSCode\PathSnap\target\debug\build\pathsnap"));
        assert!(!is_noise_folder(r"D:\VSCode\PathSnap"));
        assert!(is_noise_file(r"C:\Users\me\AppData\Local\Temp\x\plan.pdf"));
        assert!(!is_noise_file(r"O:\Design\Jobs\plan.pdf"));
    }

    #[test]
    fn ranks_exact_shallow_user_folders_first() {
        let hits = vec![
            r"C:\Users\me\AppData\Local\x\Lib\site-packages\openai\cli\_tools".to_string(),
            r"G:\My Drive\Drawing Tools - The Basics".to_string(),
            r"C:\Tools".to_string(),
            r"D:\proj\node_modules\tools".to_string(),
            r"D:\Work\Tools\Old".to_string(),
            r"D:\Work\toolsets".to_string(),
        ];
        let ranked = rank_folder_matches("tools", hits);
        assert_eq!(ranked[0], r"C:\Tools");
        assert_eq!(ranked[1], r"D:\Work\toolsets");
        assert!(ranked.last().unwrap().contains("site-packages"));
        assert!(!ranked.iter().any(|p| p.contains("node_modules")));
    }
}
