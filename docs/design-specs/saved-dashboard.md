# Saved Dashboard

Source frame: Figma `wh9RlYmeqqeC4dGsgObDp7` node `1:235` ("Echo Saved Dashboard").

## Layout Hierarchy
- Active top nav tab: `Saved` (`tab-active-bg` centered on the Saved icon, `114x68`, `r=34`).
- Viewport contains two stacked horizontal carousel sections backed by local SQLite (`echo.db`):
  1. `Saved Songs` (tracks bookmarked by the user via card hover Save button, track row Save button, or playback bar Save toggle).
  2. `Saved Albums` (albums/playlists bookmarked by the user).

## Card & Interaction Behavior
- `240x240` cards (`38px` gap), `32px` Bold section titles, `40x40` circle chevron paging controls, and `11px` pill scrollbar track/thumb.
- Clicking a Saved Song starts playback immediately with surrounding saved songs queued.
- Clicking a Saved Album opens `CollectionDetail` to inspect and play its tracks, or hover Play starts the collection.
- Required UI states: Empty state explaining how to save songs/albums from Home, Discover, or Search.
