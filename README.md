# PathSnap

A small Windows companion for **Open / Save dialogs**. When a file dialog appears, PathSnap docks a clean folder panel beside it (right, left or as a strip underneath) so you can jump to the folder you want in one click — and search every file on your PC from the dialog's own **File name** box.

Works with **[File Pilot](https://filepilot.tech)** and **[Everything](https://www.voidtools.com)** out of the box.

## What it does

- **Folder panel beside every file dialog.** Shows the folders open right now in File Pilot and Explorer (active tab first), your pinned folders and recently used folders. Click one and the dialog goes there.
- **Auto-switch.** A new dialog jumps straight to the folder you're working in (the active File Pilot or Explorer tab).
- **Search from the File name box.** Start typing in the dialog's File name field — no extra search bar. PathSnap queries Everything for matching folders instantly.
- **Bottom strip with file search.** In Bottom mode the strip shows a detailed Everything file search on the left (name, folder, size, modified — click a heading to sort) with category filters (Documents, PDF, CAD, Pictures, Audio, Video, Archives, Programs), and matching folders on the right. Click a file to go to its folder and fill in its name; double-click to open it. The strip starts compact and grows when you start typing.
- **Never steals focus.** The panel doesn't take keyboard focus, follows the dialog when you move it, and hides when the dialog loses focus. `Ctrl+Q` shows or hides it.
- Light/dark theme follows Windows. Runs from the tray; single instance.

## Integrations

| App | How PathSnap uses it |
| --- | --- |
| **File Pilot** | Open folders from window titles and the session file (`FPilot-Session.json`), plus File Pilot's recent folders |
| **Everything** | Live folder and file search over Everything's IPC (QUERY2: sizes, dates, newest first) — Everything must be running |
| **Explorer** | Every open window and tab, with the active tab detected on Windows 11 |

Supported dialogs: the modern IFileDialog (Open/Save), legacy `#32770` dialogs and the classic folder browser.

## Build

Requires Rust (stable) on Windows.

```sh
cargo test
cargo build --release
```

The binary is `target/release/pathsnap.exe`. Settings (tray icon → Settings) save automatically to `config.ini` next to the exe; a log is written to `pathsnap.log`.

Diagnostics: `pathsnap.exe --diag`, `--everything <query>`, `--files <query> [Category]`.

## Credits

Dialog navigation logic is adapted from [QuickSwitch](https://github.com/JoyHak/QuickSwitch) (GPL-3.0). PathSnap is likewise licensed under the GNU GPL v3 — see [LICENSE](LICENSE).
