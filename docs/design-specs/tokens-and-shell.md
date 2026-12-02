# Echo Tokens and Shared App Shell

Source frame: Figma `wh9RlYmeqqeC4dGsgObDp7` node `1:3` (reference canvas `1440x1024`).

## Window & Layout Shell
- Reference canvas: `1440x1024`, responsive flex column filling the window.
- Top Navigation Bar: fixed height `100px`, full width, background `rgba(147, 156, 255, 0.05)` (`#939CFF` at 5% alpha).
  - Left: `"Echo"` wordmark (`Inter` Bold, `40px`, `#FFFFFF`), left padding `33px`.
  - Center: 3 navigation icon buttons (`Home`, `Discover`, `Saved`), icon size `52.9px` (`~52px`), spaced evenly around horizontal center. Active tab sits inside a `114x68` pill with `border-radius: 34px` and fill `rgba(147, 156, 255, 0.18)`.
  - Right: `Search` icon button (`51px`), right padding `33-55px`. Clicking expands an inline glassmorphic search bar.
- Main Viewport: `flex-1` scrollable area between top nav and bottom playback bar (`824px` at `1024px` height), horizontal padding `33px`.
- Bottom Playback Bar: fixed height `100px`, full width, background `rgba(147, 156, 255, 0.05)`.
  - Top Edge Seeker: full-width `4-5px` track spanning the top edge of the bar (`#7B5CFA` active fill over translucent track).
  - Left (`flex-1` / clickable region): `72x72` album cover (`rgba(147, 156, 255, 0.05)` placeholder when empty), `Song Title` (`28px` Bold `#FFFFFF`), metadata row below (`Song Artist`, `Album Name`, `Year` at `16px` Regular `#FFFFFF` / `#D4D6F5`). Clicking toggles Expanded Playback view.
  - Center: `Previous` (`42px`), `Play/Pause` inside a `60x60` `border-radius: 34px` pill (`rgba(147, 156, 255, 0.18)`) with `46px` icon, `Next` (`42px`).
  - Right: Save toggle + `Volume` icon (`~33x27px` glyph in `46px` hit target) opening volume slider popover and mute toggle.

## Color & Contrast Tokens (WCAG AA Checked)
- Backdrop overlay scrim on dashboards: `rgba(255, 74, 77, 0.1)` over `assets/backdrop.png` with dark readability scrim where text sits.
- Expanded view ambient backdrop: extracted dominant cover colors clamped to HSL lightness `[0.12, 0.22]` and saturation `[0.35, 0.65]` behind `rgba(16, 13, 30, 0.62)` dark scrim.
- Card / row glass surface: `rgba(147, 156, 255, 0.08)` (hover `rgba(147, 156, 255, 0.16)`), border `rgba(255, 255, 255, 0.14)`.
- Active pill / button fill: `rgba(147, 156, 255, 0.22)`.
- Scrollbar track: `rgba(147, 156, 255, 0.05)`, `border-radius: 20px`, height `11px`; thumb `rgba(147, 156, 255, 0.42)`.
- Primary text: `#FFFFFF` (`>= 14.3:1` on dark scrim).
- Muted text: `#C2C2C2` (`>= 8.0:1` on dark scrim).
- Focus ring: `2px` `#C4C9FF`.
