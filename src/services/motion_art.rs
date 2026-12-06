use std::collections::HashSet;
use std::collections::hash_map::DefaultHasher;
use std::fs::{self, File};
use std::hash::{Hash, Hasher};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::RenderImage;
use parking_lot::Mutex;
use reqwest::{Client, StatusCode, Url};
use serde::Deserialize;
use tokio::sync::Semaphore;

use crate::models::Track;
use crate::services::storage::{LocalStore, MotionArtCacheEntry};
use crate::services::temp;

pub const ARTWORK_API_ENDPOINT: &str = "https://artwork.boidu.dev";
pub const ALLOWED_VIDEO_HOST: &str = "mvod.itunes.apple.com";
pub const NOT_FOUND_TTL_SECS: i64 = 7 * 24 * 60 * 60;
pub const MAX_VIDEO_BYTES: u64 = 50 * 1024 * 1024;
pub const INITIAL_BACKOFF_SECS: u64 = 600;
pub const MAX_BACKOFF_SECS: u64 = 7200;

pub struct MotionArtLoop {
    pub frames: Arc<RenderImage>,
    pub fps: f32,
}

#[derive(Deserialize)]
struct ArtworkApiResponse {
    #[serde(rename = "videoUrl")]
    video_url: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    error: Option<String>,
}

#[derive(Debug, Default)]
pub struct BackoffState {
    until_unix: i64,
    next_secs: u64,
}

impl BackoffState {
    pub fn is_backed_off(&self, now_unix: i64) -> bool {
        now_unix < self.until_unix
    }

    pub fn record_rate_limit(&mut self, now_unix: i64) {
        let secs = if self.next_secs == 0 {
            INITIAL_BACKOFF_SECS
        } else {
            (self.next_secs.saturating_mul(2)).min(MAX_BACKOFF_SECS)
        };
        self.next_secs = secs;
        self.until_unix = now_unix.saturating_add(secs as i64);
    }

    pub fn record_success(&mut self) {
        self.until_unix = 0;
        self.next_secs = 0;
    }
}

pub fn build_cache_key(artist: &str, album: Option<&str>, title: &str) -> String {
    let primary_artist = primary_artist_name(artist).to_ascii_lowercase();
    let secondary = album
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(title.trim())
        .to_ascii_lowercase();
    format!("{primary_artist}|{secondary}")
}

fn primary_artist_name(artist: &str) -> &str {
    artist
        .split([',', '&', '•'])
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| artist.trim())
}

pub fn is_valid_video_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    let Ok(parsed) = Url::parse(trimmed) else {
        return false;
    };
    parsed.scheme() == "https" && parsed.host_str() == Some(ALLOWED_VIDEO_HOST)
}

pub fn is_miss_fresh(checked_at: i64, now_unix: i64) -> bool {
    now_unix.saturating_sub(checked_at) < NOT_FOUND_TTL_SECS
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn hash_url(url: &str) -> u64 {
    let mut h = DefaultHasher::new();
    url.hash(&mut h);
    h.finish()
}

pub struct MotionArtService {
    store: Arc<LocalStore>,
    meta_client: Client,
    video_client: Client,
    backoff: Mutex<BackoffState>,
    download_sem: Arc<Semaphore>,
    session_unsupported: Mutex<HashSet<String>>,
    cache_dir: PathBuf,
}

impl MotionArtService {
    pub fn new(store: Arc<LocalStore>) -> Self {
        let ua = format!(
            "Echo/{} (+https://github.com/leanwell/echo-windows)",
            env!("CARGO_PKG_VERSION")
        );
        let meta_client = Client::builder()
            .timeout(Duration::from_secs(5))
            .user_agent(ua.clone())
            .build()
            .unwrap_or_else(|_| Client::new());
        let video_client = Client::builder()
            .timeout(Duration::from_secs(30))
            .user_agent(ua)
            .build()
            .unwrap_or_else(|_| Client::new());
        let cache_dir = temp::motion_art_dir();
        let _ = fs::create_dir_all(&cache_dir);

        Self {
            store,
            meta_client,
            video_client,
            backoff: Mutex::new(BackoffState::default()),
            download_sem: Arc::new(Semaphore::new(1)),
            session_unsupported: Mutex::new(HashSet::new()),
            cache_dir,
        }
    }

    pub fn mark_session_unsupported(&self, cache_key: &str) {
        self.session_unsupported
            .lock()
            .insert(cache_key.to_string());
    }

    pub async fn resolve_and_download(&self, track: &Track) -> Option<(String, PathBuf)> {
        let key = build_cache_key(&track.artist, track.album.as_deref(), &track.title);
        if self.session_unsupported.lock().contains(&key) {
            return None;
        }

        let video_url = match self.store.get_motion_art_cache(&key).ok().flatten() {
            Some(MotionArtCacheEntry::Hit(url)) if is_valid_video_url(&url) => url,
            Some(MotionArtCacheEntry::Miss { checked_at })
                if is_miss_fresh(checked_at, unix_now()) =>
            {
                return None;
            }
            _ => self.fetch_video_url(&key, track).await?,
        };

        let mp4_path = self.ensure_video_cached(&video_url).await?;
        Some((key, mp4_path))
    }

    async fn fetch_video_url(&self, key: &str, track: &Track) -> Option<String> {
        let now = unix_now();
        if self.backoff.lock().is_backed_off(now) {
            return None;
        }

        let mut url = Url::parse(ARTWORK_API_ENDPOINT).ok()?;
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("s", track.title.trim());
            pairs.append_pair("a", primary_artist_name(&track.artist));
            if let Some(album) = track.album.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                pairs.append_pair("al", album);
            }
            if track.duration_secs > 0 {
                pairs.append_pair("d", &track.duration_secs.to_string());
            }
        }

        let resp = self.meta_client.get(url).send().await.ok()?;
        let status = resp.status();
        if matches!(
            status,
            StatusCode::TOO_MANY_REQUESTS
                | StatusCode::BAD_GATEWAY
                | StatusCode::SERVICE_UNAVAILABLE
        ) {
            self.backoff.lock().record_rate_limit(unix_now());
            return None;
        }
        if !status.is_success() {
            return None;
        }

        self.backoff.lock().record_success();
        let parsed: ArtworkApiResponse = resp.json().await.ok()?;
        let valid_url = parsed.video_url.filter(|u| is_valid_video_url(u));

        let _ = self
            .store
            .put_motion_art_cache(key, valid_url.as_deref());
        valid_url
    }

    async fn ensure_video_cached(&self, video_url: &str) -> Option<PathBuf> {
        let hash = hash_url(video_url);
        let final_path = self.cache_dir.join(format!("{hash:016x}.mp4"));
        if fs::metadata(&final_path).is_ok_and(|m| m.is_file() && m.len() > 1024) {
            return Some(final_path);
        }

        let _permit = self.download_sem.acquire().await.ok()?;
        if fs::metadata(&final_path).is_ok_and(|m| m.is_file() && m.len() > 1024) {
            return Some(final_path);
        }

        let _ = fs::create_dir_all(&self.cache_dir);
        let mut resp = self.video_client.get(video_url).send().await.ok()?;
        if !resp.status().is_success() {
            return None;
        }
        if resp
            .content_length()
            .is_some_and(|len| len > MAX_VIDEO_BYTES)
        {
            return None;
        }

        let part_path = self.cache_dir.join(format!("{hash:016x}.mp4.part"));
        let mut file = File::create(&part_path).ok()?;
        let mut total = 0u64;
        while let Ok(Some(chunk)) = resp.chunk().await {
            total = total.saturating_add(chunk.len() as u64);
            if total > MAX_VIDEO_BYTES {
                drop(file);
                let _ = fs::remove_file(&part_path);
                return None;
            }
            if file.write_all(&chunk).is_err() {
                drop(file);
                let _ = fs::remove_file(&part_path);
                return None;
            }
        }
        if file.flush().is_err() {
            drop(file);
            let _ = fs::remove_file(&part_path);
            return None;
        }
        drop(file);

        if final_path.exists() {
            let _ = fs::remove_file(&final_path);
        }
        if fs::rename(&part_path, &final_path).is_err() {
            let _ = fs::remove_file(&part_path);
            return None;
        }

        let dir = self.cache_dir.clone();
        let _ = tokio::task::spawn_blocking(move || {
            temp::enforce_dir_size_cap(&dir, temp::MAX_MOTION_ART_BYTES);
        })
        .await;

        Some(final_path)
    }
}

#[cfg(all(windows, feature = "motion-artwork"))]
mod decoder {
    use super::*;
    use std::sync::atomic::Ordering;

    use image::{Frame, RgbaImage};
    use windows::Win32::Media::MediaFoundation::{
        IMFAttributes, IMFMediaType, IMFSourceReader, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_SIZE,
        MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS,
        MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, MF_SOURCE_READER_FIRST_VIDEO_STREAM,
        MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED, MF_SOURCE_READERF_ENDOFSTREAM, MF_VERSION,
        MFCreateAttributes, MFCreateMediaType, MFCreateSourceReaderFromURL, MFMediaType_Video,
        MFSTARTUP_LITE, MFShutdown, MFStartup, MFVideoFormat_RGB32,
    };
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
    use windows::core::HSTRING;

    const TARGET_PX: u32 = 720;
    const TARGET_FPS: f32 = 8.0;
    const MIN_SAMPLE_STEP_100NS: i64 = 1_250_000; // 8 fps (1s = 10_000_000 in 100ns units)
    const MAX_FRAMES: usize = 20;

    static DECODE_LOCK: Mutex<()> = Mutex::new(());

    struct ComMfGuard {
        com_ok: bool,
        mf_ok: bool,
    }

    impl Drop for ComMfGuard {
        fn drop(&mut self) {
            unsafe {
                if self.mf_ok {
                    let _ = MFShutdown();
                }
                if self.com_ok {
                    CoUninitialize();
                }
            }
        }
    }

    fn read_dims_and_stride(mt: &IMFMediaType) -> Option<(u32, u32, i32)> {
        let packed = unsafe { mt.GetUINT64(&MF_MT_FRAME_SIZE).ok()? };
        let w = (packed >> 32) as u32;
        let h = (packed & 0xFFFF_FFFF) as u32;
        if w == 0 || h == 0 {
            return None;
        }
        let stride = unsafe { mt.GetUINT32(&MF_MT_DEFAULT_STRIDE) }
            .map(|v| v as i32)
            .unwrap_or((w as i32) * 4);
        Some((w, h, stride))
    }

    fn configure_reader(path: &Path) -> Option<(IMFSourceReader, u32, u32, i32)> {
        let mut attrs: Option<IMFAttributes> = None;
        unsafe { MFCreateAttributes(&mut attrs, 2).ok()? };
        let attrs = attrs?;
        unsafe {
            // Disable DXVA hardware transforms so MF uses software decode + Video Processor MFT
            // downscaling directly to TARGET_PX instead of allocating 4K DXVA buffer pools.
            let _ = attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 0);
            let _ = attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1);
        }

        let wide_path = HSTRING::from(path.as_os_str());
        let reader = unsafe { MFCreateSourceReaderFromURL(&wide_path, &attrs).ok()? };
        let stream_idx = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

        let out_mt_scaled = unsafe { MFCreateMediaType().ok()? };
        let frame_size_packed = ((TARGET_PX as u64) << 32) | (TARGET_PX as u64);
        unsafe {
            out_mt_scaled
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .ok()?;
            out_mt_scaled
                .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)
                .ok()?;
            let _ = out_mt_scaled.SetUINT64(&MF_MT_FRAME_SIZE, frame_size_packed);
        }

        if unsafe { reader.SetCurrentMediaType(stream_idx, None, &out_mt_scaled) }.is_err() {
            let out_mt_native = unsafe { MFCreateMediaType().ok()? };
            unsafe {
                out_mt_native
                    .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                    .ok()?;
                out_mt_native
                    .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)
                    .ok()?;
                reader
                    .SetCurrentMediaType(stream_idx, None, &out_mt_native)
                    .ok()?;
            }
        }

        let active_mt = unsafe { reader.GetCurrentMediaType(stream_idx).ok()? };
        let (w, h, stride) = read_dims_and_stride(&active_mt)?;
        Some((reader, w, h, stride))
    }

    /// Decodes an MP4 loop once into a single multi-frame 720p `RenderImage` and tears down Media Foundation immediately.
    pub fn decode_motion_loop(mp4_path: &Path, cancel: &AtomicBool) -> Option<MotionArtLoop> {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        // Serialize Media Foundation decoding so rapid track skips never stack decoder instances.
        let _decode_guard = DECODE_LOCK.lock();
        if cancel.load(Ordering::Relaxed) {
            return None;
        }

        let com_hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let mf_res = unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE) };
        let _guard = ComMfGuard {
            com_ok: com_hr.is_ok(),
            mf_ok: mf_res.is_ok(),
        };
        if mf_res.is_err() {
            return None;
        }

        let (reader, mut width, mut height, mut stride) = configure_reader(mp4_path)?;
        let stream_idx = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

        let mut frames: Vec<Frame> = Vec::new();
        let mut first_pts: Option<i64> = None;
        let mut last_kept_pts: Option<i64> = None;

        while frames.len() < MAX_FRAMES {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let mut flags = 0u32;
            let mut timestamp_100ns = 0i64;
            let mut sample_opt = None;
            let hr = unsafe {
                reader.ReadSample(
                    stream_idx,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut timestamp_100ns),
                    Some(&mut sample_opt),
                )
            };
            if hr.is_err() {
                break;
            }

            if (flags & (MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32)) != 0
                && let Ok(mt) = unsafe { reader.GetCurrentMediaType(stream_idx) }
                && let Some((nw, nh, ns)) = read_dims_and_stride(&mt)
            {
                width = nw;
                height = nh;
                stride = ns;
            }

            if (flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 as u32)) != 0 {
                break;
            }

            let Some(sample) = sample_opt else {
                continue;
            };

            if let Some(prev_pts) = last_kept_pts
                && timestamp_100ns.saturating_sub(prev_pts) < MIN_SAMPLE_STEP_100NS
            {
                continue;
            }

            let Ok(buffer) = (unsafe { sample.ConvertToContiguousBuffer() }) else {
                continue;
            };
            let mut data_ptr: *mut u8 = std::ptr::null_mut();
            let mut cur_len = 0u32;
            if unsafe { buffer.Lock(&mut data_ptr, None, Some(&mut cur_len)) }.is_err() {
                continue;
            }

            let frame_opt = if data_ptr.is_null() {
                None
            } else {
                let slice = unsafe { std::slice::from_raw_parts(data_ptr, cur_len as usize) };
                downsample_rgb32_to_frame(slice, width, height, stride, TARGET_PX)
            };
            let _ = unsafe { buffer.Unlock() };

            if let Some(frame) = frame_opt {
                first_pts.get_or_insert(timestamp_100ns);
                last_kept_pts = Some(timestamp_100ns);
                frames.push(frame);
            }
        }

        if cancel.load(Ordering::Relaxed) || frames.is_empty() {
            return None;
        }

        let fps = match (first_pts, last_kept_pts) {
            (Some(start), Some(end)) if frames.len() > 1 && end > start => {
                let dur_secs = (end - start) as f64 / 10_000_000.0;
                (((frames.len() - 1) as f64) / dur_secs).clamp(6.0, 12.0) as f32
            }
            _ => TARGET_FPS,
        };

        Some(MotionArtLoop {
            frames: Arc::new(RenderImage::new(frames)),
            fps,
        })
    }

    pub(super) fn downsample_rgb32_to_frame(
        slice: &[u8],
        width: u32,
        height: u32,
        stride: i32,
        target_px: u32,
    ) -> Option<Frame> {
        if width == 0 || height == 0 || target_px == 0 {
            return None;
        }
        let abs_stride = stride.unsigned_abs() as usize;
        let row_bytes = (width as usize).checked_mul(4)?;
        let required = abs_stride.checked_mul(height as usize)?;
        if abs_stride < row_bytes || slice.len() < required {
            return None;
        }

        let out_px = target_px as usize;
        let mut bgra = vec![0u8; out_px * out_px * 4];
        let flip = stride < 0;
        let w_us = width as usize;
        let h_us = height as usize;

        if w_us == out_px && h_us == out_px {
            for dy in 0..out_px {
                let src_y = if flip { h_us - 1 - dy } else { dy };
                let src_row = &slice[src_y * abs_stride..src_y * abs_stride + row_bytes];
                let dst_row = &mut bgra[dy * out_px * 4..(dy + 1) * out_px * 4];
                for (src_px, dst_px) in src_row
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(dst_row.as_chunks_mut::<4>().0.iter_mut())
                {
                    dst_px[0] = src_px[0];
                    dst_px[1] = src_px[1];
                    dst_px[2] = src_px[2];
                    dst_px[3] = 255;
                }
            }
            let img = RgbaImage::from_raw(target_px, target_px, bgra)?;
            return Some(Frame::new(img));
        }

        // Direct 2x2 box-filter downsample straight from locked MF buffer avoids 2K/4K intermediate Vecs.
        for dy in 0..out_px {
            let y0 = (dy * h_us) / out_px;
            let y1 = (((dy + 1) * h_us) / out_px).max(y0 + 1).min(h_us);
            let ym = (y0 + y1) / 2;

            let r0_idx = if flip { h_us - 1 - y0 } else { y0 };
            let r1_idx = if flip { h_us - 1 - ym } else { ym };
            let row0 = &slice[r0_idx * abs_stride..r0_idx * abs_stride + row_bytes];
            let row1 = &slice[r1_idx * abs_stride..r1_idx * abs_stride + row_bytes];
            let dst_row = &mut bgra[dy * out_px * 4..(dy + 1) * out_px * 4];

            for (dx, dst_px) in dst_row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let x0 = (dx * w_us) / out_px;
                let x1 = (((dx + 1) * w_us) / out_px).max(x0 + 1).min(w_us);
                let xm = (x0 + x1) / 2;
                let o0 = x0 * 4;
                let o1 = xm * 4;

                let p00 = &row0[o0..o0 + 4];
                let p10 = &row0[o1..o1 + 4];
                let p01 = &row1[o0..o0 + 4];
                let p11 = &row1[o1..o1 + 4];

                dst_px[0] = ((u16::from(p00[0]) + u16::from(p10[0]) + u16::from(p01[0]) + u16::from(p11[0])) >> 2) as u8;
                dst_px[1] = ((u16::from(p00[1]) + u16::from(p10[1]) + u16::from(p01[1]) + u16::from(p11[1])) >> 2) as u8;
                dst_px[2] = ((u16::from(p00[2]) + u16::from(p10[2]) + u16::from(p01[2]) + u16::from(p11[2])) >> 2) as u8;
                dst_px[3] = 255;
            }
        }

        let img = RgbaImage::from_raw(target_px, target_px, bgra)?;
        Some(Frame::new(img))
    }
}

#[cfg(not(all(windows, feature = "motion-artwork")))]
mod decoder {
    use super::*;

    pub fn decode_motion_loop(_mp4_path: &Path, _cancel: &AtomicBool) -> Option<MotionArtLoop> {
        None
    }
}

pub use decoder::decode_motion_loop;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_cache_key_normalizes_artist_and_falls_back_to_title() {
        assert_eq!(
            build_cache_key("Frank Ocean, Tyler", Some("Blonde"), "Nights"),
            "frank ocean|blonde"
        );
        assert_eq!(
            build_cache_key("Gunna & Turbo", None, "Bachelor"),
            "gunna|bachelor"
        );
        assert_eq!(
            build_cache_key("Artist", Some("   "), "Song Title"),
            "artist|song title"
        );
    }

    #[test]
    fn is_valid_video_url_requires_https_and_apple_host() {
        assert!(is_valid_video_url(
            "https://mvod.itunes.apple.com/itunes-assets/HLSVideo/v1/loop.mp4"
        ));
        assert!(!is_valid_video_url(
            "http://mvod.itunes.apple.com/itunes-assets/loop.mp4"
        ));
        assert!(!is_valid_video_url("https://example.com/loop.mp4"));
        assert!(!is_valid_video_url("not a url"));
        assert!(!is_valid_video_url(""));
    }

    #[test]
    fn miss_ttl_and_backoff_work_as_expected() {
        let t0 = 1_700_000_000i64;
        assert!(is_miss_fresh(t0, t0 + NOT_FOUND_TTL_SECS - 1));
        assert!(!is_miss_fresh(t0, t0 + NOT_FOUND_TTL_SECS));

        let mut b = BackoffState::default();
        assert!(!b.is_backed_off(t0));
        b.record_rate_limit(t0);
        assert!(b.is_backed_off(t0 + 599));
        assert!(!b.is_backed_off(t0 + 600));
        b.record_rate_limit(t0 + 600);
        assert!(b.is_backed_off(t0 + 600 + 1199));
        b.record_success();
        assert!(!b.is_backed_off(t0 + 600));
    }

    #[cfg(all(windows, feature = "motion-artwork"))]
    #[test]
    fn direct_rgb32_downsample_handles_positive_and_negative_stride() {
        // 4x4 RGB32 buffer: top half blue [200, 10, 10, 0], bottom half red [10, 10, 200, 0].
        let mut buf = Vec::with_capacity(4 * 4 * 4);
        for y in 0..4 {
            for _x in 0..4 {
                if y < 2 {
                    buf.extend_from_slice(&[200, 10, 10, 0]);
                } else {
                    buf.extend_from_slice(&[10, 10, 200, 0]);
                }
            }
        }

        let top_down = decoder::downsample_rgb32_to_frame(&buf, 4, 4, 16, 2).expect("pos stride");
        let td_px = top_down.buffer();
        assert_eq!(td_px.get_pixel(0, 0).0, [200, 10, 10, 255]);
        assert_eq!(td_px.get_pixel(0, 1).0, [10, 10, 200, 255]);

        let bottom_up = decoder::downsample_rgb32_to_frame(&buf, 4, 4, -16, 2).expect("neg stride");
        let bu_px = bottom_up.buffer();
        assert_eq!(bu_px.get_pixel(0, 0).0, [10, 10, 200, 255]);
        assert_eq!(bu_px.get_pixel(0, 1).0, [200, 10, 10, 255]);
    }

    #[cfg(all(windows, feature = "motion-artwork"))]
    #[test]
    fn direct_rgb32_exact_size_preserves_bgra_and_stride_flip() {
        // 2x2 RGB32 buffer: row 0 = blue [200, 10, 10, 0], row 1 = red [10, 10, 200, 0].
        let buf = [
            200, 10, 10, 0, 200, 10, 10, 0, // row 0
            10, 10, 200, 0, 10, 10, 200, 0, // row 1
        ];
        let top_down = decoder::downsample_rgb32_to_frame(&buf, 2, 2, 8, 2).expect("exact pos");
        assert_eq!(top_down.buffer().get_pixel(0, 0).0, [200, 10, 10, 255]);
        assert_eq!(top_down.buffer().get_pixel(0, 1).0, [10, 10, 200, 255]);

        let bottom_up = decoder::downsample_rgb32_to_frame(&buf, 2, 2, -8, 2).expect("exact neg");
        assert_eq!(bottom_up.buffer().get_pixel(0, 0).0, [10, 10, 200, 255]);
        assert_eq!(bottom_up.buffer().get_pixel(0, 1).0, [200, 10, 10, 255]);
    }

    #[test]
    fn decode_motion_loop_aborts_immediately_when_cancelled() {
        let cancel = AtomicBool::new(true);
        assert!(decode_motion_loop(Path::new("nonexistent.mp4"), &cancel).is_none());
    }
}
