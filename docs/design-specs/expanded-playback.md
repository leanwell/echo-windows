# Expanded Playback (Up Next & Lyrics)

Source frames: Figma `wh9RlYmeqqeC4dGsgObDp7` node `1:310` ("Echo Expanded Playback - Upnext Tab") and node `1:435` ("Echo Expanded Playback - Lyrics Tab").

## Shared Split Layout
- Replaces the dashboard viewport between the `100px` top nav and `100px` bottom playback bar.
- Backdrop: slowly rotating low-luminance GPU `linear_gradient` built from the active cover's extracted `AmbientPalette` behind a dark scrim (`rgba(16, 13, 30, 0.62)`). Rotation pauses automatically when the window is unfocused or off the Expanded route.
- Left column:
  - `500x500` rounded (`16px`) active album cover (`rgba(147, 156, 255, 0.08)` placeholder if artwork unavailable), centered vertically with track title/artist/save actions accessible below or in playback bar.
- Right column (`~552px` width):
  - Tab header row: `UP NEXT` and `LYRICS` (`24px` Bold when active, `24px` SemiBold when inactive, `#FFFFFF`), divided from content by a `1px` full-column break line and a thicker active underline bar under the selected tab.

## UP NEXT Tab (`1:310`)
- Vertical scrollable list of queue rows (`10px` vertical gap between rows):
  - Row height `70px`, background `rgba(147, 156, 255, 0.08)` (brighter tint for the currently playing row, hover `rgba(147, 156, 255, 0.16)`).
  - Left: `50x50` cover (`13px` left inset, `10px` top/bottom inset).
  - Middle: `Upnext Song Title` (`18px` SemiBold `#FFFFFF`), `Upnext Song Artist` (`14px` Regular `#D4D6F5` / `#C2C2C2`).
  - Right: duration `mm:ss` (`14px` Regular `#C2C2C2`).
  - Clicking any row jumps playback directly to that queue index.

## LYRICS Tab (`1:435`)
- Vertical scrollable lyric lines (`36px` Bold, comfortable line spacing):
  - Active line: `#FFFFFF` (and word-level brightness progression when Better Lyrics TTML rich-sync word timings are available).
  - Inactive lines (past and upcoming): `#C2C2C2`.
  - Auto-scrolls smoothly to keep the active line in view when playing.
  - Clicking any timed lyric line seeks playback to that line's `start_ms`.
  - Explicit states: Loading indicator, Instrumental / No lyrics found message, and Error state with Retry button.
