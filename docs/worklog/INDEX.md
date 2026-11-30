# PathSnap Worklog Index

| Date | Entry | Summary | Open |
| 2026-11-29 | [2026-11-29-own-search-box.md](2026-11-29-own-search-box.md) | Panel has its own search box in the header; the dialog's File name box no longer triggers search; clicking the box takes the keyboard and Esc/picks hand it back | No hotkey or arrow-key picking; side layout not seen; Melissa still on old build |
| --- | --- | --- | --- |
| 2026-11-27 | [2026-11-27-melissa-install.md](2026-11-27-melissa-install.md) | Installed on Melissa's PC: exe + Edward's config.ini in `C:\Tools\PathSnap`, Startup shortcut, tray pinned; running; Everything search from her session finds `O:\Design\Jobs` | Real Open/Save dialog on her PC not seen; updater not proven there (copy new builds by hand) |
| 2026-11-27 | [2026-11-27-dialog-panel.md](2026-11-27-dialog-panel.md) | Replaced the search palette with a non-focus-stealing folder panel docked to file dialogs; Everything search via the dialog's File name box; recent folders remembered per dialog | Try in Revit/AutoCAD/ONLYOFFICE/AyuGram; file click/double-click and header sort not verified live; no keyboard nav in panel; elevated dialogs unsupported |
| 2026-11-27 | [2026-11-27-live-fixes.md](2026-11-27-live-fixes.md) | Fixed palette never showing, dialogs submitting, wrong Explorer tab, AutoSwitch re-firing, File Pilot and Everything not returning paths; added `pathsnap.log` and `--diag` | Test in Revit/AutoCAD/ONLYOFFICE/Helium and elevated dialogs; FOS_PICKFOLDERS dialogs; `github_repo` default points at JoyHak |
| 2026-11-27 | [2026-11-27-initial-build.md](2026-11-27-initial-build.md) | Initial Rust/egui/Win32 implementation adapting QuickSwitch COM & #32770 logic | Live smoke-test with File Pilot & Everything IPC on target machine |
