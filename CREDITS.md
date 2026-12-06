# Echo — Credits & Open-Source Attributions

Echo is built on top of open-source Rust crates, machine-learning models, lyrics APIs, and community design inspirations. We gratefully acknowledge all authors, maintainers, and contributors below.

---

## Core Rust Dependencies

| Crate | Version | Authors / Maintainers | License | Purpose in Echo |
| --- | --- | --- | --- | --- |
| [gpui](https://www.gpui.rs) | `0.2.2` | Zed Industries | Apache-2.0 | GPU-accelerated native desktop UI framework |
| [rustypipe](https://crates.io/crates/rustypipe) | `0.11` | ThetaDev | GPL-3.0 | Pure-Rust YouTube / YouTube Music InnerTube client |
| [rodio](https://crates.io/crates/rodio) | `0.23` | RustAudio / Pierre Krieger & contributors | MIT / Apache-2.0 | Audio decoding, playback, and mixing pipeline |
| [ort](https://crates.io/crates/ort) | `2.0.0-rc.15` | pyke.io | MIT / Apache-2.0 | Rust bindings for ONNX Runtime (DirectML GPU & CPU vocal separation) |
| [rustfft](https://crates.io/crates/rustfft) | `6` | Elliott Mahler | MIT / Apache-2.0 | Fast Fourier Transform for STFT/ISTFT audio DSP & stem separation |
| [souvlaki](https://crates.io/crates/souvlaki) | `0.9` | Sinono3 | MIT | Windows System Media Transport Controls (SMTC) integration |
| [rusqlite](https://crates.io/crates/rusqlite) | `0.43` | rusqlite contributors (bundles SQLite, Public Domain) | MIT | Local SQLite persistence for saved items, history, and caches |
| [windows-sys](https://crates.io/crates/windows-sys) | `0.59` | Microsoft | MIT / Apache-2.0 | Win32 API bindings |
| [tokio](https://crates.io/crates/tokio) | `1` | Tokio Contributors | MIT | Asynchronous runtime and background task scheduling |
| [reqwest](https://crates.io/crates/reqwest) | `0.12` | Sean McArthur | MIT / Apache-2.0 | HTTP client for streaming, artwork, and lyrics APIs |
| [image](https://crates.io/crates/image) | `0.25` | image-rs contributors | MIT / Apache-2.0 | Album artwork decoding and processing |
| [quick-xml](https://crates.io/crates/quick-xml) | `0.42` | Johann Tuffe & contributors | MIT | TTML / XML lyrics parsing |
| [zip](https://crates.io/crates/zip) | `2` | zip-rs contributors | MIT | Extracting ONNX Runtime DirectML NuGet packages |
| [lru](https://crates.io/crates/lru) | `0.19` | Jerome Froelich | MIT | In-memory LRU image and data caching |
| [directories](https://crates.io/crates/directories) | `6` | Simon Ochsenreither | MIT / Apache-2.0 | OS-standard config, cache, and data directories |
| [serde](https://crates.io/crates/serde) & [serde_json](https://crates.io/crates/serde_json) | `1` | Erick Tryzelaar & David Tolnay | MIT / Apache-2.0 | Preferences and cache serialization |
| [anyhow](https://crates.io/crates/anyhow) & [thiserror](https://crates.io/crates/thiserror) | `1` / `2` | David Tolnay | MIT / Apache-2.0 | Application and typed library error handling |
| [tracing](https://crates.io/crates/tracing) & [tracing-subscriber](https://crates.io/crates/tracing-subscriber) | `0.1` / `0.3` | Tokio Contributors | MIT | Structured diagnostic logging |
| [parking_lot](https://crates.io/crates/parking_lot) | `0.13` | Amanieu d'Antras | MIT / Apache-2.0 | Fast synchronization primitives |

---

## AI Models & Runtimes

- **[UVR-MDX-NET-Inst_HQ_3.onnx](https://github.com/TRvlvr/model_repo)** — Ultimate Vocal Remover MDX-Net model by Anjok07 / TRvlvr (also mirrored via [`seanghay/uvr_models`](https://huggingface.co/seanghay/uvr_models) on HuggingFace), used for optional AI instrumental stem separation.
- **[Microsoft.ML.OnnxRuntime.DirectML](https://www.nuget.org/packages/Microsoft.ML.OnnxRuntime.DirectML/1.20.1)** (`1.20.1`, MIT, Microsoft) — Hardware-accelerated DirectML ONNX Runtime backend for Windows GPU inference.

---

## Lyrics APIs, Design Inspirations & External Tools

- **[Better Lyrics](https://github.com/boidushya/better-lyrics)** (boidushya) & **[Unison](https://unison.betterlyrics.org)** — Inspiration for Echo's synchronized lyrics UX, shader controls, and TTML/word-sync API support. All rendering, shaders, and animation logic in Echo are implemented cleanly from scratch in Rust and GPUI.
- **[Better Lyrics Shaders](https://github.com/better-lyrics/shaders)** & **[artwork.boidu.dev](https://github.com/boidushya/artwork.boidu.dev)** (boidushya, GPL-3.0) — Inspiration and public API for optional Apple Music animated album artwork lookup.
- **Featured Theme Inspirations**:
  - `BetterLyrics` (`Default`, `HDR`, `Spotlight`)
  - `Semicolonhope` (`Minimal`)
  - `tposejank` (`Apple Music`)
  - `chengggit` (`Dynamic Background`)
  - `drago-oo` (`Lucid`)
- **[LRCLIB](https://lrclib.net)** — Open synchronized and plain lyrics library.
- **NetEase Cloud Music** & **YouTube Music** — Additional lyrics and catalog sources.
- **[yt-dlp](https://github.com/yt-dlp/yt-dlp)** (Unlicense) — Optional external fallback stream extractor.
