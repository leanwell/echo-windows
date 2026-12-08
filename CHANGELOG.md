# Changelog

All notable changes to Echo are documented in this file.

## [v0.1.1] - 2026-12-08

### Added
- **Game Mode (`Ctrl+Shift+G` & Settings → General):** An ultra-low-footprint playback mode built for gaming and heavy multitasking.
  - Strips Echo down to core audio playback on a flat pure-black (`#000000`) text-only UI with Echo's purple accent (`#7B5CFA`), keeping **Queue**, **Search**, **Saved**, EQ, crossfade, shuffle/repeat, and Windows SMTC media keys working uninterrupted.
  - Disables shaders, album artwork, frosted glass backdrop, animated motion art, lyrics, karaoke/ONNX stem separation, and marquee/spring animations.
  - Flushes in-memory image caches and D3D11 atlas textures (`window.drop_image`), unloads ONNX sessions, caps audio prefetching to the next 1 track, throttles UI progress updates (`1 Hz` visible, `0 Hz` minimized), and trims the Windows working set (`K32EmptyWorkingSet`).
  - Persists across restarts for zero-image cold boots (`5.19 MB` avg RAM / `0.21%` CPU / `0%` GPU Engine playing minimized; `26.70 MB` avg RAM / `0.73%` GPU Engine playing maximized).
- **Click-to-Toggle Elapsed / Remaining Time:** Clicking the timestamp in either the playback bar or Game Mode switches between elapsed (`02:06`) and remaining (`-01:52`) time.
- **Locked-Width Timestamp Digits:** Fixed per-character slots prevent horizontal jitter as proportional digits change during playback.
- **One-Time Luminance-Adaptive Timestamp Color:** Playback bar timestamps automatically darken on bright/white album-art shader backdrops (using the cached cover luminance computed once per track) and stay light on dark or shader-free backgrounds.

### Fixed
- Fixed track title and artist/album collapsing to `...` in the Game Mode now-playing strip and track rows.

## [v0.1.0] - 2026-12-07

### Added
- Initial Windows x64 release of Echo: native Rust + GPUI YouTube Music desktop client with audio-reactive ambient shaders, 720p Apple Music motion artwork, multi-source synced lyrics (`Better Lyrics Unison`, `Better Lyrics`, `LRCLIB`, `NetEase`, `YouTube Music`), 4-mode karaoke vocal removal (`AI MDX-Net`, `YTM Instrumental`, `Spectral DSP`, `Mid-Side DSP`), equal-power crossfade, 10-band EQ, custom playlists, and Windows SMTC + taskbar integration.
