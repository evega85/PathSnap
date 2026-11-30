# 2026-11-29 — Panel gets its own search box (File name box no longer searches)

- **Problem (Edward):** typing a file name to save kicked off a search, because the panel read the dialog's File name box.
- **Decision (Edward):** a separate search bar where the "PathSnap" title was.
- **Changes:**
  - `src/win32/tray.rs`: removed File name polling and `AppEvent::DialogQuery`. The dialog's File name box is never read for search now.
  - `src/ui/panel.rs`: header is a search box (`pathsnap_search`) with a × clear button. Actions `SetQuery`, `FocusSearch`, `SearchDone`. Hints updated.
  - `src/win32/window.rs`: `focus_panel` clears only `WS_EX_NOACTIVATE` and brings the panel to the front, so typing works. `return_focus` / `restore_noactivate` put back click-through.
  - `src/main.rs`: clicking the box takes the keyboard. Esc/Enter, picking a folder or file, or clicking back into the dialog hands it back.
- **Checks:** 25/25 tests. Live in a PowerShell Save dialog (bottom strip):
  - Typing "Hello report" in File name did not search.
  - Clicking the box made PathSnap the foreground window, and typing "Tools" showed files and folders.
  - Esc made Save As the foreground window again.
  - Installed to `C:\Tools\PathSnap`.
- **Open:**
  - No hotkey to jump into the box; it needs a click.
  - No arrow keys or Enter to pick a result.
  - Side-panel layout not seen on screen (only the bottom strip).
  - Melissa's PC still has the old build.
