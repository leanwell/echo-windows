# Discover Dashboard

Source frame: Figma `wh9RlYmeqqeC4dGsgObDp7` node `1:160` ("Echo Discover Dashboard").

## Layout Hierarchy
- Active top nav tab: `Discover` (`tab-active-bg` centered on the Discover icon, `114x68`, `r=34`).
- Viewport contains two stacked horizontal carousel sections using the same carousel component geometry as Home:
  1. `Discover Latest` (new albums and singles from YouTube Music public new releases).
  2. `Discover Artist` (featured/chart artists from YouTube Music; clicking an artist opens search/results for that artist).

## Card & Interaction Behavior
- `240x240` cards (`38px` gap), `32px` Bold section titles, `40x40` circle chevron paging controls, and `11px` pill scrollbar track/thumb.
- Clicking a `Discover Latest` item opens its album/playlist track list (`CollectionDetail`) or plays immediately via the hover Play button.
- Required UI states: Loading skeleton cards, Empty message, and Error banner with Retry button.
