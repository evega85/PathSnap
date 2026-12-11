use crate::config::{serialize_ini, AppConfig, DialogAction, PanelSide, PortableStore};
use crate::startup;
use crate::win32::everything::is_everything_running;
use eframe::egui;

pub struct SettingsViewState {
    pub draft: AppConfig,
    pub startup_enabled: bool,
    pub status_msg: Option<String>,
    /// config.ini text as last saved; any difference from `draft` is saved at once.
    saved: String,
}

impl SettingsViewState {
    pub fn from_config(cfg: &AppConfig) -> Self {
        Self {
            draft: cfg.clone(),
            startup_enabled: startup::is_startup_enabled(),
            status_msg: None,
            saved: serialize_ini(cfg),
        }
    }
}

pub fn render_settings_panel(
    ui: &mut egui::Ui,
    state: &mut SettingsViewState,
    store: &PortableStore,
    on_save: &mut Option<AppConfig>,
    on_close: &mut bool,
) {
    ui.horizontal(|ui| {
        ui.heading("PathSnap Settings");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Close").clicked() {
                *on_close = true;
            }
        });
    });
    ui.separator();

    egui::ScrollArea::vertical().max_height(340.0).show(ui, |ui| {
        ui.strong("General & Dialog Injection");
        ui.checkbox(
            &mut state.draft.auto_switch,
            "Jump every new file dialog to the open Explorer folder (off = stay put)",
        );
        ui.checkbox(
            &mut state.draft.send_enter,
            "Send Enter after setting Edit1 (always enabled for modern IFileDialog)",
        );
        ui.horizontal(|ui| {
            ui.label("Retry attempts:");
            ui.add(egui::DragValue::new(&mut state.draft.select_path_attempts).range(1..=10));
            ui.add_space(12.0);
            ui.label("Max recent paths:");
            ui.add(egui::DragValue::new(&mut state.draft.max_recent).range(1..=100));
        });

        ui.add_space(8.0);
        ui.strong("Hotkey (restart required to rebind)");
        ui.horizontal(|ui| {
            ui.label("Show/hide the folder panel in a dialog:");
            ui.text_edit_singleline(&mut state.draft.dialog_hotkey);
        });

        ui.add_space(8.0);
        ui.strong("Folder panel");
        ui.horizontal(|ui| {
            ui.label("Show beside the dialog on the:");
            ui.radio_value(&mut state.draft.panel_side, PanelSide::Left, "Left");
            ui.radio_value(&mut state.draft.panel_side, PanelSide::Right, "Right");
            ui.radio_value(&mut state.draft.panel_side, PanelSide::Bottom, "Bottom");
        });
        ui.add_space(8.0);
        ui.strong("Folder sources");
        ui.checkbox(&mut state.draft.enable_explorer, "Windows 11 Explorer tabs ([EX] via COM)");
        ui.checkbox(&mut state.draft.enable_file_pilot, "File Pilot ([FP] via FPilot.exe)");
        ui.horizontal(|ui| {
            ui.checkbox(
                &mut state.draft.enable_everything,
                "Everything live folder: search ([EV] via IPC)",
            );
            let ev_ok = is_everything_running();
            let (lbl, col) = if ev_ok {
                ("Running", egui::Color32::from_rgb(100, 210, 130))
            } else {
                ("Not running", egui::Color32::from_rgb(170, 170, 180))
            };
            ui.colored_label(col, format!("({lbl})"));
        });

        ui.add_space(8.0);
        ui.strong("Startup & Portable Config");
        if ui
            .checkbox(&mut state.startup_enabled, "Start with Windows (Startup folder shortcut)")
            .changed()
        {
            match startup::set_startup_enabled(state.startup_enabled) {
                Ok(()) => {
                    state.status_msg = Some(if state.startup_enabled {
                        "Added Startup shortcut.".to_string()
                    } else {
                        "Removed Startup shortcut.".to_string()
                    });
                }
                Err(e) => {
                    state.startup_enabled = startup::is_startup_enabled();
                    state.status_msg = Some(format!("Startup error: {e}"));
                }
            }
        }
        ui.label(format!(
            "Portable config dir: {}",
            store.base_dir.display()
        ));

        ui.add_space(8.0);
        ui.strong("GitHub Updater");
        ui.horizontal(|ui| {
            ui.label("GitHub repo (owner/repo):");
            ui.text_edit_singleline(&mut state.draft.github_repo);
        });
        ui.checkbox(
            &mut state.draft.check_updates_on_start,
            "Check for updates on startup",
        );

        if !state.draft.dialog_rules.is_empty() {
            ui.add_space(8.0);
            ui.strong("Per-Dialog Rules");
            let mut to_remove: Option<String> = None;
            let keys: Vec<String> = state.draft.dialog_rules.keys().cloned().collect();
            for k in keys {
                if let Some(act) = state.draft.dialog_rules.get_mut(&k) {
                    ui.horizontal(|ui| {
                        ui.label(&k);
                        egui::ComboBox::from_id_salt(&k)
                            .selected_text(act.as_str())
                            .show_ui(ui, |ui| {
                                ui.selectable_value(act, DialogAction::Default, "default");
                                ui.selectable_value(act, DialogAction::AutoSwitch, "auto");
                                ui.selectable_value(act, DialogAction::Blacklist, "blacklist");
                            });
                        if ui.button("X").clicked() {
                            to_remove = Some(k.clone());
                        }
                    });
                }
            }
            if let Some(k) = to_remove {
                state.draft.dialog_rules.remove(&k);
            }
        }
    });

    // Changes apply and save immediately: no Save button to forget.
    let now = serialize_ini(&state.draft);
    if now != state.saved {
        match store.save_config(&state.draft) {
            Ok(()) => {
                *on_save = Some(state.draft.clone());
                state.saved = now;
                state.status_msg = Some("Saved".to_string());
            }
            Err(e) => state.status_msg = Some(format!("Could not save config.ini: {e}")),
        }
    }

    ui.separator();
    ui.horizontal(|ui| {
        let msg = state.status_msg.as_deref().unwrap_or("Changes save automatically");
        ui.label(egui::RichText::new(msg).weak());
    });
}
