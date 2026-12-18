//! The folder panel docked beside a file dialog: Open / Pinned / Recent folders,
//! plus Everything matches for whatever the user types in the dialog's File name box.

use crate::ui::palette::{filter_items, PaletteItem, PathSource};
use crate::win32::everything::{FileCategory, FileHit};
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};

#[derive(Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub bg: Color32,
    pub border: Color32,
    pub text: Color32,
    pub dim: Color32,
    pub hover: Color32,
    pub accent: Color32,
    pub accent_soft: Color32,
    pub folder: Color32,
    pub folder_tab: Color32,
    pub star: Color32,
}

impl Theme {
    pub fn light() -> Self {
        Self {
            dark: false,
            bg: Color32::from_rgb(250, 250, 252),
            border: Color32::from_rgb(222, 223, 230),
            text: Color32::from_rgb(28, 29, 33),
            dim: Color32::from_rgb(110, 114, 126),
            hover: Color32::from_rgb(236, 238, 244),
            accent: Color32::from_rgb(47, 111, 219),
            accent_soft: Color32::from_rgb(226, 235, 252),
            folder: Color32::from_rgb(240, 190, 70),
            folder_tab: Color32::from_rgb(222, 165, 45),
            star: Color32::from_rgb(232, 168, 20),
        }
    }

    pub fn dark() -> Self {
        Self {
            dark: true,
            bg: Color32::from_rgb(32, 33, 37),
            border: Color32::from_rgb(58, 60, 66),
            text: Color32::from_rgb(236, 236, 240),
            dim: Color32::from_rgb(150, 153, 164),
            hover: Color32::from_rgb(46, 48, 54),
            accent: Color32::from_rgb(96, 150, 240),
            accent_soft: Color32::from_rgb(38, 52, 78),
            folder: Color32::from_rgb(236, 184, 64),
            folder_tab: Color32::from_rgb(206, 155, 40),
            star: Color32::from_rgb(244, 190, 60),
        }
    }

    /// Follows Windows' app theme (Settings > Personalization > Colors).
    pub fn system() -> Self {
        use windows::core::w;
        use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
        let mut value: u32 = 1;
        let mut size = std::mem::size_of::<u32>() as u32;
        let err = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
                w!("AppsUseLightTheme"),
                RRF_RT_REG_DWORD,
                None,
                Some(&mut value as *mut u32 as *mut _),
                Some(&mut size),
            )
        };
        if err.is_ok() && value == 0 {
            Self::dark()
        } else {
            Self::light()
        }
    }
}

#[derive(Default, Clone)]
pub struct PanelSections {
    pub open: Vec<PaletteItem>,
    pub recent: Vec<PaletteItem>,
    pub loaded: bool,
}

pub struct PanelModel<'a> {
    pub theme: Theme,
    pub sections: &'a PanelSections,
    pub pinned: &'a [PaletteItem],
    pub everything: &'a [PaletteItem],
    pub everything_pending: bool,
    pub query: &'a str,
    pub current_folder: Option<&'a str>,
    pub toast: Option<&'a str>,
    /// Wide strip under the dialog: sections become side-by-side columns.
    pub horizontal: bool,
    /// Jump every list back to the top (panel just shown, or search text changed).
    pub reset_scroll: bool,
    /// Detailed file search (bottom strip only).
    pub files: &'a [FileHit],
    pub files_pending: bool,
    pub category: FileCategory,
    pub sort: FileSort,
    pub sort_desc: bool,
    /// Put the keyboard caret in the search box this frame.
    pub focus_search: bool,
}

/// File table column the results are ordered by (click a header to change).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FileSort {
    Name,
    Folder,
    Size,
    Modified,
}

impl FileSort {
    /// Newest / largest first; names and folders A to Z.
    pub fn default_desc(self) -> bool {
        matches!(self, FileSort::Size | FileSort::Modified)
    }
}

pub fn sort_files(files: &mut [FileHit], by: FileSort, desc: bool) {
    fn split(p: &str) -> (String, String) {
        match p.rsplit_once('\\') {
            Some((d, f)) => (d.to_lowercase(), f.to_lowercase()),
            None => (String::new(), p.to_lowercase()),
        }
    }
    files.sort_by(|a, b| {
        let (ad, an) = split(&a.path);
        let (bd, bn) = split(&b.path);
        let ord = match by {
            FileSort::Name => an.cmp(&bn).then(ad.cmp(&bd)),
            FileSort::Folder => ad.cmp(&bd).then(an.cmp(&bn)),
            FileSort::Size => a.size.unwrap_or(0).cmp(&b.size.unwrap_or(0)),
            FileSort::Modified => a.modified.unwrap_or(0).cmp(&b.modified.unwrap_or(0)),
        };
        if desc { ord.reverse() } else { ord }
    });
}

pub enum PanelAction {
    None,
    Navigate(String),
    TogglePin(String),
    OpenSettings,
    /// Go to the file's folder and put its name in File name; `open` also confirms.
    PickFile { path: String, open: bool },
    SetCategory(FileCategory),
    /// The panel's own search box changed.
    SetQuery(String),
    /// Search box clicked: the panel needs the keyboard.
    FocusSearch,
    /// Enter / Escape in the search box: give the keyboard back to the dialog.
    SearchDone,
    SortFiles(FileSort),
}

/// One titled list: a section in the side panel, a column in the bottom strip.
struct Column<'a> {
    title: &'static str,
    items: Vec<&'a PaletteItem>,
    max: usize,
    /// Shown when `items` is empty (bottom strip always shows every column).
    empty: &'static str,
    /// Keep this column in the side panel even when empty (Everything status).
    always: bool,
}

fn build_columns<'a>(m: &'a PanelModel, local: &'a [PaletteItem]) -> Vec<Column<'a>> {
    let query = m.query.trim();
    if query.is_empty() {
        return vec![
            Column { title: "Open", items: m.sections.open.iter().collect(), max: 8, empty: "No Explorer or File Pilot folders open", always: false },
            Column { title: "Pinned", items: m.pinned.iter().collect(), max: 10, empty: "Hover a folder and click ☆ to pin it", always: false },
            Column {
                title: "Recent",
                items: m.sections.recent.iter().collect(),
                max: 12,
                empty: if m.sections.loaded { "No recent folders yet" } else { "Loading…" },
                always: false,
            },
        ];
    }
    // Searching: your own folders first, then everything else on disk.
    let mine = filter_items(local, query);
    let mine_keys: std::collections::HashSet<String> =
        mine.iter().map(|i| i.path.to_ascii_lowercase()).collect();
    let rest: Vec<&PaletteItem> = m
        .everything
        .iter()
        .filter(|i| !mine_keys.contains(&i.path.to_ascii_lowercase()))
        .collect();
    let status = if m.everything_pending {
        "Searching…"
    } else if query.chars().count() < 2 {
        "Keep typing to search all folders"
    } else {
        "No other folders match"
    };
    vec![
        Column { title: "Your folders", items: mine, max: 6, empty: "None of your folders match", always: false },
        Column { title: "Everything", items: rest, max: 15, empty: status, always: true },
    ]
}

pub fn render(ui: &mut egui::Ui, m: &PanelModel) -> PanelAction {
    let t = m.theme;
    let mut action = PanelAction::None;
    let hint = if m.horizontal {
        "Esc returns to the dialog · Ctrl+Q hides"
    } else {
        "Search above · Esc returns to the dialog · Ctrl+Q hides"
    };

    // Header: our own search box (the dialog's File name box is left alone, so
    // typing a name to save never triggers a search), settings on the right.
    ui.horizontal(|ui| {
        // Logo, centred on the 30 px search field.
        let (cell, _) = ui.allocate_exact_size(Vec2::new(18.0, 30.0), Sense::hover());
        let r = Rect::from_center_size(cell.center(), Vec2::splat(18.0));
        ui.painter().rect_filled(r, 4.5, t.accent);
        paint_folder(ui.painter(), r.shrink(3.0), Color32::WHITE, Color32::WHITE);
        ui.add_space(4.0);
        let search_w = if m.horizontal {
            (ui.available_width() * 0.42).clamp(240.0, 480.0)
        } else {
            (ui.available_width() - 30.0).max(140.0)
        };
        if let Some(a) = search_field(ui, &t, m, search_w) {
            action = a;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let gear = ui.add(
                egui::Button::new(egui::RichText::new("⚙").size(14.0).color(t.dim)).frame(false),
            );
            if gear.on_hover_text("Settings").clicked() {
                action = PanelAction::OpenSettings;
            }
            if m.horizontal {
                ui.add_space(8.0);
                match m.toast {
                    Some(msg) => ui.label(egui::RichText::new(msg).size(11.5).color(Color32::from_rgb(214, 72, 72))),
                    None => ui.label(egui::RichText::new(hint).size(11.0).color(t.dim)),
                };
            }
        });
    });
    ui.add_space(4.0);

    let mut local: Vec<PaletteItem> = m.sections.open.clone();
    local.extend_from_slice(m.pinned);
    local.extend(m.sections.recent.iter().cloned());
    let mut seen = std::collections::HashSet::new();
    local.retain(|i| seen.insert(i.path.to_ascii_lowercase()));
    let columns = build_columns(m, &local);

    let show_items = |ui: &mut egui::Ui, col: &Column, action: &mut PanelAction| {
        for item in col.items.iter().take(col.max) {
            let current = m.current_folder.is_some_and(|c| c.eq_ignore_ascii_case(&item.path));
            match folder_row(ui, &t, item, current) {
                RowAction::Open => *action = PanelAction::Navigate(item.path.clone()),
                RowAction::Pin => *action = PanelAction::TogglePin(item.path.clone()),
                RowAction::None => {}
            }
        }
    };

    // Folder sections stacked in one scrolling list (side panel, or left of the strip).
    let stacked = |ui: &mut egui::Ui, max_h: f32, salt: &str, action: &mut PanelAction| {
        let mut area = egui::ScrollArea::vertical().id_salt(salt);
        if m.reset_scroll {
            area = area.vertical_scroll_offset(0.0);
        }
        area.auto_shrink([false, false]).max_height(max_h).show(ui, |ui| {
            let mut any = false;
            for col in &columns {
                if col.items.is_empty() && !col.always {
                    continue;
                }
                any = true;
                section_header(ui, &t, col.title);
                if col.items.is_empty() {
                    ui.label(egui::RichText::new(col.empty).size(12.0).color(t.dim));
                }
                show_items(ui, col, action);
                ui.add_space(6.0);
            }
            if !any {
                ui.add_space(24.0);
                ui.vertical_centered(|ui| {
                    let msg = if m.sections.loaded { "No folders yet" } else { "Loading…" };
                    ui.label(egui::RichText::new(msg).size(12.5).color(t.dim));
                });
            }
        });
    };

    if m.horizontal {
        // Bottom strip: detailed file search on the left, folders on the right.
        // Each half gets an explicit top-down layout; inside `horizontal_top` a plain
        // `allocate_ui` would inherit the row layout and put everything side by side.
        let size = ui.available_size();
        let folders_w = (size.x * 0.36).clamp(260.0, 420.0);
        let files_w = (size.x - folders_w - 13.0).max(200.0);
        let column = egui::Layout::top_down(egui::Align::Min);
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(Vec2::new(files_w, size.y), column, |ui| {
                ui.set_width(files_w);
                files_area(ui, m, size.y, &mut action);
            });
            let (sep, _) = ui.allocate_exact_size(Vec2::new(13.0, size.y), Sense::hover());
            ui.painter().vline(sep.center().x, sep.y_range(), Stroke::new(1.0_f32, t.border));
            ui.allocate_ui_with_layout(Vec2::new(folders_w, size.y), column, |ui| {
                ui.set_width(folders_w);
                stacked(ui, size.y, "folders", &mut action);
            });
        });
        return action;
    }

    let footer_h = 26.0 + if m.toast.is_some() { 22.0 } else { 0.0 };
    stacked(ui, (ui.available_height() - footer_h).max(60.0), "side", &mut action);

    // Footer.
    if let Some(msg) = m.toast {
        ui.label(egui::RichText::new(msg).size(11.5).color(Color32::from_rgb(214, 72, 72)));
    }
    ui.add_space(2.0);
    ui.label(egui::RichText::new(hint).size(11.0).color(t.dim));
    action
}

/// Right side of the bottom strip: category chips, then a detail table of files.
fn files_area(ui: &mut egui::Ui, m: &PanelModel, height: f32, action: &mut PanelAction) {
    let t = m.theme;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for cat in FileCategory::ALL {
            let selected = cat == m.category;
            let text = egui::RichText::new(cat.label()).size(11.5).color(if selected { Color32::WHITE } else { t.dim });
            let chip = egui::Button::new(text)
                .fill(if selected { t.accent } else { t.hover })
                .stroke(Stroke::NONE)
                .corner_radius(10.0)
                .min_size(Vec2::new(0.0, 20.0));
            if ui.add(chip).clicked() && !selected {
                *action = PanelAction::SetCategory(cat);
            }
        }
    });
    ui.add_space(4.0);

    let query = m.query.trim();
    if query.chars().count() < 2 {
        ui.add_space(10.0);
        ui.vertical_centered(|ui| {
            ui.label(egui::RichText::new("Type in the search box above to find files with Everything").size(12.5).color(t.dim));
            ui.label(egui::RichText::new("Click to select · double-click to open").size(11.0).color(t.dim));
        });
        return;
    }

    // Column header.
    let cols = FileCols::new(ui.available_width());
    let (hdr, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 18.0), Sense::hover());
    let x0 = hdr.left();
    let size_left = cols.folder_x + cols.folder_w + 6.0;
    let headers = [
        (FileSort::Name, "NAME", x0, x0 + cols.name_x + cols.name_w + 4.0, false),
        (FileSort::Folder, "FOLDER", x0 + cols.folder_x - 4.0, x0 + size_left, false),
        (FileSort::Size, "SIZE", x0 + size_left, x0 + cols.size_right + 6.0, true),
        (FileSort::Modified, "MODIFIED", x0 + cols.date_x - 4.0, hdr.right(), false),
    ];
    for (col, label, left, right, align_right) in headers {
        let cell = Rect::from_x_y_ranges(left..=right.max(left + 1.0), hdr.y_range());
        let resp = ui.interact(cell, ui.scope_id().with(("sort", label)), Sense::click());
        if resp.clicked() {
            *action = PanelAction::SortFiles(col);
        }
        let active = col == m.sort;
        let color = if active || resp.hovered() { t.text } else { t.dim };
        let f = FontId::proportional(10.5);
        let y = hdr.center().y;
        let p = ui.painter();
        let text_rect = if align_right {
            // Arrow sits left of a right-aligned label.
            let r = p.text(Pos2::new(x0 + cols.size_right, y), Align2::RIGHT_CENTER, label, f, color);
            Rect::from_min_max(Pos2::new(r.left() - 12.0, r.top()), Pos2::new(r.left() - 2.0, r.bottom()))
        } else {
            let start = if col == FileSort::Name { x0 + cols.name_x } else { left + 4.0 };
            let r = p.text(Pos2::new(start, y), Align2::LEFT_CENTER, label, f, color);
            Rect::from_min_max(Pos2::new(r.right() + 3.0, r.top()), Pos2::new(r.right() + 13.0, r.bottom()))
        };
        if active {
            let c = text_rect.center();
            let (a, b) = if m.sort_desc { (-2.5, 2.5) } else { (2.5, -2.5) };
            let tri = vec![Pos2::new(c.x - 3.5, c.y + a), Pos2::new(c.x + 3.5, c.y + a), Pos2::new(c.x, c.y + b)];
            p.add(egui::Shape::convex_polygon(tri, color, Stroke::NONE));
        }
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
    }

    let mut area = egui::ScrollArea::vertical().id_salt("files");
    if m.reset_scroll {
        area = area.vertical_scroll_offset(0.0);
    }
    let used = ui.min_rect().height();
    area.auto_shrink([false, false]).max_height((height - used).max(40.0)).show(ui, |ui| {
        if m.files.is_empty() {
            ui.add_space(6.0);
            let msg = if m.files_pending { "Searching…" } else { "No files match" };
            ui.label(egui::RichText::new(msg).size(12.0).color(t.dim));
            return;
        }
        let now = now_unix();
        for hit in m.files {
            if let Some(a) = file_row(ui, &t, &cols, hit, now) {
                *action = a;
            }
        }
    });
}

/// Column positions (x offsets) for the file table, from the available width.
struct FileCols {
    name_x: f32,
    name_w: f32,
    folder_x: f32,
    folder_w: f32,
    size_right: f32,
    date_x: f32,
}

impl FileCols {
    fn new(w: f32) -> Self {
        let date_w = 78.0;
        let size_w = 62.0;
        let name_x = 30.0;
        let flexible = (w - name_x - size_w - date_w - 24.0).max(120.0);
        let name_w = flexible * 0.6;
        let folder_x = name_x + name_w + 10.0;
        let folder_w = flexible * 0.4 - 10.0;
        let size_right = folder_x + folder_w + size_w;
        let date_x = size_right + 14.0;
        Self { name_x, name_w, folder_x, folder_w, size_right, date_x }
    }
}

fn file_row(ui: &mut egui::Ui, t: &Theme, c: &FileCols, hit: &FileHit, now: i64) -> Option<PanelAction> {
    let h = 26.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::click());
    let painter = ui.painter_at(rect);
    if resp.hovered() {
        painter.rect_filled(rect, 5.0, t.hover);
    }
    let y = rect.center().y;
    let (name, folder) = match hit.path.rsplit_once('\\') {
        Some((dir, file)) => (file.to_string(), dir.to_string()),
        None => (hit.path.clone(), String::new()),
    };
    let icon = Rect::from_center_size(Pos2::new(rect.left() + 14.0, y), Vec2::new(12.0, 15.0));
    paint_file(&painter, icon, file_color(&name), t.bg);

    let name_font = FontId::proportional(13.0);
    let small = FontId::proportional(11.5);
    let name_s = elide_balanced(ui, &name, &name_font, c.name_w);
    painter.text(Pos2::new(rect.left() + c.name_x, y), Align2::LEFT_CENTER, name_s, name_font, t.text);
    let folder_s = elide_middle(ui, &pretty_path(&folder), &small, c.folder_w);
    painter.text(Pos2::new(rect.left() + c.folder_x, y), Align2::LEFT_CENTER, folder_s, small.clone(), t.dim);
    if let Some(sz) = hit.size {
        painter.text(Pos2::new(rect.left() + c.size_right, y), Align2::RIGHT_CENTER, human_size(sz), small.clone(), t.dim);
    }
    if let Some(mt) = hit.modified {
        painter.text(Pos2::new(rect.left() + c.date_x, y), Align2::LEFT_CENTER, relative_time(mt, now), small, t.dim);
    }

    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(&hit.path);
    if resp.double_clicked() {
        Some(PanelAction::PickFile { path: hit.path.clone(), open: true })
    } else if resp.clicked() {
        Some(PanelAction::PickFile { path: hit.path.clone(), open: false })
    } else {
        None
    }
}

/// A page with a folded corner, tinted by file type.
fn paint_file(p: &egui::Painter, r: Rect, color: Color32, bg: Color32) {
    p.rect_filled(r, 2.0, color);
    let fold = 4.0;
    let corner = [
        Pos2::new(r.right() - fold, r.top()),
        Pos2::new(r.right(), r.top()),
        Pos2::new(r.right(), r.top() + fold),
    ];
    p.add(egui::Shape::convex_polygon(corner.to_vec(), bg, Stroke::NONE));
}

fn file_color(name: &str) -> Color32 {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "pdf" => Color32::from_rgb(220, 70, 60),
        "dwg" | "dxf" | "dwf" | "rvt" | "rfa" | "rte" | "ifc" | "nwd" | "nwc" | "skp" | "3dm" | "step" | "stp" => {
            Color32::from_rgb(60, 140, 220)
        }
        "doc" | "docx" | "odt" | "rtf" | "txt" | "md" => Color32::from_rgb(70, 110, 200),
        "xls" | "xlsx" | "xlsm" | "csv" | "ods" => Color32::from_rgb(40, 150, 90),
        "ppt" | "pptx" | "odp" => Color32::from_rgb(215, 110, 50),
        "jpg" | "jpeg" | "png" | "gif" | "bmp" | "tif" | "tiff" | "webp" | "heic" | "svg" => Color32::from_rgb(150, 90, 200),
        "zip" | "7z" | "rar" | "tar" | "gz" => Color32::from_rgb(200, 150, 50),
        "mp4" | "mkv" | "mov" | "avi" | "mp3" | "wav" | "flac" | "m4a" => Color32::from_rgb(200, 70, 140),
        _ => Color32::from_rgb(140, 145, 155),
    }
}

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{bytes} B")
    } else if v < 10.0 {
        format!("{v:.1} {}", UNITS[i])
    } else {
        format!("{v:.0} {}", UNITS[i])
    }
}

/// "just now", "5 min ago", "3 h ago", "Yesterday", "4 d ago", then YYYY-MM-DD (UTC).
pub fn relative_time(ts: i64, now: i64) -> String {
    let d = (now - ts).max(0);
    match d {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", d / 60),
        3600..=86_399 => format!("{} h ago", d / 3600),
        86_400..=172_799 => "Yesterday".into(),
        172_800..=604_799 => format!("{} d ago", d / 86_400),
        _ => {
            // Civil date from days since epoch (Howard Hinnant algorithm).
            let z = ts.div_euclid(86_400) + 719_468;
            let era = z.div_euclid(146_097);
            let doe = z - era * 146_097;
            let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
            let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
            let mp = (5 * doy + 2) / 153;
            let day = doy - (153 * mp + 2) / 5 + 1;
            let month = if mp < 10 { mp + 3 } else { mp - 9 };
            let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 };
            format!("{year:04}-{month:02}-{day:02}")
        }
    }
}

/// Rounded search field: magnifier inside, no outline at rest, accent ring while typing,
/// clear button inside on the right.
fn search_field(ui: &mut egui::Ui, t: &Theme, m: &PanelModel, width: f32) -> Option<PanelAction> {
    let id = egui::Id::unique("pathsnap_search");
    let (rect, field) = ui.allocate_exact_size(Vec2::new(width, 30.0), Sense::click());
    let focused = ui.memory(|mem| mem.has_focus(id));
    let hovered = field.hovered() || ui.rect_contains_pointer(rect);
    let fill = if focused {
        t.bg
    } else if t.dark {
        Color32::from_rgb(44, 46, 52)
    } else {
        Color32::from_rgb(238, 240, 245)
    };
    let stroke = if focused {
        Stroke::new(1.5_f32, t.accent)
    } else if hovered {
        Stroke::new(1.0_f32, t.border)
    } else {
        Stroke::NONE
    };
    let p = ui.painter();
    p.rect(rect, 8.0, fill, stroke, StrokeKind::Outside);
    if focused {
        // Soft outer glow, like a focus ring.
        p.rect_stroke(rect.expand(2.0), 10.0, Stroke::new(2.0_f32, t.accent.gamma_multiply(0.25)), StrokeKind::Outside);
    }
    // Magnifier.
    let c = Pos2::new(rect.left() + 15.0, rect.center().y - 1.0);
    let icon = Stroke::new(1.6_f32, if focused { t.accent } else { t.dim });
    p.circle_stroke(c, 5.0, icon);
    p.line_segment([c + Vec2::new(3.7, 3.7), c + Vec2::new(7.5, 7.5)], icon);

    let has_text = !m.query.is_empty();
    let right_pad = if has_text { 28.0 } else { 10.0 };
    let text_rect = Rect::from_min_max(
        Pos2::new(rect.left() + 29.0, rect.top() + 6.0),
        Pos2::new(rect.right() - right_pad, rect.bottom() - 6.0),
    );
    let mut text = m.query.to_string();
    let hint = if m.horizontal { "Search files and folders" } else { "Search folders" };
    let resp = ui.put(
        text_rect,
        egui::TextEdit::singleline(&mut text)
            .id(id)
            .frame(egui::Frame::NONE)
            .hint_text(egui::RichText::new(hint).color(t.dim))
            .text_color(t.text)
            .font(FontId::proportional(13.5))
            .desired_width(text_rect.width()),
    );
    if m.focus_search {
        resp.request_focus();
    }

    let mut out = None;
    if has_text {
        let cr = Rect::from_center_size(Pos2::new(rect.right() - 15.0, rect.center().y), Vec2::splat(18.0));
        let clear = ui.interact(cr, id.with("clear"), Sense::click()).on_hover_text("Clear search");
        let p = ui.painter();
        if clear.hovered() {
            p.circle_filled(cr.center(), 9.0, t.hover);
        }
        let col = if clear.hovered() { t.text } else { t.dim };
        let d = 3.5;
        let cc = cr.center();
        p.line_segment([cc + Vec2::new(-d, -d), cc + Vec2::new(d, d)], Stroke::new(1.4_f32, col));
        p.line_segment([cc + Vec2::new(-d, d), cc + Vec2::new(d, -d)], Stroke::new(1.4_f32, col));
        if clear.clicked() {
            out = Some(PanelAction::SetQuery(String::new()));
        }
    }
    if out.is_none() {
        if resp.changed() {
            out = Some(PanelAction::SetQuery(text));
        } else if resp.clicked() || field.clicked() {
            if field.clicked() {
                ui.memory_mut(|mem| mem.request_focus(id));
            }
            out = Some(PanelAction::FocusSearch);
        } else if resp.lost_focus()
            && ui.input(|i| i.key_pressed(egui::Key::Escape) || i.key_pressed(egui::Key::Enter))
        {
            out = Some(PanelAction::SearchDone);
        }
    }
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
    }
    out
}

fn section_header(ui: &mut egui::Ui, t: &Theme, title: &str) {
    ui.add_space(2.0);
    ui.label(
        egui::RichText::new(title.to_uppercase())
            .size(10.5)
            .strong()
            .extra_letter_spacing(0.8)
            .color(t.dim),
    );
    ui.add_space(2.0);
}

enum RowAction {
    None,
    Open,
    Pin,
}

fn folder_row(ui: &mut egui::Ui, t: &Theme, item: &PaletteItem, current: bool) -> RowAction {
    let h = 40.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::click());
    let star_rect = Rect::from_center_size(Pos2::new(rect.right() - 16.0, rect.center().y), Vec2::splat(24.0));
    let star = ui.interact(star_rect, resp.id.with("pin"), Sense::click());
    let hovered = resp.hovered() || star.hovered();
    let painter = ui.painter_at(rect);

    let fill = if hovered {
        t.hover
    } else if current {
        t.accent_soft
    } else {
        Color32::TRANSPARENT
    };
    painter.rect_filled(rect.shrink2(Vec2::new(0.0, 1.0)), 7.0, fill);
    if current {
        let bar = Rect::from_min_size(Pos2::new(rect.left() + 1.0, rect.top() + 11.0), Vec2::new(3.0, h - 22.0));
        painter.rect_filled(bar, 1.5, t.accent);
    }

    let icon = Rect::from_center_size(Pos2::new(rect.left() + 20.0, rect.center().y), Vec2::new(18.0, 14.0));
    paint_folder(&painter, icon, t.folder, t.folder_tab);

    let text_left = rect.left() + 38.0;
    let text_w = (star_rect.left() - 6.0 - text_left).max(20.0);
    let name_font = FontId::proportional(13.5);
    let path_font = FontId::proportional(11.0);
    let name = elide_end(ui, &item.display_name, &name_font, text_w);
    painter.text(Pos2::new(text_left, rect.center().y - 8.0), Align2::LEFT_CENTER, name, name_font, t.text);
    let sub = format!("{}{}", source_prefix(item.source), pretty_path(&item.path));
    let sub = elide_middle(ui, &sub, &path_font, text_w);
    painter.text(Pos2::new(text_left, rect.center().y + 9.0), Align2::LEFT_CENTER, sub, path_font, t.dim);

    if item.is_favorite || hovered {
        let (glyph, color) = if item.is_favorite { ("★", t.star) } else { ("☆", t.dim) };
        let color = if star.hovered() { t.accent } else { color };
        painter.text(star_rect.center(), Align2::CENTER_CENTER, glyph, FontId::proportional(15.0), color);
    }

    if star.clicked() {
        return RowAction::Pin;
    }
    let tip = if item.is_favorite { "Unpin" } else { "Pin" };
    star.on_hover_text(tip);
    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
        return RowAction::Open;
    }
    RowAction::None
}

fn source_prefix(s: PathSource) -> &'static str {
    match s {
        PathSource::Explorer => "Explorer · ",
        PathSource::FilePilot => "File Pilot · ",
        _ => "",
    }
}

/// `C:\Users\<me>\Documents` → `~\Documents`.
pub fn pretty_path(path: &str) -> String {
    if let Some(home) = std::env::var_os("USERPROFILE") {
        let home = home.to_string_lossy();
        if path.len() >= home.len() && path[..home.len()].eq_ignore_ascii_case(&home) {
            return format!("~{}", &path[home.len()..]);
        }
    }
    path.to_string()
}

fn text_width(ui: &egui::Ui, s: &str, font: &FontId) -> f32 {
    ui.fonts_mut(|f| f.layout_no_wrap(s.to_string(), font.clone(), Color32::WHITE).size().x)
}

fn elide_end(ui: &egui::Ui, s: &str, font: &FontId, max_w: f32) -> String {
    if text_width(ui, s, font) <= max_w {
        return s.to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let cand: String = chars[..mid].iter().collect::<String>() + "…";
        if text_width(ui, &cand, font) <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    chars[..lo].iter().collect::<String>() + "…"
}

/// Keeps the start (drive) and the end (nearest folders) of a long path.
fn elide_middle(ui: &egui::Ui, s: &str, font: &FontId, max_w: f32) -> String {
    if text_width(ui, s, font) <= max_w {
        return s.to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    let head = chars.len().min(6);
    let (mut lo, mut hi) = (0usize, chars.len() - head);
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let cand: String =
            chars[..head].iter().collect::<String>() + "…" + &chars[chars.len() - mid..].iter().collect::<String>();
        if text_width(ui, &cand, font) <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    chars[..head].iter().collect::<String>() + "…" + &chars[chars.len() - lo..].iter().collect::<String>()
}

/// Keeps both ends of a file name (start ~55%, end ~45%), so names that share a
/// long prefix stay distinguishable by their endings (dates, revisions, extension).
fn elide_balanced(ui: &egui::Ui, s: &str, font: &FontId, max_w: f32) -> String {
    if text_width(ui, s, font) <= max_w {
        return s.to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    let build = |keep: usize| -> String {
        let head = (keep * 55 + 50) / 100;
        let tail = keep - head;
        chars[..head].iter().collect::<String>() + "…" + &chars[chars.len() - tail..].iter().collect::<String>()
    };
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        if text_width(ui, &build(mid), font) <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    build(lo)
}

/// A flat folder glyph: back tab plus front body.
pub fn paint_folder(p: &egui::Painter, r: Rect, body: Color32, tab: Color32) {
    let tab_rect = Rect::from_min_size(r.min, Vec2::new(r.width() * 0.45, r.height() * 0.4));
    p.rect_filled(tab_rect, 2.0, tab);
    let body_rect = Rect::from_min_max(Pos2::new(r.left(), r.top() + r.height() * 0.22), r.max);
    p.rect_filled(body_rect, 2.5, body);
    p.rect_stroke(body_rect, 2.5, Stroke::NONE, StrokeKind::Outside);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_files_by_column() {
        let hit = |p: &str, s: u64, m: i64| FileHit { path: p.into(), size: Some(s), modified: Some(m) };
        let mut v = vec![hit(r"C:\b\zeta.pdf", 10, 3), hit(r"C:\a\Alpha.pdf", 30, 1), hit(r"C:\c\mid.pdf", 20, 2)];
        sort_files(&mut v, FileSort::Name, false);
        assert!(v[0].path.ends_with("Alpha.pdf") && v[2].path.ends_with("zeta.pdf"));
        sort_files(&mut v, FileSort::Folder, true);
        assert!(v[0].path.starts_with(r"C:\c"));
        sort_files(&mut v, FileSort::Size, true);
        assert_eq!(v[0].size, Some(30));
        sort_files(&mut v, FileSort::Modified, true);
        assert_eq!(v[0].modified, Some(3));
        assert!(FileSort::Modified.default_desc() && !FileSort::Name.default_desc());
    }

    #[test]
    fn formats_sizes_and_times() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(1536), "1.5 KB");
        assert_eq!(human_size(123_456_789), "118 MB");
        let now = 1_767_225_600; // 2026-01-01
        assert_eq!(relative_time(now - 30, now), "just now");
        assert_eq!(relative_time(now - 600, now), "10 min ago");
        assert_eq!(relative_time(now - 7200, now), "2 h ago");
        assert_eq!(relative_time(now - 90_000, now), "Yesterday");
        assert_eq!(relative_time(now - 3 * 86_400, now), "3 d ago");
        assert_eq!(relative_time(1_700_000_000, now), "2023-11-14");
    }

    #[test]
    fn shortens_home_paths() {
        let home = std::env::var("USERPROFILE").unwrap();
        assert_eq!(pretty_path(&format!(r"{home}\Documents")), r"~\Documents");
        assert_eq!(pretty_path(r"D:\VSCode"), r"D:\VSCode");
    }
}
