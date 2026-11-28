# 2026-11-27 — Docked folder panel for file dialogs (replaces the search palette)

- **Decision (Edward):** PathSnap is for file dialogs only. When an Open/Save dialog appears, show a clean, Listary-style folder list beside it. No separate search bar: searching happens in the dialog's own File name box, using Everything.
- **Removed:** the hotkey palette with its search bar, the global Ctrl+Shift+Space / Explorer mode, and "Open Palette" in the tray. Ctrl+Q now shows or hides the panel. A second launch opens Settings in the running copy (single-instance mutex).
- **How the panel works** (`src/win32/tray.rs`, `src/win32/window.rs`):
  - An `EVENT_SYSTEM_FOREGROUND` WinEvent hook plus a 150 ms poll shows the panel docked right of the dialog's DWM frame. It docks left, or overlays the inside edge, if there isn't room (`compute_dock`).
  - A per-dialog `EVENT_OBJECT_LOCATIONCHANGE` hook makes it follow the dialog. It hides when anything else comes to the front.
  - It uses `WS_EX_NOACTIVATE`, so clicks never take focus from the dialog. Settings and Updater clear that style and are flagged as modal.
- **UI** (`src/ui/panel.rs`): follows the Windows light/dark setting, with painted folder icons, name plus a dimmed path (`~` for the profile folder), a current-folder highlight and a pin star on hover. Sections are Open (Explorer tabs, File Pilot), Pinned and Recent.
- **Search:** File name box text (2+ characters, not a path) is sent to Everything with `folder:` after 150 ms. `rank_folder_matches` orders results: exact name, then name starts with, then contains; shallower paths first; AppData/system/package folders pushed down; node_modules/.git/target dropped. The user's own matching folders are listed first.
- **Recent:**
  - The folder each dialog ends in (remembered on close), plus folders picked in the panel (`recent.json`).
  - Windows Recent (`src/win32/recent.rs`); empty on Edward's PC because `Start_TrackDocs=0`. Deliberately *not* worked around via jump lists.
  - File Pilot's Recents.
- **Checks:** `cargo test` passed 20/20. Live with PowerShell Open/Save dialogs:
  - The panel docked beside the dialog and the dialog kept focus.
  - The search showed `C:\Tools` under "Your folders".
  - A real mouse click navigated the dialog, and the dialog put the original filename back.
  - The panel hid on focus change and came back on refocus.
  - On close the folder was saved to recent.json.

  Release build installed to `C:\Tools\PathSnap` and running.
- **Open:**
  - Not tried in Revit/AutoCAD/ONLYOFFICE/AyuGram.
  - No keyboard navigation in the panel; by design it never takes focus.
  - Dialogs from elevated apps can't be navigated (UIPI).
- **Follow-up (Edward):** added a "Folder panel side" setting (Left/Right, default Right). Stored as `[Panel] side=left|right` in config.ini (`panel_left`). If the chosen side has no room, the panel goes to the other side, then inside the dialog's edge (`compute_dock`, tests added). Checked live: left docking follows the dialog when moved, and the setting shows in Settings. Takes effect on the next panel show, with no restart.
- **Fix (Edward: "Left didn't work"):** Settings only saved on "Save Settings", and Edward had closed it without that, so `side=left` never reached config.ini. Settings now save on every change ("Changes save automatically") and the Save button is gone. Checked live on the installed build: clicked Left, then Close; config.ini had `side=left` and the next dialog docked on its left.
- **Bottom option (Edward):** `[Panel] side=right|left|bottom` (`PanelSide`). Bottom = a strip the width of the dialog (min 640 DIP), 236 DIP tall, placed below the dialog, else above it, else inside its bottom edge (`compute_dock_bottom`, tests). In the strip the sections are side-by-side columns (Open | Pinned | Recent; while searching: Your folders | Everything), each scrolling on its own; the hint moves into the header. Lists now scroll back to the top whenever the panel appears or the search text changes. Checked live once (strip docked under a Save dialog, columns rendered); further live tests stopped because Edward was using the PC. 21/21 tests.
- **Bottom strip file search (Edward):** in Bottom mode the strip is folders on the left (Open/Pinned/Recent, or matching folders while typing) and an Everything file search on the right: category chips (All, Documents, PDF, CAD, Pictures, Audio, Video, Archives, Programs) and a table (name, folder, size, modified). Uses Everything IPC QUERY2 (`query_everything_files_detailed`, sorted newest-modified first, size and date in the reply; falls back to the plain query). Live: 300 hits in 48 ms. AppData and build junk filtered out (`is_noise_file`). Click = go to folder and fill File name; double-click = full path + OK (`pick_file_in_dialog`). Strip is 300x760+ DIP. 24/24 tests. **Not yet seen on screen**: the visual check was skipped because Edward was using the PC, so the layout needs his eyes.
- **Fix (Edward screenshot: files not shown, sides wrong):** each half of the strip used `allocate_ui` inside `horizontal_top` and inherited the row layout, so headers and rows went side by side and the file table was pushed off screen. Everything had returned 300 files. Now `allocate_ui_with_layout(top_down)`. Sides swapped to what Edward asked: files left, folders right. File names get 60% of the table width and are shortened in the middle (`elide_balanced`), keeping their endings. Screenshot checked: files table plus categories on the left, Everything folders on the right, a test search found the expected PDFs. The click and double-click picking still need checking with Edward.

**Follow-up (sort + compact strip):** File table headers (Name/Folder/Size/Modified) are clickable to sort; click again flips direction (arrow shows which). Default Modified newest first; sorts the 60 results already fetched, not a new Everything query. Bottom strip opens at 150 DIP and grows to 300 once File name has 2+ characters (`window::set_bottom_expanded`, reset on hide). Checked: 25 tests pass; screenshots show 188 px compact → 375 px when "edward" typed. Header click not yet verified live (Edward was using the PC).
