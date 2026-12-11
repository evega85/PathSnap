# 2026-12-11 — Auto-Switch off for everyone; v0.2.2

- **Ask (Edward):** dialogs jumped to an open folder by themselves and lost his place.
- **Cause:** `auto_switch=true` in `config.ini` (Melissa's is a copy of Edward's).
- **Change** (`src/config.rs`, `src/ui/settings.rs`):
  - The setting is now saved as `auto_switch_all`. The old `auto_switch` key is ignored, so existing configs turn it off when they update.
  - The Settings checkbox now says plainly what it does.
  - Per-dialog `auto` rules still work.
- **Release:** 0.2.1 → 0.2.2, `pathsnap.exe` attached to the GitHub release.
- **Checks:** 25/25 tests (new assertion: old key is ignored); release build OK.
- **Open:** Edward's and Melissa's running copies switch over only once they update (Check for Updates) or restart.
