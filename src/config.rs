use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Per-dialog behavior override matching QuickSwitch's `[Dialogs]` semantics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DialogAction {
    /// Follow global `auto_switch` setting.
    Default,
    /// Automatically inject the most recent / active path when dialog opens.
    AutoSwitch,
    /// Never show or inject automatically for this dialog.
    Blacklist,
}

impl DialogAction {
    pub fn as_str(self) -> &'static str {
        match self {
            DialogAction::Default => "default",
            DialogAction::AutoSwitch => "auto",
            DialogAction::Blacklist => "blacklist",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" | "1" => DialogAction::AutoSwitch,
            "blacklist" | "-1" => DialogAction::Blacklist,
            _ => DialogAction::Default,
        }
    }
}

/// Where the folder panel docks relative to a file dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum PanelSide {
    #[default]
    Right,
    Left,
    Bottom,
}

impl PanelSide {
    pub fn as_str(self) -> &'static str {
        match self {
            PanelSide::Right => "right",
            PanelSide::Left => "left",
            PanelSide::Bottom => "bottom",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "left" => PanelSide::Left,
            "bottom" => PanelSide::Bottom,
            _ => PanelSide::Right,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub auto_switch: bool,
    pub send_enter: bool,
    pub select_path_attempts: u32,
    pub max_recent: usize,
    pub dialog_hotkey: String,
    pub global_hotkey: String,
    pub enable_explorer: bool,
    pub enable_file_pilot: bool,
    pub enable_everything: bool,
    pub github_repo: String,
    pub check_updates_on_start: bool,
    pub dialog_rules: BTreeMap<String, DialogAction>,
    /// Where the folder panel docks: right, left or below file dialogs.
    pub panel_side: PanelSide,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            auto_switch: false,
            send_enter: true,
            select_path_attempts: 3,
            max_recent: 15,
            dialog_hotkey: "Ctrl+Q".to_string(),
            global_hotkey: "Ctrl+Shift+Space".to_string(),
            enable_explorer: true,
            enable_file_pilot: true,
            enable_everything: true,
            github_repo: "evega85/PathSnap".to_string(),
            check_updates_on_start: true,
            dialog_rules: BTreeMap::new(),
            panel_side: PanelSide::Right,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FavoriteEntry {
    pub path: String,
    pub label: Option<String>,
}

/// Portable storage manager keeping all config files next to `PathSnap.exe`.
#[derive(Debug, Clone)]
pub struct PortableStore {
    pub base_dir: PathBuf,
}

impl PortableStore {
    pub fn new_portable() -> Self {
        let base_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("."));
        Self { base_dir }
    }

    pub fn from_dir(dir: PathBuf) -> Self {
        Self { base_dir: dir }
    }

    pub fn config_path(&self) -> PathBuf {
        self.base_dir.join("config.ini")
    }

    pub fn favorites_path(&self) -> PathBuf {
        self.base_dir.join("favorites.json")
    }

    pub fn recent_path(&self) -> PathBuf {
        self.base_dir.join("recent.json")
    }

    pub fn load_config(&self) -> AppConfig {
        let path = self.config_path();
        match fs::read_to_string(&path) {
            Ok(content) => parse_ini(&content),
            Err(_) => {
                let cfg = AppConfig::default();
                let _ = self.save_config(&cfg);
                cfg
            }
        }
    }

    pub fn save_config(&self, cfg: &AppConfig) -> std::io::Result<()> {
        let content = serialize_ini(cfg);
        fs::write(self.config_path(), content)
    }

    pub fn load_favorites(&self) -> Vec<FavoriteEntry> {
        let path = self.favorites_path();
        let Ok(content) = fs::read_to_string(&path) else {
            return Vec::new();
        };
        serde_json::from_str(&content).unwrap_or_default()
    }

    pub fn save_favorites(&self, favs: &[FavoriteEntry]) -> std::io::Result<()> {
        let json = serde_json::to_string_pretty(favs).unwrap_or_else(|_| "[]".to_string());
        fs::write(self.favorites_path(), json)
    }

    pub fn load_recent(&self) -> Vec<String> {
        let path = self.recent_path();
        let Ok(content) = fs::read_to_string(&path) else {
            return Vec::new();
        };
        serde_json::from_str(&content).unwrap_or_default()
    }

    pub fn save_recent(&self, recent: &[String]) -> std::io::Result<()> {
        let json = serde_json::to_string_pretty(recent).unwrap_or_else(|_| "[]".to_string());
        fs::write(self.recent_path(), json)
    }

    pub fn push_recent(&self, path: &str, max_recent: usize) -> Vec<String> {
        let normalized = normalize_path_str(path);
        let mut recent = self.load_recent();
        recent.retain(|p| !p.eq_ignore_ascii_case(&normalized));
        recent.insert(0, normalized);
        recent.truncate(max_recent.max(1));
        let _ = self.save_recent(&recent);
        recent
    }
}

pub fn normalize_path_str(path: &str) -> String {
    let trimmed = path.trim().trim_matches('"');
    let p = Path::new(trimmed);
    let s = p.to_string_lossy().to_string();
    if s.len() > 3 && (s.ends_with('\\') || s.ends_with('/')) {
        s.trim_end_matches(['\\', '/']).to_string()
    } else {
        s
    }
}

pub fn parse_ini(input: &str) -> AppConfig {
    let mut cfg = AppConfig::default();
    let mut section = String::new();

    for raw_line in input.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_ascii_lowercase();
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();

        match section.as_str() {
            "general" => match key.to_ascii_lowercase().as_str() {
                // Old `auto_switch` key is ignored on purpose: v0.2.2 turned it off for
                // everyone because jumping dialogs lost people's place.
                "auto_switch_all" => cfg.auto_switch = parse_bool(val, cfg.auto_switch),
                "send_enter" => cfg.send_enter = parse_bool(val, cfg.send_enter),
                "select_path_attempts" => {
                    if let Ok(n) = val.parse::<u32>() {
                        cfg.select_path_attempts = n.clamp(1, 10);
                    }
                }
                "max_recent" => {
                    if let Ok(n) = val.parse::<usize>() {
                        cfg.max_recent = n.clamp(1, 100);
                    }
                }
                _ => {}
            },
            "hotkeys" => match key.to_ascii_lowercase().as_str() {
                "dialog_hotkey" => {
                    if !val.is_empty() {
                        cfg.dialog_hotkey = val.to_string();
                    }
                }
                "global_hotkey" => {
                    if !val.is_empty() {
                        cfg.global_hotkey = val.to_string();
                    }
                }
                _ => {}
            },
            "providers" => match key.to_ascii_lowercase().as_str() {
                "enable_explorer" => cfg.enable_explorer = parse_bool(val, cfg.enable_explorer),
                "enable_file_pilot" => {
                    cfg.enable_file_pilot = parse_bool(val, cfg.enable_file_pilot)
                }
                "enable_everything" => {
                    cfg.enable_everything = parse_bool(val, cfg.enable_everything)
                }
                _ => {}
            },
            "updater" => match key.to_ascii_lowercase().as_str() {
                "github_repo" => {
                    if !val.is_empty() {
                        cfg.github_repo = val.to_string();
                    }
                }
                "check_updates_on_start" => {
                    cfg.check_updates_on_start = parse_bool(val, cfg.check_updates_on_start)
                }
                _ => {}
            },
            "panel" => {
                if key.eq_ignore_ascii_case("side") {
                    cfg.panel_side = PanelSide::from_str(val);
                }
            }
            "dialogs" => {
                if !key.is_empty() {
                    cfg.dialog_rules
                        .insert(key.to_string(), DialogAction::from_str(val));
                }
            }
            _ => {}
        }
    }

    cfg
}

pub fn serialize_ini(cfg: &AppConfig) -> String {
    let mut out = String::new();
    out.push_str("; PathSnap Portable Configuration\r\n\r\n");
    out.push_str("[General]\r\n");
    out.push_str(&format!("auto_switch_all={}\r\n", cfg.auto_switch));
    out.push_str(&format!("send_enter={}\r\n", cfg.send_enter));
    out.push_str(&format!(
        "select_path_attempts={}\r\n",
        cfg.select_path_attempts
    ));
    out.push_str(&format!("max_recent={}\r\n\r\n", cfg.max_recent));

    out.push_str("[Hotkeys]\r\n");
    out.push_str(&format!("dialog_hotkey={}\r\n", cfg.dialog_hotkey));
    out.push_str(&format!("global_hotkey={}\r\n\r\n", cfg.global_hotkey));

    out.push_str("[Providers]\r\n");
    out.push_str(&format!("enable_explorer={}\r\n", cfg.enable_explorer));
    out.push_str(&format!("enable_file_pilot={}\r\n", cfg.enable_file_pilot));
    out.push_str(&format!("enable_everything={}\r\n\r\n", cfg.enable_everything));

    out.push_str("[Updater]\r\n");
    out.push_str(&format!("github_repo={}\r\n", cfg.github_repo));
    out.push_str(&format!(
        "check_updates_on_start={}\r\n\r\n",
        cfg.check_updates_on_start
    ));

    out.push_str("[Panel]\r\n");
    out.push_str(&format!(
        "side={}\r\n\r\n",
        cfg.panel_side.as_str()
    ));

    out.push_str("[Dialogs]\r\n");
    for (k, v) in &cfg.dialog_rules {
        out.push_str(&format!("{k}={}\r\n", v.as_str()));
    }

    out
}

fn parse_bool(val: &str, default: bool) -> bool {
    match val.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => true,
        "false" | "0" | "no" | "off" => false,
        _ => default,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ini_roundtrip_preserves_settings_and_dialogs() {
        let mut cfg = AppConfig::default();
        cfg.auto_switch = true;
        cfg.panel_side = PanelSide::Bottom;
        cfg.dialog_hotkey = "Ctrl+Shift+Q".to_string();
        cfg.dialog_rules
            .insert("notepad.exe___Open".to_string(), DialogAction::AutoSwitch);
        cfg.dialog_rules
            .insert("code.exe___Save As".to_string(), DialogAction::Blacklist);

        let text = serialize_ini(&cfg);
        let parsed = parse_ini(&text);

        assert!(parsed.auto_switch);
        assert!(!parse_ini("[General]\nauto_switch=true\n").auto_switch);
        assert_eq!(parsed.panel_side, PanelSide::Bottom);
        assert_eq!(parse_ini("[Panel]\nside=left\n").panel_side, PanelSide::Left);
        assert_eq!(parse_ini("[Panel]\nside=nonsense\n").panel_side, PanelSide::Right);
        assert_eq!(AppConfig::default().panel_side, PanelSide::Right);
        assert_eq!(parsed.dialog_hotkey, "Ctrl+Shift+Q");
        assert_eq!(
            parsed.dialog_rules.get("notepad.exe___Open"),
            Some(&DialogAction::AutoSwitch)
        );
        assert_eq!(
            parsed.dialog_rules.get("code.exe___Save As"),
            Some(&DialogAction::Blacklist)
        );
    }

    #[test]
    fn normalize_path_trims_trailing_slash_except_drive_root() {
        assert_eq!(normalize_path_str(r"C:\Users\Test\"), r"C:\Users\Test");
        assert_eq!(normalize_path_str(r"C:\"), r"C:\");
    }
}
