<div align="center">
  <img src="assets/readme-logo.svg" width="320" alt="Echo" />
  <p>
    <strong>A lightweight, native Windows YouTube Music desktop client built with Rust and GPUI.</strong>
  </p>
</div>

---

Echo brings native GPU-rendered playback, real-time audio-reactive shaders, and syllable-synced karaoke lyrics to YouTube Music on Windows without Electron or embedded browser overhead.

## Performance & Resource Usage

Measured on Windows x64 (`target\release\echo.exe`) using [`scripts/measure-perf.ps1`](scripts/measure-perf.ps1). RAM is reported as Windows Task Manager Memory (`Private WS`).

| Mode / Scenario | RAM (`Private WS`) | CPU | GPU Engine | GPU Shared |
| --- | ---: | ---: | ---: | ---: |
| **Game Mode — Idle (Minimized)** | `1.95 MB` avg (`3.31 MB` peak) | `0.13%` avg | `0%` | `33.12 MB` avg |
| **Game Mode — Playing (Minimized)** | **`5.19 MB`** avg (`6.27 MB` peak) | **`0.21%`** avg | **`0%`** | `33.23 MB` avg |
| **Game Mode — Playing (Maximized)** | `26.70 MB` avg (`26.86 MB` peak) | `0.22%` avg | `0.73%` avg | `41.94 MB` avg |
| **Normal Mode — Idle (Shaders Off)** | `94.29 MB` avg (`95.67 MB` peak) | `0.18%` avg | `0%` | `66.53 MB` avg |
| **Normal Mode — Playing (Shaders Off)** | `167.25 MB` avg (`190.78 MB` peak) | `1.34%` avg | `28.70%` avg | `126.17 MB` avg |
| **Normal Mode — Playing (Shaders On)** | `170.18 MB` avg (`198.29 MB` peak) | `1.64%` avg | `37.54%` avg | `121.89 MB` avg |
| **Normal Mode — 720p Animated Art** | `321.98 MB` avg (`344.08 MB` peak) | `1.88%` avg | `27.16%` avg | `236.55 MB` avg |

## Features

### Game Mode (Ultra-Low Footprint)
- **Audio-Only Stripped Mode (`Ctrl+Shift+G`)**: Switches Echo to a flat pure-black (`#000000`) text-only player with Echo's purple accent, keeping core playback, queue, search, saved tracks/playlists, and Windows SMTC media keys active while freeing CPU, GPU, and RAM for games.
- **Full Cache & GPU Reclamation**: Immediately cancels non-audio tasks, unloads ONNX stem sessions, clears in-memory image caches and D3D11 atlas textures (`window.drop_image`), and trims the Windows working set (`K32EmptyWorkingSet`).
- **Throttled Redraws & Persistence**: Caps UI progress updates to `1 Hz` when visible and `0 Hz` when minimized, limits audio prefetch to the next 1 track, and persists across restarts so Echo can cold-boot straight into Game Mode without loading artwork or shaders.

### Discovery & Library
- **Home & Discover**: Responsive grids for personalized top picks, playlists, new releases, and top artists, with right-click glass context menus to save, queue, add to playlists, or remove tracks from your Home list.
- **Instant & Full Search**: Keyboard-driven live search modal (`Ctrl+F`) with sanitized query handling plus categorized full search results for songs, albums, playlists, and artists.
- **Saved Collection & Custom Playlists**: Local SQLite persistence for saved tracks, albums, and custom playlists (create, edit, add/remove tracks), plus image and lyrics disk/LRU caching.

### Playback, Crossfade & System Integration
- **Pure-Rust Streaming**: Resolves M4A/AAC streams using pure-Rust InnerTube extraction and `rustypipe` with automatic chunked range retries and an optional `yt-dlp` fallback.
- **Equal-Power Crossfade**: Smoothly overlaps outgoing and incoming tracks with configurable duration from `2.1s` to `12.0s` (`10%` to `100%` intensity).
- **Queue & Playback Controls**: Play/pause, seek, inline volume slider, mute, shuffle, repeat modes (`Off`, `All`, `One`), and drag-and-drop `UP NEXT` queue reordering with live insertion indicators.
- **Windows Media Controls (SMTC)**: Native Windows System Media Transport Controls integration for hardware media keys and the Windows volume flyout.

### Expanded & Fullscreen Player
- **Split Expanded View**: Balanced two-column workspace pairing the `540px` album cover on the left with interactive `UP NEXT` queue and `LYRICS` tabs on the right.
- **Fullscreen Focus Mode**: Hover over the album cover and click the bottom-right corner button to hide the top and bottom navigation bars, keep the queue and lyrics panels interactive, display track metadata, seek bar, and transport controls directly beneath the cover art, and keep the screen awake with an auto-hiding cursor.

### Karaoke Vocal Removal Suite
- **4 Vocal-Removal Methods**: Switch seamlessly from the lyrics toolbar between **AI MDX-Net** (`UVR-MDX-NET-Inst_HQ_3.onnx` via ONNX Runtime DirectML / CPU), **YouTube Music Instrumental** (auto-match and interactive instrumental browser), **Spectral Center-Cancel DSP**, and **Classic Mid-Side DSP**.

### Synchronized Lyrics & Featured Themes
- **Multi-Library Lyrics Picker**: Search and switch between **Better Lyrics Unison**, **Better Lyrics API**, **LRCLIB**, **NetEase**, and **YouTube Music**, with custom title/artist override and timing sync offset (`-2.00s` to `+2.00s` in `0.25s` steps).
- **Karaoke & Motion**: Smooth active-line transitions, sub-pixel feathered word sweep with configurable glow, gentle optional Letter Wave motion, background vocal display, and optional translation/romanization.
- **Centered Viewport & Auto-Scroll Recovery**: Keeps active lyrics vertically centered in the viewport and displays a `"Resume auto-scroll"` button whenever you manually scroll through lyrics.
- **7 Featured Themes**: `Default`, `HDR`, `Spotlight`, `Minimal`, `Apple Music`, `Dynamic Background`, and `Lucid`.

### Audio-Reactive Background & Customization
- **Dynamic Ambient Backdrop**: Rotating blurred album-art shader with translucent frosted top navigation and playback bars.
- **Seekbar & UI Controls**: Customizable seekbar color accents, glass context menus across Home/Saved/Queue, and tabbed Settings (`General`, `Look`, `Motion`, `Audio`, `Lyrics`, `Display`, `About`) with live audio beat reactivity, blur/warp/saturation/dithering sliders, JSON preferences Import/Export/Reset, and UI scale presets (`65%`, `78%`, `90%`, `100%`, `115%`).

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
| `Ctrl+Shift+G` | Toggle Game Mode | Workspace |
| `N` / `P` | Next / Previous track | Workspace (outside search input) |

## Getting Started (Windows)

### Installing a Release Build
Download either the Windows installer (`Echo-Setup-<tag>-x64.exe`, supports per-user or all-users installation) or the portable archive (`Echo-Portable-<tag>-x64.zip`) from the GitHub Releases page.

> **Note:** Windows binaries are currently unsigned, so Microsoft Defender SmartScreen may display an *"Unknown publisher"* prompt on first launch. Choose **More info → Run anyway** if you trust the downloaded release (and verify against `SHA256SUMS.txt`).

### Prerequisites (Building from Source)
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
- **[ort](https://crates.io/crates/ort)** (`2.0.0-rc.15`) - ONNX Runtime bindings for DirectML / CPU AI vocal separation
- **[rustfft](https://crates.io/crates/rustfft)** (`6`) - Fast Fourier Transform for STFT/ISTFT DSP and stem separation
- **[souvlaki](https://crates.io/crates/souvlaki)** (`0.9`) - Windows SMTC media key integration
- **[rusqlite](https://crates.io/crates/rusqlite)** (`0.43`) - Bundled SQLite persistence layer
- **[windows-sys](https://crates.io/crates/windows-sys)** (`0.59`) - Win32 API bindings
- **Additional crates**: `tokio`, `reqwest`, `image`, `quick-xml`, `zip`, `lru`, `serde`, `serde_json`, `directories`, `anyhow`, `thiserror`, `tracing`, `parking_lot`

### AI Models, Lyrics APIs & Design Credits
- **[UVR-MDX-NET](https://github.com/TRvlvr/model_repo)** (`UVR-MDX-NET-Inst_HQ_3.onnx`) & **Microsoft.ML.OnnxRuntime.DirectML** - Optional AI instrumental stem separation
- **[Better Lyrics](https://github.com/boidushya/better-lyrics)** & **[Unison](https://unison.betterlyrics.org)** - Inspiration for the lyrics synchronization UI, shader settings UX, and TTML/word-sync API support. All rendering, shaders, and animation logic in Echo are implemented cleanly from scratch in Rust and GPUI with zero copied code.
- **[Better Lyrics Shaders](https://github.com/better-lyrics/shaders)** & **[artwork.boidu.dev](https://github.com/boidushya/artwork.boidu.dev)** (boidushya, GPL-3.0) - Inspiration and public API for optional Apple Music animated album artwork lookup.
- **Featured Theme Inspirations**: `BetterLyrics` (`Default`, `HDR`, `Spotlight`), `Semicolonhope` (`Minimal`), `tposejank` (`Apple Music`), `chengggit` (`Dynamic Background`), and `drago-oo` (`Lucid`).
- **[LRCLIB](https://lrclib.net)** & **NetEase** - Synchronized and plain lyrics API sources.
- **[yt-dlp](https://github.com/yt-dlp/yt-dlp)** - Optional external fallback stream extractor.

See [CREDITS.md](CREDITS.md) for full author, license, and dependency attributions.

## Disclaimer

Echo is an unofficial, non-commercial desktop client created for personal and educational use. It is not affiliated with, endorsed by, or connected to Google LLC, YouTube, or YouTube Music. All trademarks, album artwork, music streams, and lyrics belong to their respective owners and providers.
