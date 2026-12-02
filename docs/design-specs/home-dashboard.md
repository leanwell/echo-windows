# Home Dashboard

Source frame: Figma `wh9RlYmeqqeC4dGsgObDp7` node `1:3` ("Echo Main Dashboard/Home").

## Layout Hierarchy
- Active top nav tab: `Home` (`tab-active-bg` pill `114x68`, `r=34`).
- Viewport contains two stacked horizontal carousel sections (`38px` vertical gap between sections, `33px` horizontal outer padding):
  1. `Your Top Picks` (tracks: blends up to 5 locally most-played tracks with unauthenticated YouTube Music charts/trending picks).
  2. `Your Top Playlist` (playlists from YouTube Music public explore/charts).

## Carousel Section Structure
- Header row:
  - Left: section title (`32px` Bold `#FFFFFF`).
  - Right: `chevron-left` (`40x40`) and `chevron-right` (`40x40`) circle icon buttons (`25px` gap).
- Card strip (`25px` below header):
  - Horizontal row of `240x240` square cards with `38px` horizontal gap.
  - Card surface: `rgba(147, 156, 255, 0.08)` with `1px` border `rgba(255, 255, 255, 0.12)`, cover image filling card, bottom dark gradient scrim for title/artist readability, plus hover Play and Save action buttons.
- Bottom scroll indicator (`26px` below cards):
  - Full-width track (`height: 11px`, `r=20`, `rgba(147, 156, 255, 0.05)`) with proportional active thumb (`rgba(147, 156, 255, 0.42)`).
- Required UI states: Loading skeleton cards, Empty message, and Error banner with Retry button.
