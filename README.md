<div align="center">
  <img src="assets/app-icon.png" width="116" alt="Echo app icon" />
  <h1>Echo</h1>
  <p>
    <strong>A lightweight, native Windows YouTube Music desktop client built with Rust and GPUI.</strong>
  </p>
</div>

---

Echo brings native GPU-rendered playback, real-time audio-reactive shaders, and syllable-synced karaoke lyrics to YouTube Music on Windows without Electron or embedded browser overhead.

## Features

### Discovery & Library
- **Home & Discover**: Responsive grids for personalized top picks, playlists, new releases, and top artists.
- **Instant & Full Search**: Keyboard-driven live search modal (`Ctrl+F`) plus categorized full search results for songs, albums, playlists, and artists.
- **Saved Collection**: Local SQLite persistence for saved tracks, albums, and playlists, plus image and lyrics disk/LRU caching.

### Playback, Crossfade & System Integration
- **Pure-Rust Streaming**: Resolves M4A/AAC streams using pure-Rust `VisionOS` InnerTube extraction and `rustypipe` with automatic chunked range retries and an optional `yt-dlp` fallback.
- **Equal-Power Crossfade**: Smoothly overlaps outgoing and incoming tracks with configurable duration from `2.1s` to `12.0s` (`10%` to `100%` intensity).
- **Queue & Playback Controls**: Play/pause, seek, inline volume slider, mute, shuffle, repeat modes (`Off`, `All`, `One`), and drag-and-drop `UP NEXT` queue reordering with live insertion indicators.
- **Windows Media Controls (SMTC)**: Native Windows System Media Transport Controls integration for hardware media keys and the Windows volume flyout.

### Expanded & Fullscreen Player
- **Split Expanded View**: Balanced two-column workspace pairing the `540px` album cover on the left with interactive `UP NEXT` queue and `LYRICS` tabs on the right.
- **Fullscreen Focus Mode**: Hover over the album cover and click the bottom-right corner button to hide the top and bottom navigation bars, keep the queue and lyrics panels interactive, and display track metadata, seek bar, and transport controls directly beneath the cover art.

### Synchronized Lyrics & Featured Themes
- **Multi-Source Priority**: Fetches rich syllable/word (`TTML`), enhanced LRC, line-synced, and plain lyrics from **Better Lyrics Unison**, **Better Lyrics**, and **LRCLIB** in a customizable fallback order.
- **Karaoke & Motion**: Smooth active-line transitions, sub-pixel feathered word sweep with configurable glow, gentle optional Letter Wave motion, background vocal display, optional translation/romanization, and timing sync offset (`-2.00s` to `+2.00s` in `0.25s` steps).
- **Centered Viewport & Auto-Scroll Recovery**: Keeps active lyrics vertically centered in the viewport and displays a `"Resume auto-scroll"` button whenever you manually scroll through lyrics.
- **7 Featured Themes**: `Default`, `HDR`, `Spotlight`, `Minimal`, `Apple Music`, `Dynamic Background`, and `Lucid`.

### Audio-Reactive Background & Customization
- **Dynamic Ambient Backdrop**: Rotating blurred album-art shader with translucent frosted top navigation and playback bars.
- **Tabbed Settings Panel**: Organized into `General`, `Look`, `Motion`, `Audio`, `Lyrics`, and `Display` tabs, including live audio beat reactivity, blur/warp/saturation/dithering sliders, JSON preferences Import/Export/Reset, and UI scale presets (`65%`, `78%`, `90%`, `100%`, `115%`).

## Keyboard Shortcuts

| Key | Action | Scope |
| --- | --- | --- |
| `Space` | Play / Pause | Workspace (outside search input) |
| `Ctrl+F` | Focus Search | Workspace |
| `Esc` | Close active modal / overlay | Global |
| `Left` / `Right` | Seek backward / forward | Workspace (outside search input) |
| `Up` / `Down` | Volume up / down | Workspace (outside search input) |
| `M` | Toggle mute | Workspace (outside search input) |
| `E` | Toggle Expanded Player | Workspace (outside search input) |
| `N` / `P` | Next / Previous track | Workspace (outside search input) |

## Getting Started (Windows)

### Prerequisites
- **Windows 10 or Windows 11** (`x86_64`)
- **Rust toolchain** (`rustup` with `stable-x86_64-pc-windows-msvc` and Edition 2024 support)
- **Visual Studio Build Tools** with the *Desktop development with C++* workload and **Windows 10/11 SDK** (provides MSVC `link.exe` and `rc.exe` to embed the Windows app icon)
- *(Optional)* **yt-dlp** available on `PATH` for fallback stream resolution

### Build & Run

```powershell
git clone https://github.com/leanwell/echo-windows.git
cd echo-windows

# Build optimized release binary (target\release\echo.exe)
# If not running inside a Visual Studio Developer shell and gpui reports missing fxc.exe,
# point GPUI_FXC_PATH to your installed Windows SDK fxc.exe (e.g. 10.0.22621.0):
$env:GPUI_FXC_PATH = "C:\Program Files (x86)\Windows Kits\10\bin\10.0.22621.0\x64\fxc.exe"
cargo build --release
```

To run in debug mode with diagnostic logging in PowerShell:

```powershell
$env:RUST_LOG="echo=debug,warn"
cargo run
```

## Tools, Libraries & Credits

### Core Rust Stack
- **[GPUI](https://www.gpui.rs)** (`0.2.2`, Apache-2.0) by Zed Industries - GPU-accelerated desktop UI framework
- **[rustypipe](https://crates.io/crates/rustypipe)** (`0.11`, GPL-3.0) - Pure-Rust YouTube / YouTube Music InnerTube client
- **[rodio](https://crates.io/crates/rodio)** (`0.23`) - Audio playback and mixing pipeline
- **[souvlaki](https://crates.io/crates/souvlaki)** (`0.9`) - Windows SMTC media key integration
- **[rusqlite](https://crates.io/crates/rusqlite)** (`0.43`) - Bundled SQLite persistence layer
- **Additional crates**: `tokio`, `reqwest`, `image`, `quick-xml`, `lru`, `serde`, `serde_json`, `directories`, `windows-sys`, `anyhow`, `thiserror`, `tracing`

### Lyrics APIs & Design Credits
- **[Better Lyrics](https://github.com/boidushya/better-lyrics)** & **[Unison](https://unison.betterlyrics.org)** - Inspiration for the lyrics synchronization UI, shader settings UX, and TTML/word-sync API support. All rendering, shaders, and animation logic in Echo are implemented cleanly from scratch in Rust and GPUI with zero copied code.
- **Featured Theme Inspirations**: `BetterLyrics` (`Default`, `HDR`, `Spotlight`), `Semicolonhope` (`Minimal`), `tposejank` (`Apple Music`), `chengggit` (`Dynamic Background`), and `drago-oo` (`Lucid`).
- **[LRCLIB](https://lrclib.net)** - Synchronized and plain lyrics API fallback.
- **[yt-dlp](https://github.com/yt-dlp/yt-dlp)** - Optional external fallback stream extractor.

## Disclaimer

Echo is an unofficial, non-commercial desktop client created for personal and educational use. It is not affiliated with, endorsed by, or connected to Google LLC, YouTube, or YouTube Music. All trademarks, album artwork, music streams, and lyrics belong to their respective owners and providers.
