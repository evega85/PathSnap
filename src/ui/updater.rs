use eframe::egui;
use semver::Version;
use serde::Deserialize;
use std::sync::{Arc, Mutex};

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, Deserialize)]
pub struct GitHubAsset {
    pub name: String,
    pub browser_download_url: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GitHubRelease {
    pub tag_name: String,
    pub html_url: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub assets: Vec<GitHubAsset>,
}

#[derive(Debug, Clone)]
pub enum UpdateStatus {
    Idle,
    Checking,
    UpToDate(String),
    Available {
        latest_version: String,
        release: GitHubRelease,
    },
    /// Downloading and swapping in the new exe; PathSnap restarts when done.
    Installing(String),
    Error(String),
}

#[derive(Clone)]
pub struct UpdaterState {
    pub status: Arc<Mutex<UpdateStatus>>,
}

impl Default for UpdaterState {
    fn default() -> Self {
        Self {
            status: Arc::new(Mutex::new(UpdateStatus::Idle)),
        }
    }
}

impl UpdaterState {
    pub fn check_async(&self, github_repo: String, ctx: Option<egui::Context>) {
        {
            let mut st = self.status.lock().unwrap();
            *st = UpdateStatus::Checking;
        }
        let status_arc = self.status.clone();
        std::thread::spawn(move || {
            let result = fetch_latest_release(&github_repo);
            {
                let mut st = status_arc.lock().unwrap();
                *st = result;
            }
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }
}

impl UpdaterState {
    /// Download `url`, swap it in for the running exe, and restart PathSnap.
    pub fn install_async(&self, tag: String, url: String, ctx: egui::Context) {
        *self.status.lock().unwrap() = UpdateStatus::Installing(tag.clone());
        let status = self.status.clone();
        std::thread::spawn(move || {
            crate::plog!("update: installing {tag} from {url}");
            match install_exe(&url) {
                Ok(exe) => {
                    crate::plog!("update: installed {tag}, restarting");
                    restart(&exe);
                }
                Err(e) => {
                    crate::plog!("update: install failed: {e}");
                    *status.lock().unwrap() = UpdateStatus::Error(format!("Install failed: {e}"));
                }
            }
            ctx.request_repaint();
        });
    }
}

/// Windows lets a running exe be renamed, not overwritten: download next to it,
/// move the running one to `pathsnap.old.exe`, then move the new one into place.
fn install_exe(url: &str) -> Result<std::path::PathBuf, String> {
    use std::io::Read;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = exe.parent().ok_or("no exe folder")?;
    let new = dir.join("pathsnap.new.exe");
    let old = dir.join("pathsnap.old.exe");

    let resp = ureq::get(url)
        .set("User-Agent", &format!("PathSnap/{CURRENT_VERSION}"))
        .call()
        .map_err(|e| format!("download: {e}"))?;
    let mut bytes = Vec::new();
    resp.into_reader()
        .take(100 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("download: {e}"))?;
    if bytes.len() < 512 * 1024 || !bytes.starts_with(b"MZ") {
        return Err(format!("download is not a PathSnap exe ({} bytes)", bytes.len()));
    }
    std::fs::write(&new, &bytes).map_err(|e| format!("can't write {}: {e}", new.display()))?;

    let _ = std::fs::remove_file(&old);
    std::fs::rename(&exe, &old).map_err(|e| format!("can't move the running exe aside: {e}"))?;
    if let Err(e) = std::fs::rename(&new, &exe) {
        let _ = std::fs::rename(&old, &exe);
        return Err(format!("can't put the new exe in place: {e}"));
    }
    Ok(exe)
}

/// Start the new exe once this one has gone (the single-instance lock would
/// otherwise just hand it to us), then exit through the tray so its icon goes too.
fn restart(exe: &std::path::Path) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let cmd = format!("ping -n 3 127.0.0.1 >nul & start \"\" \"{}\"", exe.display());
    let _ = std::process::Command::new("cmd")
        .arg("/C")
        .raw_arg(&cmd)
        .current_dir(exe.parent().unwrap_or(exe))
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
    crate::win32::tray::request_exit();
}

/// Leftover from the previous update; harmless if it is still locked.
pub fn cleanup_old_exe() {
    if let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())) {
        let _ = std::fs::remove_file(dir.join("pathsnap.old.exe"));
        let _ = std::fs::remove_file(dir.join("pathsnap.new.exe"));
    }
}

pub fn fetch_latest_release(github_repo: &str) -> UpdateStatus {
    let repo = github_repo.trim().trim_matches('/');
    if repo.is_empty() || !repo.contains('/') {
        return UpdateStatus::Error("Invalid GitHub repo format (expected owner/repo)".to_string());
    }
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let resp = ureq::get(&url)
        .set("User-Agent", &format!("PathSnap/{CURRENT_VERSION}"))
        .set("Accept", "application/vnd.github+json")
        .call();

    match resp {
        Ok(r) => match r.into_json::<GitHubRelease>() {
            Ok(release) => compare_release_version(CURRENT_VERSION, release),
            Err(e) => UpdateStatus::Error(format!("Failed to parse release JSON: {e}")),
        },
        Err(ureq::Error::Status(404, _)) => {
            UpdateStatus::Error(format!("No published releases found for {repo} (404)"))
        }
        Err(e) => UpdateStatus::Error(format!("Network error: {e}")),
    }
}

pub fn compare_release_version(current: &str, release: GitHubRelease) -> UpdateStatus {
    let clean_latest = release.tag_name.trim().trim_start_matches('v');
    let clean_current = current.trim().trim_start_matches('v');

    match (Version::parse(clean_latest), Version::parse(clean_current)) {
        (Ok(latest_v), Ok(cur_v)) => {
            if latest_v > cur_v {
                UpdateStatus::Available {
                    latest_version: release.tag_name.clone(),
                    release,
                }
            } else {
                UpdateStatus::UpToDate(release.tag_name)
            }
        }
        _ => {
            if clean_latest != clean_current && !clean_latest.is_empty() {
                UpdateStatus::Available {
                    latest_version: release.tag_name.clone(),
                    release,
                }
            } else {
                UpdateStatus::UpToDate(release.tag_name)
            }
        }
    }
}

pub fn render_updater_modal(
    ui: &mut egui::Ui,
    updater: &UpdaterState,
    github_repo: &str,
    on_close: &mut bool,
) {
    ui.horizontal(|ui| {
        ui.heading("GitHub Releases Updater");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Close").clicked() {
                *on_close = true;
            }
        });
    });
    ui.separator();
    ui.label(format!("Current version: v{CURRENT_VERSION}"));
    ui.label(format!("Repository: {github_repo}"));
    ui.add_space(6.0);

    let status_snapshot = updater.status.lock().unwrap().clone();
    match status_snapshot {
        UpdateStatus::Idle => {
            if ui.button("Check for Updates").clicked() {
                updater.check_async(github_repo.to_string(), Some(ui.ctx().clone()));
            }
        }
        UpdateStatus::Checking => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Checking GitHub Releases...");
            });
        }
        UpdateStatus::UpToDate(tag) => {
            ui.colored_label(
                egui::Color32::from_rgb(100, 210, 130),
                format!("You are up to date (latest: {tag})."),
            );
            ui.add_space(4.0);
            if ui.button("Re-check").clicked() {
                updater.check_async(github_repo.to_string(), Some(ui.ctx().clone()));
            }
        }
        UpdateStatus::Available {
            latest_version,
            release,
        } => {
            ui.colored_label(
                egui::Color32::from_rgb(100, 180, 255),
                format!("New version available: {latest_version}"),
            );
            ui.add_space(4.0);
            if !release.body.trim().is_empty() {
                egui::ScrollArea::vertical()
                    .max_height(150.0)
                    .show(ui, |ui| {
                        ui.label(release.body.trim());
                    });
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if let Some(asset) = release.assets.iter().find(|a| a.name.to_ascii_lowercase().ends_with(".exe")) {
                    if ui.button(format!("Install {latest_version} and restart")).clicked() {
                        updater.install_async(
                            latest_version.clone(),
                            asset.browser_download_url.clone(),
                            ui.ctx().clone(),
                        );
                    }
                }
                if ui.button("Open Release Page").clicked() {
                    open_url(&release.html_url);
                }
            });
        }
        UpdateStatus::Installing(tag) => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(format!("Installing {tag}… PathSnap will restart."));
            });
        }
        UpdateStatus::Error(err) => {
            ui.colored_label(egui::Color32::from_rgb(240, 110, 110), err);
            ui.add_space(4.0);
            if ui.button("Retry").clicked() {
                updater.check_async(github_repo.to_string(), Some(ui.ctx().clone()));
            }
        }
    }
}

fn open_url(url: &str) {
    let _ = std::process::Command::new("cmd")
        .args(["/C", "start", "", url])
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_versions_correctly() {
        let rel = GitHubRelease {
            tag_name: "v0.2.0".to_string(),
            html_url: "https://example.com".to_string(),
            body: String::new(),
            assets: vec![],
        };
        assert!(matches!(
            compare_release_version("0.1.0", rel),
            UpdateStatus::Available { .. }
        ));

        let rel_same = GitHubRelease {
            tag_name: "v0.1.0".to_string(),
            html_url: "https://example.com".to_string(),
            body: String::new(),
            assets: vec![],
        };
        assert!(matches!(
            compare_release_version("0.1.0", rel_same),
            UpdateStatus::UpToDate(_)
        ));
    }
}
