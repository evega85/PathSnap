# Installed on Melissa's PC (HP-Envy)

- **What (Edward, 2026-11-27):** `pathsnap.exe` (MD5 ddfb921e…, same build as Edward's 19:25 one) and Edward's `config.ini`
  copied to `C:\Tools\PathSnap` on HP-Envy over SSH. Nothing else from `C:\Tools\PathSnap` (it is also the cargo target
  dir: 575 MB of build files, Edward's `recent.json` and log stay on his PC).
- **Starts:** `PathSnap.lnk` in her Startup folder (same as Edward's); started once in her session via a one-off scheduled task
  (removed after). Tray icon added and pinned visible (`IsPromoted=1` in `HKCU\Control Panel\NotifyIconSettings`).
- **Her PC:** Windows 11 Home, VC++ runtime present, Everything 1.5.0.1424b (same as Edward's), no File Pilot (Explorer only).
  Defender: no detections.
- **Checked:** process running in session 1, log shows `tray: NIM_ADD ok=true`, `monitor: started (foreground hook ok=true)`.
  `--everything Jobs` in her session found `O:\Design\Jobs` (4 results). First tries returned 0 with "IPC window not found":
  her Everything was being restarted at the time (new PIDs 20:03 and ~20:05).
- **Note:** diag output (`--everything`, `--files`) can't be redirected with `cmd >`; capture it through PowerShell instead.
- **Open:** a real Open/Save dialog on her PC not seen yet; updater (`evega85/PathSnap`, check on start) runs there too.
  Copy a new build by hand (scp) until the updater is proven.
