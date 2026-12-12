# Changelog

All notable changes to Echo are documented in this file.

## [v0.1.2] - 2026-12-12

### Added
- **YouTube Video Search for Independent Artists:** Queries YouTube Music Videos and regular YouTube videos in parallel alongside official Songs, deduplicated by ID and filtered to playable music-length uploads (`30s–15 min`, excluding livestreams, premieres, and Shorts).
- **Search Filter Pills & Video Surfaces:** Added `All / Songs / Videos / Albums / Playlists / Artists` filter pills and a **Videos** section with a subtle `Video` badge on Search, plus video matches in `Ctrl+F` live search and Game Mode search.
- **Indie Channel & Radio Fallbacks:** Clicking a non-OAC YouTube creator falls back to their channel uploads, and Up Next/Radio falls back to the artist's channel or active search videos when YTM radio returns empty.
- **4:3 Thumbnail Letterbox Auto-Crop:** Automatically trims symmetric black letterbox bars on 4:3 YouTube thumbnails for clean square covers, SMTC artwork, and ambient shader palettes.
- **Settings Toggle:** Added **Include YouTube videos in search** under **Settings → General** (default On).

### Fixed
- Show remaining time without the total duration suffix in the playback bar.
- Use `www.youtube.com` in the `yt-dlp` fallback URL so non-YTM videos resolve reliably.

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
