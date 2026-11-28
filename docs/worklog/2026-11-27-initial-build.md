# 2026-11-27 — Initial PathSnap Build

- **What changed**:
  - Cloned `_ref/QuickSwitch` and adapted its Windows 11 Explorer COM tab enumeration (`IShellWindows` + `IShellBrowser` / `LocationURL` + active-tab-first Z-order) and `#32770` / `IFileDialog` control-bitmask detection & safe `Edit1` injection (filename preservation, `SysTreeView32` + `120ms` first-open guard) into Rust (`src/win32/explorer.rs`, `src/win32/dialogs.rs`).
  - Built portable config (`config.ini`, `favorites.json`, `recent.json` next to `PathSnap.exe`) and Startup folder `.lnk` shortcut (`IShellLinkW` in `src/startup.rs`).
  - Added File Pilot (`FPilot.exe` window titles + `%AppData%\Voidstar\File Pilot\` session scan, `[FP]`) and live Everything IPC (`WM_COPYDATA` `folder:` query at 2+ chars, `[EV]`).
  - Built Listary-style `egui`/`eframe` floating palette, Settings panel, GitHub Releases updater modal, and Win32 tray + hotkey monitor (`src/ui/`, `src/win32/tray.rs`).
- **Decisions**:
  - Chose Rust + `eframe`/`egui` + `windows` crate (user-approved; `.NET SDK` not installed, `cargo 1.100.0` available).
- **Verification**:
  - `cargo test`: 10/10 unit tests passed.
  - `cargo build --release`: compiled `target\release\pathsnap.exe`.
- **Open**:
  - Live interactive test with `FPilot.exe` and `Everything.exe` running.
