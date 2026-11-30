# 2026-11-30 — Modern search field

- **Ask (Edward):** the search bar looked dated.
- **Change (`src/ui/panel.rs` `search_field`):**
  - A 30 px rounded field (8 px corners) with a painted magnifier inside and a slightly lighter fill.
  - No outline at rest, a thin border on hover, and an accent outline with a soft glow while typing.
  - The × clear button is painted inside on the right.
  - Clicking anywhere in the field focuses it.
  - The logo stays to the left of the field (Edward: keep it), centred on it.
- **Checks:** 25/25 tests. Live in a Save dialog (bottom strip), cropped screenshots at rest, while typing "Tools" (accent outline, ×) and after Esc (focus back on Save As). Installed on Edward's PC only.
- **Shipped (Edward):** v0.2.1 published (https://github.com/evega85/PathSnap/releases/tag/v0.2.1). Pushed to Melissa's PC over SSH: running 0.2.1 in session 1, tray icon added, old exe cleaned up. Edward's PC on 0.2.1.
- **Open:** light theme and side panel not seen on screen.
