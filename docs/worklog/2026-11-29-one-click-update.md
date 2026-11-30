# 2026-11-29 — One-click updates; v0.2.0 released

- **Ask (Edward):** update Melissa's PC with Check for Updates instead of copying by hand.
- **Changes** (`src/ui/updater.rs`, `src/win32/tray.rs`, `src/main.rs`):
  - "Install vX and restart" downloads the release's `.exe`. It checks the file starts with `MZ` and is over 512 KB.
  - It moves the running exe to `pathsnap.old.exe`, puts the new one in place, and puts the old one back if that fails.
  - It starts the new exe about 2 s later (`cmd ping & start`, so the single-instance lock is free), then exits through the tray window (`tray::request_exit`) so the tray icon goes too.
  - At startup PathSnap deletes the leftover `pathsnap.old.exe` and `pathsnap.new.exe`.
- **Release:** version 0.1.0 → 0.2.0; pushed; https://github.com/evega85/PathSnap/releases/tag/v0.2.0 with `pathsnap.exe`.
- **Checks:** 25/25 tests. Live test with a copy built as 0.1.9 in a scratch folder:
  - The updater showed v0.2.0. Clicking Install downloaded it in about 3 s, exited, and restarted as 0.2.0.
  - The old exe was cleaned up.
  - Edward's `C:\Tools\PathSnap` is on 0.2.0.
- **Melissa's PC (Edward asked):** 0.2.0 pushed over SSH. Copied the exe in as `pathsnap.new.exe`, stopped PathSnap and swapped the files. Restarted it in her session with a one-off scheduled task, then removed the task.
  - Log shows `PathSnap 0.2.0`, `NIM_ADD ok=true` and the monitor started, in session 1.
  - The old exe was cleaned up.
  - From now on she can update with one click.
- **Open:**
  - Each future release needs a version bump and a `pathsnap.exe` asset.
