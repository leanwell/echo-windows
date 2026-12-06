use std::collections::{HashSet, VecDeque};
use std::f32::consts::{FRAC_1_SQRT_2, TAU};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use reqwest::Client;
use rodio::{Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, Source};
use rustfft::{Fft, FftPlanner, num_complex::Complex};
use tokio::runtime::Runtime;
use tokio::sync::{Semaphore, mpsc::UnboundedSender};

use crate::error::AudioError;
use crate::models::{
    EQ_BAND_FREQS, EqSettings, KaraokeDspFallback, KaraokeMethod, KaraokeSettings,
};
use crate::services::ytm::{ResolvedStream, parse_content_range_total};

const CHUNK_SIZE: u64 = 512 * 1024;
const MAX_CACHED_TRACKS: usize = 5;
static STREAM_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug)]
pub struct CachedAudioEntry {
    pub path: PathBuf,
    pub total_len: u64,
    pub format_hint: Option<&'static str>,
    pub release_year: Option<String>,
}

struct AudioCache {
    dir: PathBuf,
    entries: VecDeque<(String, CachedAudioEntry)>,
    inflight: HashSet<String>,
    pinned: Vec<String>,
}

impl AudioCache {
    fn new(dir: PathBuf) -> Self {
        let _ = fs::create_dir_all(&dir);
        // On startup the in-memory LRU is empty, so clear leftover audio chunks from prior runs.
        crate::services::temp::clear_dir_files(&dir);
        Self {
            dir,
            entries: VecDeque::new(),
            inflight: HashSet::new(),
            pinned: Vec::new(),
        }
    }

    fn entry_path(&self, track_id: &str, ext: &str) -> PathBuf {
        let sanitized: String = track_id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        self.dir.join(format!("{sanitized}.{ext}"))
    }

    fn get(&mut self, track_id: &str) -> Option<CachedAudioEntry> {
        let pos = self.entries.iter().position(|(id, _)| id == track_id)?;
        let (_, entry) = self.entries.remove(pos)?;
        if entry.path.exists() {
            self.entries.push_back((track_id.to_string(), entry.clone()));
            Some(entry)
        } else {
            None
        }
    }

    fn contains(&self, track_id: &str) -> bool {
        self.entries
            .iter()
            .any(|(id, e)| id == track_id && e.path.exists())
    }

    fn insert(&mut self, track_id: String, entry: CachedAudioEntry) {
        if let Some(pos) = self.entries.iter().position(|(id, _)| id == &track_id) {
            self.entries.remove(pos);
        }
        self.entries.push_back((track_id, entry));
        while self.entries.len() > MAX_CACHED_TRACKS {
            let evict_pos = self
                .entries
                .iter()
                .position(|(id, _)| !self.pinned.iter().any(|p| p == id))
                .unwrap_or(0);
            if let Some((_, evicted)) = self.entries.remove(evict_pos) {
                let _ = fs::remove_file(&evicted.path);
            }
        }
    }

    fn set_pinned(&mut self, track_ids: Vec<String>) {
        self.pinned = track_ids;
    }

    fn try_mark_inflight(&mut self, track_id: &str) -> bool {
        if self.contains(track_id) || self.inflight.contains(track_id) {
            return false;
        }
        self.inflight.insert(track_id.to_string());
        true
    }

    fn clear_inflight(&mut self, track_id: &str) {
        self.inflight.remove(track_id);
    }
}

#[derive(Debug)]
pub enum AudioCommand {
    PlayUrl {
        track_id: String,
        url: String,
        user_agent: String,
        content_length: Option<u64>,
        format_hint: Option<&'static str>,
        duration_secs: u32,
        crossfade_in: bool,
    },
    PlayUrlAt {
        track_id: String,
        url: String,
        user_agent: String,
        content_length: Option<u64>,
        format_hint: Option<&'static str>,
        duration_secs: u32,
        start_pos: Duration,
        start_paused: bool,
        bypass_dsp: bool,
    },
    PlayFile {
        track_id: String,
        path: PathBuf,
        total_len: u64,
        format_hint: Option<&'static str>,
        duration_secs: u32,
        crossfade_in: bool,
    },
    PlayFileAt {
        track_id: String,
        path: PathBuf,
        total_len: u64,
        format_hint: Option<&'static str>,
        duration_secs: u32,
        start_pos: Duration,
        start_paused: bool,
        bypass_dsp: bool,
    },
    SetCrossfade {
        enabled: bool,
        intensity: f32,
    },
    Pause,
    Resume,
    TogglePlayPause,
    Seek(Duration),
    SetVolume(f32),
    Stop,
    Shutdown,
}

#[derive(Clone, Debug)]
pub enum AudioEvent {
    Buffering { track_id: String },
    Playing { track_id: String },
    Paused { track_id: String },
    Progress {
        track_id: String,
        position_ms: u64,
        duration_ms: u64,
    },
    CrossfadeNext { track_id: String },
    TrackEnded { track_id: String },
    Error(String),
}

#[derive(Clone)]
pub struct AudioHandle {
    tx: Sender<AudioCommand>,
    level_bits: Arc<AtomicU32>,
    karaoke_params: Arc<KaraokeDspParams>,
    eq_params: Arc<EqDspParams>,
    cache: Arc<Mutex<AudioCache>>,
    download_sem: Arc<Semaphore>,
}

impl AudioHandle {
    pub fn spawn(runtime: Arc<Runtime>, event_tx: UnboundedSender<AudioEvent>) -> Self {
        let (tx, rx) = mpsc::channel();
        let level_bits = Arc::new(AtomicU32::new(0.0f32.to_bits()));
        let level_worker = level_bits.clone();
        let karaoke_params = Arc::new(KaraokeDspParams::new(KaraokeSettings::default()));
        let karaoke_worker = karaoke_params.clone();
        let eq_params = Arc::new(EqDspParams::new(EqSettings::default()));
        let eq_worker = eq_params.clone();
        let cache = Arc::new(Mutex::new(AudioCache::new(
            crate::services::temp::audio_cache_dir(),
        )));
        let download_sem = Arc::new(Semaphore::new(2));
        thread::Builder::new()
            .name("echo-audio".to_string())
            .spawn(move || {
                run_audio_worker(
                    rx,
                    runtime,
                    event_tx,
                    level_worker,
                    karaoke_worker,
                    eq_worker,
                )
            })
            .ok();
        Self {
            tx,
            level_bits,
            karaoke_params,
            eq_params,
            cache,
            download_sem,
        }
    }

    pub fn send(&self, cmd: AudioCommand) {
        let _ = self.tx.send(cmd);
    }

    pub fn level(&self) -> f32 {
        f32::from_bits(self.level_bits.load(Ordering::Relaxed))
    }

    pub fn set_karaoke(&self, settings: KaraokeSettings) {
        self.karaoke_params.update(settings);
    }

    pub fn set_karaoke_dsp_bypass(&self, bypass: bool) {
        self.karaoke_params.set_dsp_bypass(bypass);
    }

    pub fn set_eq(&self, settings: EqSettings) {
        self.eq_params.update(settings);
    }

    pub fn get_cached(&self, track_id: &str) -> Option<CachedAudioEntry> {
        self.cache.lock().get(track_id)
    }

    pub async fn ensure_cached_file(
        &self,
        runtime: Arc<Runtime>,
        track_id: String,
        resolved: ResolvedStream,
    ) -> Result<CachedAudioEntry, AudioError> {
        if let Some(entry) = self.cache.lock().get(&track_id) {
            return Ok(entry);
        }
        let cache = self.cache.clone();
        let sem = self.download_sem.clone();
        runtime
            .spawn(async move {
                if let Some(entry) = cache.lock().get(&track_id) {
                    return Ok(entry);
                }
                let _permit = sem
                    .acquire()
                    .await
                    .map_err(|e| AudioError::Stream(e.to_string()))?;
                if let Some(entry) = cache.lock().get(&track_id) {
                    return Ok(entry);
                }
                download_stream_to_cache(&cache, &track_id, &resolved).await
            })
            .await
            .map_err(|e| AudioError::Stream(e.to_string()))?
    }

    pub fn set_pinned(&self, track_ids: Vec<String>) {
        self.cache.lock().set_pinned(track_ids);
    }

    pub fn try_mark_prefetch_inflight(&self, track_id: &str) -> bool {
        self.cache.lock().try_mark_inflight(track_id)
    }

    pub fn clear_prefetch_inflight(&self, track_id: &str) {
        self.cache.lock().clear_inflight(track_id);
    }

    pub fn clear_cache(&self) {
        let dir = {
            let mut guard = self.cache.lock();
            guard.entries.clear();
            guard.dir.clone()
        };
        crate::services::temp::clear_dir_files(&dir);
    }

    pub fn download_and_cache(
        &self,
        runtime: Arc<Runtime>,
        track_id: String,
        resolved: ResolvedStream,
    ) {
        let cache = self.cache.clone();
        let sem = self.download_sem.clone();
        runtime.spawn(async move {
            struct InflightGuard {
                cache: Arc<Mutex<AudioCache>>,
                track_id: String,
            }
            impl Drop for InflightGuard {
                fn drop(&mut self) {
                    self.cache.lock().clear_inflight(&self.track_id);
                }
            }
            let _guard = InflightGuard {
                cache: cache.clone(),
                track_id: track_id.clone(),
            };

            let Ok(_permit) = sem.acquire().await else {
                return;
            };
            if cache.lock().contains(&track_id) {
                return;
            }
            let _ = download_stream_to_cache(&cache, &track_id, &resolved).await;
        });
    }
}

async fn download_stream_to_cache(
    cache: &Arc<Mutex<AudioCache>>,
    track_id: &str,
    resolved: &ResolvedStream,
) -> Result<CachedAudioEntry, AudioError> {
    if let Some(existing) = cache.lock().get(track_id) {
        return Ok(existing);
    }
    let client = Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| AudioError::Stream(e.to_string()))?;

    let total_len = match resolved.content_length {
        Some(len) if len > 0 => len,
        _ => probe_content_length(&client, &resolved.url, &resolved.user_agent).await?,
    };
    if total_len == 0 {
        return Err(AudioError::Stream("empty audio stream".to_string()));
    }

    let (part_path, final_path) = {
        let c = cache.lock();
        (c.entry_path(track_id, "part"), c.entry_path(track_id, "audio"))
    };

    let chunk_count = total_len.div_ceil(CHUNK_SIZE);
    let mut file = tokio::fs::File::create(&part_path)
        .await
        .map_err(|e| AudioError::Stream(e.to_string()))?;

    for chunk_idx in 0..chunk_count {
        let start = chunk_idx * CHUNK_SIZE;
        let end = (start + CHUNK_SIZE - 1).min(total_len - 1);
        match fetch_range_with_retry(&client, &resolved.url, &resolved.user_agent, start, end).await {
            Ok(bytes) => {
                if let Err(err) = tokio::io::AsyncWriteExt::write_all(&mut file, &bytes).await {
                    let _ = tokio::fs::remove_file(&part_path).await;
                    return Err(AudioError::Stream(err.to_string()));
                }
            }
            Err(err) => {
                let _ = tokio::fs::remove_file(&part_path).await;
                return Err(err);
            }
        }
    }

    if let Err(err) = tokio::io::AsyncWriteExt::flush(&mut file).await {
        let _ = tokio::fs::remove_file(&part_path).await;
        return Err(AudioError::Stream(err.to_string()));
    }
    drop(file);

    if final_path.exists() {
        let _ = tokio::fs::remove_file(&final_path).await;
    }
    if let Err(err) = tokio::fs::rename(&part_path, &final_path).await {
        let _ = tokio::fs::remove_file(&part_path).await;
        return Err(AudioError::Stream(err.to_string()));
    }

    let entry = CachedAudioEntry {
        path: final_path,
        total_len,
        format_hint: resolved.format_hint,
        release_year: resolved.release_year.clone(),
    };
    cache.lock().insert(track_id.to_string(), entry.clone());
    Ok(entry)
}

pub struct KaraokeDspParams {
    enabled: AtomicBool,
    dsp_bypass: AtomicBool,
    method: AtomicU8,
    fallback_dsp: AtomicU8,
    vocal_reduction: AtomicU32,
    low_cut_hz: AtomicU32,
    high_cut_hz: AtomicU32,
    side_boost: AtomicU32,
    spectral_aggressiveness: AtomicU32,
    spectral_pan_tolerance: AtomicU32,
    ytm_max_duration_diff_secs: AtomicU32,
    ai_preview_dsp: AtomicBool,
}

impl KaraokeDspParams {
    pub fn new(settings: KaraokeSettings) -> Self {
        let s = settings.clamped();
        Self {
            enabled: AtomicBool::new(s.enabled),
            dsp_bypass: AtomicBool::new(false),
            method: AtomicU8::new(s.method.to_u8()),
            fallback_dsp: AtomicU8::new(s.fallback_dsp.to_u8()),
            vocal_reduction: AtomicU32::new(s.vocal_reduction.to_bits()),
            low_cut_hz: AtomicU32::new(s.low_cut_hz.to_bits()),
            high_cut_hz: AtomicU32::new(s.high_cut_hz.to_bits()),
            side_boost: AtomicU32::new(s.side_boost.to_bits()),
            spectral_aggressiveness: AtomicU32::new(s.spectral_aggressiveness.to_bits()),
            spectral_pan_tolerance: AtomicU32::new(s.spectral_pan_tolerance.to_bits()),
            ytm_max_duration_diff_secs: AtomicU32::new(s.ytm_max_duration_diff_secs),
            ai_preview_dsp: AtomicBool::new(s.ai_preview_dsp),
        }
    }

    pub fn update(&self, settings: KaraokeSettings) {
        let s = settings.clamped();
        self.enabled.store(s.enabled, Ordering::Relaxed);
        self.method.store(s.method.to_u8(), Ordering::Relaxed);
        self.fallback_dsp
            .store(s.fallback_dsp.to_u8(), Ordering::Relaxed);
        self.vocal_reduction
            .store(s.vocal_reduction.to_bits(), Ordering::Relaxed);
        self.low_cut_hz
            .store(s.low_cut_hz.to_bits(), Ordering::Relaxed);
        self.high_cut_hz
            .store(s.high_cut_hz.to_bits(), Ordering::Relaxed);
        self.side_boost
            .store(s.side_boost.to_bits(), Ordering::Relaxed);
        self.spectral_aggressiveness
            .store(s.spectral_aggressiveness.to_bits(), Ordering::Relaxed);
        self.spectral_pan_tolerance
            .store(s.spectral_pan_tolerance.to_bits(), Ordering::Relaxed);
        self.ytm_max_duration_diff_secs
            .store(s.ytm_max_duration_diff_secs, Ordering::Relaxed);
        self.ai_preview_dsp
            .store(s.ai_preview_dsp, Ordering::Relaxed);
    }

    pub fn set_dsp_bypass(&self, bypass: bool) {
        self.dsp_bypass.store(bypass, Ordering::Relaxed);
    }

    pub fn load(&self) -> KaraokeSettings {
        KaraokeSettings {
            enabled: self.enabled.load(Ordering::Relaxed),
            method: KaraokeMethod::from_u8(self.method.load(Ordering::Relaxed)),
            fallback_dsp: KaraokeDspFallback::from_u8(self.fallback_dsp.load(Ordering::Relaxed)),
            vocal_reduction: f32::from_bits(self.vocal_reduction.load(Ordering::Relaxed)),
            low_cut_hz: f32::from_bits(self.low_cut_hz.load(Ordering::Relaxed)),
            high_cut_hz: f32::from_bits(self.high_cut_hz.load(Ordering::Relaxed)),
            side_boost: f32::from_bits(self.side_boost.load(Ordering::Relaxed)),
            spectral_aggressiveness: f32::from_bits(
                self.spectral_aggressiveness.load(Ordering::Relaxed),
            ),
            spectral_pan_tolerance: f32::from_bits(
                self.spectral_pan_tolerance.load(Ordering::Relaxed),
            ),
            ytm_max_duration_diff_secs: self.ytm_max_duration_diff_secs.load(Ordering::Relaxed),
            ai_preview_dsp: self.ai_preview_dsp.load(Ordering::Relaxed),
        }
    }

    pub fn effective_dsp_method(&self, cfg: &KaraokeSettings) -> Option<KaraokeMethod> {
        if !cfg.enabled || self.dsp_bypass.load(Ordering::Relaxed) {
            return None;
        }
        Some(match cfg.method {
            KaraokeMethod::HardPhaseCancel => KaraokeMethod::HardPhaseCancel,
            KaraokeMethod::SpectralCenter => KaraokeMethod::SpectralCenter,
            KaraokeMethod::YtmInstrumental | KaraokeMethod::AiStemSeparation => {
                cfg.fallback_dsp.to_method()
            }
        })
    }
}

#[derive(Clone, Copy, Default)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Biquad {
    fn lowpass(cutoff_hz: f32, sample_rate: f32) -> Self {
        let mut s = Self::default();
        s.set_lowpass(cutoff_hz, sample_rate);
        s
    }

    fn highpass(cutoff_hz: f32, sample_rate: f32) -> Self {
        let mut s = Self::default();
        s.set_highpass(cutoff_hz, sample_rate);
        s
    }

    fn set_lowpass(&mut self, cutoff_hz: f32, sample_rate: f32) {
        let sr = sample_rate.max(8000.0);
        let fc = cutoff_hz.clamp(20.0, sr * 0.45);
        let w0 = TAU * fc / sr;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * FRAC_1_SQRT_2);
        let a0 = 1.0 + alpha;
        self.b0 = ((1.0 - cos_w0) * 0.5) / a0;
        self.b1 = (1.0 - cos_w0) / a0;
        self.b2 = self.b0;
        self.a1 = (-2.0 * cos_w0) / a0;
        self.a2 = (1.0 - alpha) / a0;
    }

    fn set_highpass(&mut self, cutoff_hz: f32, sample_rate: f32) {
        let sr = sample_rate.max(8000.0);
        let fc = cutoff_hz.clamp(20.0, sr * 0.45);
        let w0 = TAU * fc / sr;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * FRAC_1_SQRT_2);
        let a0 = 1.0 + alpha;
        self.b0 = ((1.0 + cos_w0) * 0.5) / a0;
        self.b1 = -(1.0 + cos_w0) / a0;
        self.b2 = self.b0;
        self.a1 = (-2.0 * cos_w0) / a0;
        self.a2 = (1.0 - alpha) / a0;
    }

    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }

    fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }
}

/// 4th-order Linkwitz-Riley (24 dB/oct) crossover filter formed by two cascaded 2nd-order Butterworth stages.
#[derive(Clone, Copy, Default)]
struct Lr4Filter {
    s1: Biquad,
    s2: Biquad,
    is_highpass: bool,
}

impl Lr4Filter {
    fn lowpass(cutoff_hz: f32, sample_rate: f32) -> Self {
        Self {
            s1: Biquad::lowpass(cutoff_hz, sample_rate),
            s2: Biquad::lowpass(cutoff_hz, sample_rate),
            is_highpass: false,
        }
    }

    fn highpass(cutoff_hz: f32, sample_rate: f32) -> Self {
        Self {
            s1: Biquad::highpass(cutoff_hz, sample_rate),
            s2: Biquad::highpass(cutoff_hz, sample_rate),
            is_highpass: true,
        }
    }

    fn set_cutoff(&mut self, cutoff_hz: f32, sample_rate: f32) {
        if self.is_highpass {
            self.s1.set_highpass(cutoff_hz, sample_rate);
            self.s2.set_highpass(cutoff_hz, sample_rate);
        } else {
            self.s1.set_lowpass(cutoff_hz, sample_rate);
            self.s2.set_lowpass(cutoff_hz, sample_rate);
        }
    }

    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        self.s2.process(self.s1.process(x))
    }

    fn reset(&mut self) {
        self.s1.reset();
        self.s2.reset();
    }
}

const SPECTRAL_FFT_SIZE: usize = 2048;
const SPECTRAL_HOP_SIZE: usize = 512;

struct SpectralCenterProcessor {
    fft: Arc<dyn Fft<f32>>,
    ifft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    in_l: [f32; SPECTRAL_FFT_SIZE],
    in_r: [f32; SPECTRAL_FFT_SIZE],
    hop_fill: usize,
    ola_l: [f32; SPECTRAL_FFT_SIZE],
    ola_r: [f32; SPECTRAL_FFT_SIZE],
    buf_l: Vec<Complex<f32>>,
    buf_r: Vec<Complex<f32>>,
    ready: VecDeque<(f32, f32)>,
}

impl SpectralCenterProcessor {
    fn new() -> Self {
        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(SPECTRAL_FFT_SIZE);
        let ifft = planner.plan_fft_inverse(SPECTRAL_FFT_SIZE);
        let window: Vec<f32> = (0..SPECTRAL_FFT_SIZE)
            .map(|i| 0.5 * (1.0 - (TAU * i as f32 / SPECTRAL_FFT_SIZE as f32).cos()))
            .collect();
        Self {
            fft,
            ifft,
            window,
            in_l: [0.0; SPECTRAL_FFT_SIZE],
            in_r: [0.0; SPECTRAL_FFT_SIZE],
            hop_fill: 0,
            ola_l: [0.0; SPECTRAL_FFT_SIZE],
            ola_r: [0.0; SPECTRAL_FFT_SIZE],
            buf_l: vec![Complex::new(0.0, 0.0); SPECTRAL_FFT_SIZE],
            buf_r: vec![Complex::new(0.0, 0.0); SPECTRAL_FFT_SIZE],
            ready: VecDeque::with_capacity(SPECTRAL_HOP_SIZE * 2),
        }
    }

    fn reset(&mut self) {
        self.in_l.fill(0.0);
        self.in_r.fill(0.0);
        self.hop_fill = 0;
        self.ola_l.fill(0.0);
        self.ola_r.fill(0.0);
        self.ready.clear();
    }

    fn process_frame(
        &mut self,
        l: f32,
        r: f32,
        sr: f32,
        cfg: &KaraokeSettings,
    ) -> (f32, f32) {
        let insert_idx = (SPECTRAL_FFT_SIZE - SPECTRAL_HOP_SIZE) + self.hop_fill;
        self.in_l[insert_idx] = l;
        self.in_r[insert_idx] = r;
        self.hop_fill += 1;

        if self.hop_fill >= SPECTRAL_HOP_SIZE {
            self.hop_fill = 0;
            self.process_hop(sr, cfg);
            self.in_l.copy_within(SPECTRAL_HOP_SIZE.., 0);
            self.in_r.copy_within(SPECTRAL_HOP_SIZE.., 0);
            self.in_l[(SPECTRAL_FFT_SIZE - SPECTRAL_HOP_SIZE)..].fill(0.0);
            self.in_r[(SPECTRAL_FFT_SIZE - SPECTRAL_HOP_SIZE)..].fill(0.0);
        }

        self.ready.pop_front().unwrap_or((0.0, 0.0))
    }

    fn process_hop(&mut self, sr: f32, cfg: &KaraokeSettings) {
        for i in 0..SPECTRAL_FFT_SIZE {
            let w = self.window[i];
            self.buf_l[i] = Complex::new(self.in_l[i] * w, 0.0);
            self.buf_r[i] = Complex::new(self.in_r[i] * w, 0.0);
        }
        self.fft.process(&mut self.buf_l);
        self.fft.process(&mut self.buf_r);

        let nyquist = SPECTRAL_FFT_SIZE / 2;
        let hz_per_bin = sr / SPECTRAL_FFT_SIZE as f32;
        let tol = cfg.spectral_pan_tolerance.clamp(0.0, 0.5);
        let aggr_inv = 1.0 / cfg.spectral_aggressiveness.clamp(0.5, 4.0);
        let red = cfg.vocal_reduction.clamp(0.0, 1.0);

        for k in 0..=nyquist {
            let freq = k as f32 * hz_per_bin;
            let lk = self.buf_l[k];
            let rk = self.buf_r[k];

            let (out_lk, out_rk) = if freq < cfg.low_cut_hz {
                (lk, rk)
            } else if freq <= cfg.high_cut_hz {
                let mag_l = lk.norm();
                let mag_r = rk.norm();
                let denom = mag_l * mag_r + 1e-12;
                let cos_phi = ((lk.re * rk.re + lk.im * rk.im) / denom).clamp(0.0, 1.0);
                let pan_center = 1.0 - (mag_l - mag_r).abs() / (mag_l + mag_r + 1e-12);
                let pan_floor = (1.0 - tol - 0.15).max(0.0);
                let pan_weight = ((pan_center - pan_floor) / (1.0 - pan_floor + 1e-6)).clamp(0.0, 1.0);
                let vocal_prob = (cos_phi * pan_weight).powf(aggr_inv).clamp(0.0, 1.0);

                let mid_k = (lk + rk) * 0.5;
                let side_k = (lk - rk) * 0.5;
                let out_mid = mid_k * (1.0 - red * vocal_prob);
                let reverb_damp = 1.0 - 0.35 * red * vocal_prob * vocal_prob * vocal_prob;
                let out_side = side_k * (cfg.side_boost * reverb_damp);
                (out_mid + out_side, out_mid - out_side)
            } else {
                let mid_k = (lk + rk) * 0.5;
                let side_k = (lk - rk) * 0.5;
                let out_mid = mid_k * (1.0 - red * 0.75);
                let out_side = side_k * cfg.side_boost;
                (out_mid + out_side, out_mid - out_side)
            };

            self.buf_l[k] = out_lk;
            self.buf_r[k] = out_rk;
            if k > 0 && k < nyquist {
                self.buf_l[SPECTRAL_FFT_SIZE - k] = out_lk.conj();
                self.buf_r[SPECTRAL_FFT_SIZE - k] = out_rk.conj();
            }
        }

        self.ifft.process(&mut self.buf_l);
        self.ifft.process(&mut self.buf_r);

        // COLA factor for 75% overlap with analysis+synthesis Hann window = 1.5.
        let norm = 1.0 / (1.5 * SPECTRAL_FFT_SIZE as f32);
        for i in 0..SPECTRAL_FFT_SIZE {
            let w = self.window[i] * norm;
            self.ola_l[i] += self.buf_l[i].re * w;
            self.ola_r[i] += self.buf_r[i].re * w;
        }

        for i in 0..SPECTRAL_HOP_SIZE {
            self.ready.push_back((
                self.ola_l[i].clamp(-1.0, 1.0),
                self.ola_r[i].clamp(-1.0, 1.0),
            ));
        }

        self.ola_l.copy_within(SPECTRAL_HOP_SIZE.., 0);
        self.ola_r.copy_within(SPECTRAL_HOP_SIZE.., 0);
        self.ola_l[(SPECTRAL_FFT_SIZE - SPECTRAL_HOP_SIZE)..].fill(0.0);
        self.ola_r[(SPECTRAL_FFT_SIZE - SPECTRAL_HOP_SIZE)..].fill(0.0);
    }
}

struct KaraokeSource<S> {
    inner: S,
    params: Arc<KaraokeDspParams>,
    lr_low_lp: Lr4Filter,
    lr_low_hp: Lr4Filter,
    lr_high_lp: Lr4Filter,
    lr_high_hp: Lr4Filter,
    cached_sr: f32,
    cached_low_hz: f32,
    cached_high_hz: f32,
    ema_l: f32,
    ema_r: f32,
    spectral: SpectralCenterProcessor,
    last_method: Option<KaraokeMethod>,
    pending_right: Option<f32>,
}

impl<S: Source<Item = f32>> KaraokeSource<S> {
    fn new(inner: S, params: Arc<KaraokeDspParams>) -> Self {
        let sr = (inner.sample_rate().get() as f32).max(8000.0);
        let cfg = params.load();
        Self {
            inner,
            params,
            lr_low_lp: Lr4Filter::lowpass(cfg.low_cut_hz, sr),
            lr_low_hp: Lr4Filter::highpass(cfg.low_cut_hz, sr),
            lr_high_lp: Lr4Filter::lowpass(cfg.high_cut_hz, sr),
            lr_high_hp: Lr4Filter::highpass(cfg.high_cut_hz, sr),
            cached_sr: sr,
            cached_low_hz: cfg.low_cut_hz,
            cached_high_hz: cfg.high_cut_hz,
            ema_l: 0.0,
            ema_r: 0.0,
            spectral: SpectralCenterProcessor::new(),
            last_method: None,
            pending_right: None,
        }
    }

    fn reset_dsp_state(&mut self) {
        self.lr_low_lp.reset();
        self.lr_low_hp.reset();
        self.lr_high_lp.reset();
        self.lr_high_hp.reset();
        self.ema_l = 0.0;
        self.ema_r = 0.0;
        self.spectral.reset();
    }
}

impl<S: Source<Item = f32>> Iterator for KaraokeSource<S> {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if let Some(r) = self.pending_right.take() {
            return Some(r);
        }
        if self.inner.channels().get() != 2 {
            return self.inner.next();
        }
        // Always consume stereo frames in (L, R) pairs to preserve parity across live toggles.
        let l = self.inner.next()?;
        let r = match self.inner.next() {
            Some(v) => v,
            None => return Some(l),
        };

        let cfg = self.params.load();
        let active_method = self.params.effective_dsp_method(&cfg);
        if active_method != self.last_method {
            self.reset_dsp_state();
            self.last_method = active_method;
        }

        let Some(method) = active_method else {
            self.pending_right = Some(r);
            return Some(l);
        };

        let sr = (self.inner.sample_rate().get() as f32).max(8000.0);
        let (out_l, out_r) = match method {
            KaraokeMethod::HardPhaseCancel => {
                if (sr - self.cached_sr).abs() > 1.0
                    || (cfg.low_cut_hz - self.cached_low_hz).abs() > 0.5
                    || (cfg.high_cut_hz - self.cached_high_hz).abs() > 0.5
                {
                    self.lr_low_lp.set_cutoff(cfg.low_cut_hz, sr);
                    self.lr_low_hp.set_cutoff(cfg.low_cut_hz, sr);
                    self.lr_high_lp.set_cutoff(cfg.high_cut_hz, sr);
                    self.lr_high_hp.set_cutoff(cfg.high_cut_hz, sr);
                    self.cached_sr = sr;
                    self.cached_low_hz = cfg.low_cut_hz;
                    self.cached_high_hz = cfg.high_cut_hz;
                }

                let ema_alpha = 1.0 / (sr * 0.25);
                self.ema_l += ema_alpha * (l.abs() - self.ema_l);
                self.ema_r += ema_alpha * (r.abs() - self.ema_r);
                let (g_l, g_r) = if self.ema_l > 1e-4 && self.ema_r > 1e-4 {
                    let ratio = (self.ema_l / self.ema_r).clamp(0.75, 1.33);
                    let root = ratio.sqrt();
                    (1.0 / root, root)
                } else {
                    (1.0, 1.0)
                };

                let lb = l * g_l;
                let rb = r * g_r;
                let mid = 0.5 * (lb + rb);
                let side = 0.5 * (lb - rb);

                let mid_bass = self.lr_low_lp.process(mid);
                let above_bass = self.lr_low_hp.process(mid);
                let mid_vocal = self.lr_high_lp.process(above_bass);
                let mid_high = self.lr_high_hp.process(above_bass);

                let new_mid = mid_bass
                    + mid_vocal * (1.0 - cfg.vocal_reduction)
                    + mid_high * (1.0 - cfg.vocal_reduction * 0.90);

                let side_scaled = side * cfg.side_boost;
                (
                    (new_mid + side_scaled).clamp(-1.0, 1.0),
                    (new_mid - side_scaled).clamp(-1.0, 1.0),
                )
            }
            KaraokeMethod::SpectralCenter => self.spectral.process_frame(l, r, sr, &cfg),
            KaraokeMethod::YtmInstrumental | KaraokeMethod::AiStemSeparation => (l, r),
        };

        self.pending_right = Some(out_r);
        Some(out_l)
    }
}

impl<S: Source<Item = f32>> Source for KaraokeSource<S> {
    fn current_span_len(&self) -> Option<usize> {
        self.inner.current_span_len()
    }

    fn channels(&self) -> rodio::ChannelCount {
        self.inner.channels()
    }

    fn sample_rate(&self) -> rodio::SampleRate {
        self.inner.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), rodio::source::SeekError> {
        self.reset_dsp_state();
        self.pending_right = None;
        self.inner.try_seek(pos)
    }
}

struct AudioLevelSource<S> {
    inner: S,
    level_bits: Arc<AtomicU32>,
    sq_sum: f32,
    peak: f32,
    count: u32,
}

impl<S> AudioLevelSource<S> {
    fn new(inner: S, level_bits: Arc<AtomicU32>) -> Self {
        Self {
            inner,
            level_bits,
            sq_sum: 0.0,
            peak: 0.0,
            count: 0,
        }
    }
}

impl<S: Iterator<Item = f32>> Iterator for AudioLevelSource<S> {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        let sample = self.inner.next()?;
        let abs = sample.abs();
        self.sq_sum += sample * sample;
        if abs > self.peak {
            self.peak = abs;
        }
        self.count += 1;
        if self.count >= 1024 {
            let rms = (self.sq_sum / self.count as f32).sqrt();
            // Combine RMS and peak for punchy yet smooth beat response.
            let energy = (rms * 1.85 + self.peak * 0.45).clamp(0.0, 1.0);
            self.level_bits.store(energy.to_bits(), Ordering::Relaxed);
            self.sq_sum = 0.0;
            self.peak *= 0.4;
            self.count = 0;
        }
        Some(sample)
    }
}

pub struct EqDspParams {
    version: AtomicU64,
    settings: Mutex<EqSettings>,
}

impl EqDspParams {
    pub fn new(settings: EqSettings) -> Self {
        Self {
            version: AtomicU64::new(1),
            settings: Mutex::new(settings.clamped()),
        }
    }

    pub fn update(&self, settings: EqSettings) {
        *self.settings.lock() = settings.clamped();
        self.version.fetch_add(1, Ordering::Release);
    }

    fn snapshot(&self) -> (u64, EqSettings) {
        let v = self.version.load(Ordering::Acquire);
        let s = *self.settings.lock();
        (v, s)
    }
}

#[derive(Clone, Copy, Default)]
struct EqBiquadCoeffs {
    active: bool,
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl EqBiquadCoeffs {
    fn design(band_idx: usize, freq_hz: f32, gain_db: f32, sample_rate: u32) -> Self {
        if gain_db.abs() < 0.05 || sample_rate == 0 {
            return Self::default();
        }
        let sr = sample_rate as f32;
        let w0 = TAU * freq_hz / sr;
        if w0 <= 0.0 || w0 >= std::f32::consts::PI - 0.02 {
            return Self::default();
        }
        let a_lin = 10.0f32.powf(gain_db.clamp(-12.0, 12.0) / 40.0);
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();

        let (b0, b1, b2, a0, a1, a2) = if band_idx == 0 {
            // Low-shelf (S = 1.0)
            let alpha = sin_w0 * FRAC_1_SQRT_2;
            let two_sqrt_a_alpha = 2.0 * a_lin.sqrt() * alpha;
            (
                a_lin * ((a_lin + 1.0) - (a_lin - 1.0) * cos_w0 + two_sqrt_a_alpha),
                2.0 * a_lin * ((a_lin - 1.0) - (a_lin + 1.0) * cos_w0),
                a_lin * ((a_lin + 1.0) - (a_lin - 1.0) * cos_w0 - two_sqrt_a_alpha),
                (a_lin + 1.0) + (a_lin - 1.0) * cos_w0 + two_sqrt_a_alpha,
                -2.0 * ((a_lin - 1.0) + (a_lin + 1.0) * cos_w0),
                (a_lin + 1.0) + (a_lin - 1.0) * cos_w0 - two_sqrt_a_alpha,
            )
        } else if band_idx + 1 == EQ_BAND_FREQS.len() {
            // High-shelf (S = 1.0)
            let alpha = sin_w0 * FRAC_1_SQRT_2;
            let two_sqrt_a_alpha = 2.0 * a_lin.sqrt() * alpha;
            (
                a_lin * ((a_lin + 1.0) + (a_lin - 1.0) * cos_w0 + two_sqrt_a_alpha),
                -2.0 * a_lin * ((a_lin - 1.0) + (a_lin + 1.0) * cos_w0),
                a_lin * ((a_lin + 1.0) + (a_lin - 1.0) * cos_w0 - two_sqrt_a_alpha),
                (a_lin + 1.0) - (a_lin - 1.0) * cos_w0 + two_sqrt_a_alpha,
                2.0 * ((a_lin - 1.0) - (a_lin + 1.0) * cos_w0),
                (a_lin + 1.0) - (a_lin - 1.0) * cos_w0 - two_sqrt_a_alpha,
            )
        } else {
            // Peaking EQ (Q = 1.41)
            let q = 1.41f32;
            let alpha = sin_w0 / (2.0 * q);
            (
                1.0 + alpha * a_lin,
                -2.0 * cos_w0,
                1.0 - alpha * a_lin,
                1.0 + alpha / a_lin,
                -2.0 * cos_w0,
                1.0 - alpha / a_lin,
            )
        };

        if a0.abs() < 1e-8 {
            return Self::default();
        }
        Self {
            active: true,
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
        }
    }

    #[inline]
    fn process(&self, z: &mut [f32; 2], x: f32) -> f32 {
        if !self.active {
            return x;
        }
        let y = self.b0 * x + z[0];
        z[0] = self.b1 * x - self.a1 * y + z[1];
        z[1] = self.b2 * x - self.a2 * y;
        y
    }
}

pub struct EqSource<S> {
    inner: S,
    params: Arc<EqDspParams>,
    last_version: u64,
    sample_rate: u32,
    channels: usize,
    channel_idx: usize,
    enabled: bool,
    coeffs: [EqBiquadCoeffs; 10],
    states: Vec<[[f32; 2]; 10]>,
}

impl<S: Source<Item = f32>> EqSource<S> {
    pub fn new(inner: S, params: Arc<EqDspParams>) -> Self {
        let channels = (inner.channels().get() as usize).clamp(1, 8);
        let sample_rate = inner.sample_rate().get().max(8000);
        let mut me = Self {
            inner,
            params,
            last_version: 0,
            sample_rate,
            channels,
            channel_idx: 0,
            enabled: false,
            coeffs: [EqBiquadCoeffs::default(); 10],
            states: vec![[[0.0; 2]; 10]; channels],
        };
        me.sync_coeffs(sample_rate, true);
        me
    }

    fn sync_coeffs(&mut self, sr: u32, force: bool) {
        let ver = self.params.version.load(Ordering::Relaxed);
        if !force && ver == self.last_version && sr == self.sample_rate {
            return;
        }
        let (snap_ver, cfg) = self.params.snapshot();
        self.last_version = snap_ver;
        self.sample_rate = sr;
        self.enabled = cfg.enabled;
        for i in 0..EQ_BAND_FREQS.len() {
            self.coeffs[i] = EqBiquadCoeffs::design(i, EQ_BAND_FREQS[i], cfg.bands_db[i], sr);
        }
    }
}

impl<S: Source<Item = f32>> Iterator for EqSource<S> {
    type Item = f32;

    fn next(&mut self) -> Option<Self::Item> {
        let sample = self.inner.next()?;
        let ch = self.channel_idx;
        if ch == 0 {
            let sr = self.inner.sample_rate().get().max(8000);
            self.sync_coeffs(sr, false);
        }
        self.channel_idx = (ch + 1) % self.channels;
        if !self.enabled {
            return Some(sample);
        }
        let ch_states = &mut self.states[ch];
        let mut x = sample;
        for (band, coeffs) in self.coeffs.iter().enumerate() {
            x = coeffs.process(&mut ch_states[band], x);
        }
        Some(x.clamp(-1.0, 1.0))
    }
}

impl<S: Source<Item = f32>> Source for EqSource<S> {
    fn current_span_len(&self) -> Option<usize> {
        self.inner.current_span_len()
    }

    fn channels(&self) -> rodio::ChannelCount {
        self.inner.channels()
    }

    fn sample_rate(&self) -> rodio::SampleRate {
        self.inner.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), rodio::source::SeekError> {
        for ch in &mut self.states {
            for z in ch {
                *z = [0.0, 0.0];
            }
        }
        self.channel_idx = 0;
        self.inner.try_seek(pos)
    }
}

impl<S: Source<Item = f32>> Source for AudioLevelSource<S> {
    fn current_span_len(&self) -> Option<usize> {
        self.inner.current_span_len()
    }

    fn channels(&self) -> rodio::ChannelCount {
        self.inner.channels()
    }

    fn sample_rate(&self) -> rodio::SampleRate {
        self.inner.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), rodio::source::SeekError> {
        self.inner.try_seek(pos)
    }
}

struct ActivePlayback {
    track_id: String,
    duration_ms: u64,
    is_paused: bool,
    crossfade_triggered: bool,
}

struct FadeOutPlayer {
    player: Player,
    started_at: Instant,
    duration: Duration,
    start_volume: f32,
}

struct FadeInState {
    started_at: Instant,
    duration: Duration,
}

fn crossfade_duration(intensity: f32) -> Duration {
    let clamped = intensity.clamp(0.10, 1.00);
    Duration::from_millis((1000.0 + clamped * 11_000.0) as u64)
}

fn run_audio_worker(
    rx: Receiver<AudioCommand>,
    runtime: Arc<Runtime>,
    event_tx: UnboundedSender<AudioEvent>,
    level_bits: Arc<AtomicU32>,
    karaoke_params: Arc<KaraokeDspParams>,
    eq_params: Arc<EqDspParams>,
) {
    let mut device_sink: Option<MixerDeviceSink> = None;
    let mut player: Option<Player> = None;
    let mut active: Option<ActivePlayback> = None;
    let mut fading_out: Option<FadeOutPlayer> = None;
    let mut fade_in: Option<FadeInState> = None;
    let mut volume: f32 = 0.85;
    let mut crossfade_enabled = false;
    let mut crossfade_intensity: f32 = 0.50;
    let mut power_guard = crate::services::power::PlaybackPowerGuard::new();

    loop {
        let timeout = if fading_out.is_some() || fade_in.is_some() {
            Duration::from_millis(45)
        } else {
            match &active {
                Some(state) if !state.is_paused => Duration::from_millis(90),
                _ => Duration::from_secs(60),
            }
        };

        let first_cmd = match rx.recv_timeout(timeout) {
            Ok(cmd) => Some(cmd),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => break,
        };

        // Drain queued commands and drop superseded Play* commands when skipping tracks rapidly.
        let mut batch: Vec<AudioCommand> = Vec::new();
        if let Some(cmd) = first_cmd {
            batch.push(cmd);
            while let Ok(next_cmd) = rx.try_recv() {
                batch.push(next_cmd);
            }
        }
        let last_superseding_idx = batch.iter().rposition(|c| {
            matches!(
                c,
                AudioCommand::Shutdown
                    | AudioCommand::Stop
                    | AudioCommand::PlayUrl { .. }
                    | AudioCommand::PlayUrlAt { .. }
                    | AudioCommand::PlayFile { .. }
                    | AudioCommand::PlayFileAt { .. }
            )
        });

        let mut shutdown_now = false;
        for (idx, cmd) in batch.into_iter().enumerate() {
            let is_play = matches!(
                cmd,
                AudioCommand::PlayUrl { .. }
                    | AudioCommand::PlayUrlAt { .. }
                    | AudioCommand::PlayFile { .. }
                    | AudioCommand::PlayFileAt { .. }
            );
            if is_play && last_superseding_idx.is_some_and(|last| idx < last) {
                continue;
            }
            match cmd {
                AudioCommand::Shutdown => {
                    if let Some(p) = player.take() {
                        p.stop();
                    }
                    if let Some(fo) = fading_out.take() {
                        fo.player.stop();
                    }
                    shutdown_now = true;
                    break;
                }
                AudioCommand::SetVolume(v) => {
                    volume = v.clamp(0.0, 1.0);
                    if let Some(p) = &player
                        && fade_in.is_none()
                    {
                        p.set_volume(volume);
                    }
                }
                AudioCommand::SetCrossfade { enabled, intensity } => {
                    crossfade_enabled = enabled;
                    crossfade_intensity = intensity.clamp(0.10, 1.00);
                }
                AudioCommand::Pause => {
                    if let (Some(p), Some(state)) = (&player, &mut active) {
                        p.pause();
                        state.is_paused = true;
                        if let Some(fo) = fading_out.take() {
                            fo.player.stop();
                        }
                        level_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
                        let _ = event_tx.send(AudioEvent::Paused {
                            track_id: state.track_id.clone(),
                        });
                    }
                }
                AudioCommand::Resume => {
                    if let (Some(p), Some(state)) = (&player, &mut active) {
                        p.play();
                        state.is_paused = false;
                        let _ = event_tx.send(AudioEvent::Playing {
                            track_id: state.track_id.clone(),
                        });
                    }
                }
                AudioCommand::TogglePlayPause => {
                    if let (Some(p), Some(state)) = (&player, &mut active) {
                        if state.is_paused {
                            p.play();
                            state.is_paused = false;
                            let _ = event_tx.send(AudioEvent::Playing {
                                track_id: state.track_id.clone(),
                            });
                        } else {
                            p.pause();
                            state.is_paused = true;
                            if let Some(fo) = fading_out.take() {
                                fo.player.stop();
                            }
                            level_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
                            let _ = event_tx.send(AudioEvent::Paused {
                                track_id: state.track_id.clone(),
                            });
                        }
                    }
                }
                AudioCommand::Seek(pos) => {
                    if let (Some(p), Some(state)) = (&player, &mut active) {
                        if let Err(err) = p.try_seek(pos) {
                            let msg = AudioError::Seek(err.to_string()).to_string();
                            tracing::error!("{msg}");
                            let _ = event_tx.send(AudioEvent::Error(msg));
                        } else {
                            let pos_ms = pos.as_millis() as u64;
                            let cf_ms = crossfade_duration(crossfade_intensity).as_millis() as u64;
                            if state.duration_ms.saturating_sub(pos_ms) > cf_ms + 500 {
                                state.crossfade_triggered = false;
                            }
                            let _ = event_tx.send(AudioEvent::Progress {
                                track_id: state.track_id.clone(),
                                position_ms: pos_ms,
                                duration_ms: state.duration_ms,
                            });
                        }
                    }
                }
                AudioCommand::Stop => {
                    if let Some(p) = player.take() {
                        p.stop();
                    }
                    if let Some(fo) = fading_out.take() {
                        fo.player.stop();
                    }
                    fade_in = None;
                    active = None;
                    level_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
                }
                AudioCommand::PlayUrl {
                    track_id,
                    url,
                    user_agent,
                    content_length,
                    format_hint,
                    duration_secs,
                    crossfade_in,
                } => {
                    tracing::info!("opening audio stream for {track_id}");
                    let open_res = open_chunked_decoder(
                        runtime.clone(),
                        url,
                        user_agent,
                        content_length,
                        format_hint,
                    );
                    start_playback_from_result(
                        open_res,
                        track_id,
                        duration_secs,
                        crossfade_in,
                        None,
                        false,
                        Some(false),
                        crossfade_enabled,
                        crossfade_intensity,
                        volume,
                        &mut device_sink,
                        &mut player,
                        &mut fading_out,
                        &mut fade_in,
                        &mut active,
                        &level_bits,
                        &karaoke_params,
                        &eq_params,
                        &event_tx,
                    );
                }
                AudioCommand::PlayUrlAt {
                    track_id,
                    url,
                    user_agent,
                    content_length,
                    format_hint,
                    duration_secs,
                    start_pos,
                    start_paused,
                    bypass_dsp,
                } => {
                    tracing::info!("swapping audio stream for {track_id} at {:?}", start_pos);
                    let open_res = open_chunked_decoder(
                        runtime.clone(),
                        url,
                        user_agent,
                        content_length,
                        format_hint,
                    );
                    start_playback_from_result(
                        open_res,
                        track_id,
                        duration_secs,
                        false,
                        Some(start_pos),
                        start_paused,
                        Some(bypass_dsp),
                        crossfade_enabled,
                        crossfade_intensity,
                        volume,
                        &mut device_sink,
                        &mut player,
                        &mut fading_out,
                        &mut fade_in,
                        &mut active,
                        &level_bits,
                        &karaoke_params,
                        &eq_params,
                        &event_tx,
                    );
                }
                AudioCommand::PlayFile {
                    track_id,
                    path,
                    total_len,
                    format_hint,
                    duration_secs,
                    crossfade_in,
                } => {
                    tracing::info!("opening cached audio file for {track_id}");
                    let open_res = open_file_decoder(path, total_len, format_hint);
                    start_playback_from_result(
                        open_res,
                        track_id,
                        duration_secs,
                        crossfade_in,
                        None,
                        false,
                        Some(false),
                        crossfade_enabled,
                        crossfade_intensity,
                        volume,
                        &mut device_sink,
                        &mut player,
                        &mut fading_out,
                        &mut fade_in,
                        &mut active,
                        &level_bits,
                        &karaoke_params,
                        &eq_params,
                        &event_tx,
                    );
                }
                AudioCommand::PlayFileAt {
                    track_id,
                    path,
                    total_len,
                    format_hint,
                    duration_secs,
                    start_pos,
                    start_paused,
                    bypass_dsp,
                } => {
                    tracing::info!("swapping audio file for {track_id} at {:?}", start_pos);
                    let open_res = open_file_decoder(path, total_len, format_hint);
                    start_playback_from_result(
                        open_res,
                        track_id,
                        duration_secs,
                        false,
                        Some(start_pos),
                        start_paused,
                        Some(bypass_dsp),
                        crossfade_enabled,
                        crossfade_intensity,
                        volume,
                        &mut device_sink,
                        &mut player,
                        &mut fading_out,
                        &mut fade_in,
                        &mut active,
                        &level_bits,
                        &karaoke_params,
                        &eq_params,
                        &event_tx,
                    );
                }
            }
        }
        if shutdown_now {
            break;
        }

        if let (Some(p), Some(fi)) = (&player, &fade_in) {
            let t = (fi.started_at.elapsed().as_secs_f32() / fi.duration.as_secs_f32().max(0.05))
                .clamp(0.0, 1.0);
            let gain = (t * std::f32::consts::FRAC_PI_2).sin();
            p.set_volume(volume * gain);
            if t >= 1.0 {
                p.set_volume(volume);
                fade_in = None;
            }
        }

        if let Some(fo) = &fading_out {
            let t = (fo.started_at.elapsed().as_secs_f32() / fo.duration.as_secs_f32().max(0.05))
                .clamp(0.0, 1.0);
            let gain = (t * std::f32::consts::FRAC_PI_2).cos();
            fo.player.set_volume(fo.start_volume * gain);
            if (t >= 1.0 || fo.player.empty())
                && let Some(done_fo) = fading_out.take()
            {
                done_fo.player.stop();
            }
        }

        if let (Some(p), Some(state)) = (&player, &mut active) {
            if p.empty() {
                let ended_id = state.track_id.clone();
                active = None;
                fade_in = None;
                level_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
                let _ = event_tx.send(AudioEvent::TrackEnded { track_id: ended_id });
            } else if !state.is_paused {
                let pos_ms = p.get_pos().as_millis() as u64;
                let cf_ms = crossfade_duration(crossfade_intensity).as_millis() as u64;
                if crossfade_enabled
                    && !state.crossfade_triggered
                    && state.duration_ms > cf_ms.saturating_mul(2)
                    && state.duration_ms.saturating_sub(pos_ms) <= cf_ms
                {
                    state.crossfade_triggered = true;
                    let _ = event_tx.send(AudioEvent::CrossfadeNext {
                        track_id: state.track_id.clone(),
                    });
                }
                let _ = event_tx.send(AudioEvent::Progress {
                    track_id: state.track_id.clone(),
                    position_ms: pos_ms,
                    duration_ms: state.duration_ms,
                });
            }
        }

        let is_actively_playing =
            active.as_ref().is_some_and(|s| !s.is_paused) || fading_out.is_some();
        power_guard.set_playing(is_actively_playing);
    }
    power_guard.set_playing(false);
}

struct ChunkStore {
    file: File,
    temp_path: PathBuf,
    downloaded: Vec<bool>,
    inflight: Vec<bool>,
    total_len: u64,
    url: String,
    user_agent: String,
    client: Client,
}

impl Drop for ChunkStore {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.temp_path);
    }
}

/// Bounded HTTP Range reader using 512 KB chunks because YouTube CDN returns 403 for unbounded GETs.
struct ChunkedRangeReader {
    store: Arc<Mutex<ChunkStore>>,
    runtime: Arc<Runtime>,
    cursor: u64,
    total_len: u64,
}

impl ChunkedRangeReader {
    fn open(
        runtime: Arc<Runtime>,
        url: String,
        user_agent: String,
        content_length: Option<u64>,
    ) -> Result<Self, AudioError> {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| AudioError::Stream(e.to_string()))?;

        let total_len = match content_length {
            Some(len) if len > 0 => len,
            _ => runtime.block_on(probe_content_length(&client, &url, &user_agent))?,
        };

        let chunk_count = total_len.div_ceil(CHUNK_SIZE) as usize;
        let seq = STREAM_SEQ.fetch_add(1, Ordering::Relaxed);
        let temp_path =
            std::env::temp_dir().join(format!("echo-stream-{}-{seq}.tmp", std::process::id()));
        let file = OpenOptions::new()
            .create(true)
            .truncate(true)
            .read(true)
            .write(true)
            .open(&temp_path)
            .map_err(|e| AudioError::Stream(e.to_string()))?;
        file.set_len(total_len)
            .map_err(|e| AudioError::Stream(e.to_string()))?;

        let store = Arc::new(Mutex::new(ChunkStore {
            file,
            temp_path,
            downloaded: vec![false; chunk_count],
            inflight: vec![false; chunk_count],
            total_len,
            url,
            user_agent,
            client,
        }));

        let reader = Self {
            store,
            runtime,
            cursor: 0,
            total_len,
        };
        if total_len > 0 {
            reader.ensure_chunk(0)?;
        }
        Ok(reader)
    }

    fn ensure_chunk(&self, chunk_idx: usize) -> Result<(), AudioError> {
        let (url, user_agent, client, start, end) = {
            let mut store = self.store.lock();
            if chunk_idx >= store.downloaded.len() || store.downloaded[chunk_idx] {
                return Ok(());
            }
            let start = (chunk_idx as u64) * CHUNK_SIZE;
            let end = (start + CHUNK_SIZE - 1).min(store.total_len - 1);
            store.inflight[chunk_idx] = true;
            (
                store.url.clone(),
                store.user_agent.clone(),
                store.client.clone(),
                start,
                end,
            )
        };

        let bytes = self
            .runtime
            .block_on(fetch_range_with_retry(&client, &url, &user_agent, start, end));

        let mut store = self.store.lock();
        store.inflight[chunk_idx] = false;
        let bytes = bytes?;
        store
            .file
            .seek(SeekFrom::Start(start))
            .and_then(|_| store.file.write_all(&bytes))
            .map_err(|e| AudioError::Stream(e.to_string()))?;
        store.downloaded[chunk_idx] = true;
        Ok(())
    }

    fn prefetch_next_async(&self, chunk_idx: usize) {
        let (url, user_agent, client, start, end) = {
            let mut store = self.store.lock();
            if chunk_idx >= store.downloaded.len()
                || store.downloaded[chunk_idx]
                || store.inflight[chunk_idx]
            {
                return;
            }
            store.inflight[chunk_idx] = true;
            let start = (chunk_idx as u64) * CHUNK_SIZE;
            let end = (start + CHUNK_SIZE - 1).min(store.total_len - 1);
            (
                store.url.clone(),
                store.user_agent.clone(),
                store.client.clone(),
                start,
                end,
            )
        };

        let store_ref = self.store.clone();
        self.runtime.spawn(async move {
            let res = fetch_range_with_retry(&client, &url, &user_agent, start, end).await;
            let mut store = store_ref.lock();
            store.inflight[chunk_idx] = false;
            if let Ok(bytes) = res
                && store.file.seek(SeekFrom::Start(start)).is_ok()
                && store.file.write_all(&bytes).is_ok()
            {
                store.downloaded[chunk_idx] = true;
            }
        });
    }
}

impl Read for ChunkedRangeReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() || self.cursor >= self.total_len {
            return Ok(0);
        }

        let chunk_idx = (self.cursor / CHUNK_SIZE) as usize;
        if let Err(err) = self.ensure_chunk(chunk_idx) {
            tracing::error!("chunk read error at offset {}: {err}", self.cursor);
            return Err(io::Error::other(err.to_string()));
        }
        self.prefetch_next_async(chunk_idx + 1);

        let chunk_end = ((chunk_idx as u64 + 1) * CHUNK_SIZE).min(self.total_len);
        let max_read = (chunk_end - self.cursor).min(buf.len() as u64) as usize;

        let mut store = self.store.lock();
        store.file.seek(SeekFrom::Start(self.cursor))?;
        let read_bytes = store.file.read(&mut buf[..max_read])?;
        self.cursor += read_bytes as u64;
        Ok(read_bytes)
    }
}

impl Seek for ChunkedRangeReader {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        let next = match pos {
            SeekFrom::Start(offset) => offset as i64,
            SeekFrom::Current(delta) => self.cursor as i64 + delta,
            SeekFrom::End(delta) => self.total_len as i64 + delta,
        };
        if next < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "cannot seek before start of stream",
            ));
        }
        self.cursor = (next as u64).min(self.total_len);
        Ok(self.cursor)
    }
}

async fn probe_content_length(
    client: &Client,
    url: &str,
    user_agent: &str,
) -> Result<u64, AudioError> {
    let resp = client
        .get(url)
        .header(reqwest::header::USER_AGENT, user_agent)
        .header(reqwest::header::RANGE, "bytes=0-0")
        .send()
        .await
        .map_err(|e| AudioError::Stream(e.to_string()))?;

    if !resp.status().is_success() {
        return Err(AudioError::Stream(format!(
            "stream probe returned HTTP {}",
            resp.status()
        )));
    }

    resp.headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(parse_content_range_total)
        .ok_or_else(|| AudioError::Stream("missing Content-Range length on probe".to_string()))
}

async fn fetch_range_with_retry(
    client: &Client,
    url: &str,
    user_agent: &str,
    start: u64,
    end: u64,
) -> Result<Vec<u8>, AudioError> {
    let range_header = format!("bytes={start}-{end}");
    const BACKOFF_MS: [u64; 3] = [200, 500, 1000];
    let mut last_err = String::new();

    for attempt in 0..4 {
        if attempt > 0 {
            let delay_ms = BACKOFF_MS[(attempt - 1).min(BACKOFF_MS.len() - 1)];
            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
        }
        match client
            .get(url)
            .header(reqwest::header::USER_AGENT, user_agent)
            .header(reqwest::header::RANGE, &range_header)
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => match resp.bytes().await {
                Ok(bytes) => return Ok(bytes.to_vec()),
                Err(err) => last_err = err.to_string(),
            },
            Ok(resp) => {
                last_err = format!("HTTP {} for range {range_header}", resp.status());
            }
            Err(err) => {
                last_err = err.to_string();
            }
        }
    }

    Err(AudioError::Stream(if last_err.is_empty() {
        "range fetch failed".to_string()
    } else {
        last_err
    }))
}

#[allow(clippy::too_many_arguments)]
fn start_playback_from_result<R: Read + Seek + Send + Sync + 'static>(
    open_res: Result<Decoder<BufReader<R>>, AudioError>,
    track_id: String,
    duration_secs: u32,
    crossfade_in: bool,
    start_pos: Option<Duration>,
    start_paused: bool,
    bypass_dsp: Option<bool>,
    crossfade_enabled: bool,
    crossfade_intensity: f32,
    volume: f32,
    device_sink: &mut Option<MixerDeviceSink>,
    player: &mut Option<Player>,
    fading_out: &mut Option<FadeOutPlayer>,
    fade_in: &mut Option<FadeInState>,
    active: &mut Option<ActivePlayback>,
    level_bits: &Arc<AtomicU32>,
    karaoke_params: &Arc<KaraokeDspParams>,
    eq_params: &Arc<EqDspParams>,
    event_tx: &UnboundedSender<AudioEvent>,
) {
    let should_crossfade = crossfade_enabled
        && crossfade_in
        && start_pos.is_none()
        && player.is_some()
        && active.as_ref().is_some_and(|a| !a.is_paused);

    if !should_crossfade {
        if let Some(p) = player.take() {
            p.stop();
        }
        if let Some(fo) = fading_out.take() {
            fo.player.stop();
        }
        *fade_in = None;
        *active = None;
        level_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
        let _ = event_tx.send(AudioEvent::Buffering {
            track_id: track_id.clone(),
        });
    }

    if device_sink.is_none() {
        match DeviceSinkBuilder::open_default_sink() {
            Ok(mut sink) => {
                sink.log_on_drop(false);
                *device_sink = Some(sink);
            }
            Err(err) => {
                let msg = AudioError::Device(err.to_string()).to_string();
                tracing::error!("{msg}");
                let _ = event_tx.send(AudioEvent::Error(msg));
                return;
            }
        }
    }

    let Some(sink) = device_sink.as_ref() else {
        return;
    };

    match open_res {
        Ok(source) => {
            if let Some(bypass) = bypass_dsp {
                karaoke_params.set_dsp_bypass(bypass);
            }

            let duration_ms = source
                .total_duration()
                .map(|d| d.as_millis() as u64)
                .unwrap_or_else(|| u64::from(duration_secs) * 1000);

            let fade_dur = if crossfade_in {
                crossfade_duration(crossfade_intensity)
            } else {
                Duration::from_millis(650)
            };

            if should_crossfade {
                if let Some(prev_fo) = fading_out.take() {
                    prev_fo.player.stop();
                }
                if let Some(old_p) = player.take() {
                    *fading_out = Some(FadeOutPlayer {
                        player: old_p,
                        started_at: Instant::now(),
                        duration: fade_dur,
                        start_volume: volume,
                    });
                }
            }

            let new_player = Player::connect_new(sink.mixer());
            if start_paused {
                new_player.pause();
            }
            if should_crossfade {
                new_player.set_volume(0.0);
                *fade_in = Some(FadeInState {
                    started_at: Instant::now(),
                    duration: fade_dur,
                });
            } else {
                new_player.set_volume(volume);
                *fade_in = None;
            }
            new_player.append(AudioLevelSource::new(
                EqSource::new(
                    KaraokeSource::new(source, karaoke_params.clone()),
                    eq_params.clone(),
                ),
                level_bits.clone(),
            ));
            if let Some(pos) = start_pos
                && pos > Duration::ZERO
                && let Err(err) = new_player.try_seek(pos)
            {
                tracing::warn!("seek to {:?} on stream swap failed: {err}", pos);
            }
            if start_paused {
                new_player.pause();
            } else {
                new_player.play();
            }
            let pos_ms = start_pos.map(|d| d.as_millis() as u64).unwrap_or(0);
            *player = Some(new_player);
            *active = Some(ActivePlayback {
                track_id: track_id.clone(),
                duration_ms,
                is_paused: start_paused,
                crossfade_triggered: false,
            });
            if start_paused {
                let _ = event_tx.send(AudioEvent::Paused {
                    track_id: track_id.clone(),
                });
            } else {
                let _ = event_tx.send(AudioEvent::Playing {
                    track_id: track_id.clone(),
                });
            }
            if pos_ms > 0 {
                let _ = event_tx.send(AudioEvent::Progress {
                    track_id,
                    position_ms: pos_ms,
                    duration_ms,
                });
            }
        }
        Err(err) => {
            if let Some(p) = player.take() {
                p.stop();
            }
            if let Some(fo) = fading_out.take() {
                fo.player.stop();
            }
            *fade_in = None;
            *active = None;
            let msg = err.to_string();
            tracing::error!("{msg}");
            let _ = event_tx.send(AudioEvent::Error(msg));
        }
    }
}

fn open_file_decoder(
    path: PathBuf,
    total_len: u64,
    format_hint: Option<&'static str>,
) -> Result<Decoder<BufReader<File>>, AudioError> {
    let file = File::open(&path).map_err(|e| AudioError::Stream(e.to_string()))?;
    let mut builder = Decoder::builder()
        .with_data(BufReader::new(file))
        .with_byte_len(total_len)
        .with_seekable(true);
    if let Some(hint) = format_hint {
        builder = builder.with_hint(hint);
    }
    builder
        .build()
        .map_err(|e| AudioError::Decode(e.to_string()))
}

fn open_chunked_decoder(
    runtime: Arc<Runtime>,
    url: String,
    user_agent: String,
    content_length: Option<u64>,
    format_hint: Option<&'static str>,
) -> Result<Decoder<BufReader<ChunkedRangeReader>>, AudioError> {
    let reader = ChunkedRangeReader::open(runtime, url, user_agent, content_length)?;
    let total_len = reader.total_len;
    let mut builder = Decoder::builder()
        .with_data(BufReader::new(reader))
        .with_byte_len(total_len)
        .with_seekable(true);
    if let Some(hint) = format_hint {
        builder = builder.with_hint(hint);
    }
    builder
        .build()
        .map_err(|e| AudioError::Decode(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZero;

    struct StereoTestSource {
        samples: Vec<f32>,
        idx: usize,
        sample_rate: u32,
    }

    impl Iterator for StereoTestSource {
        type Item = f32;

        fn next(&mut self) -> Option<f32> {
            let v = self.samples.get(self.idx).copied()?;
            self.idx += 1;
            Some(v)
        }
    }

    impl Source for StereoTestSource {
        fn current_span_len(&self) -> Option<usize> {
            None
        }

        fn channels(&self) -> rodio::ChannelCount {
            NonZero::new(2).unwrap()
        }

        fn sample_rate(&self) -> rodio::SampleRate {
            NonZero::new(self.sample_rate).unwrap()
        }

        fn total_duration(&self) -> Option<Duration> {
            None
        }
    }

    fn rms(samples: &[f32]) -> f32 {
        let sum: f32 = samples.iter().map(|s| s * s).sum();
        (sum / samples.len().max(1) as f32).sqrt()
    }

    #[test]
    fn karaoke_stereo_parity_preserved_when_toggled_mid_stream() {
        let sr = 48_000u32;
        let frames = 4800usize;
        let mut center_vocal = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let t = i as f32 / sr as f32;
            let v = 0.6 * (TAU * 1000.0 * t).sin();
            center_vocal.push(v);
            center_vocal.push(v);
        }

        let params = Arc::new(KaraokeDspParams::new(KaraokeSettings {
            enabled: false,
            vocal_reduction: 1.0,
            ..Default::default()
        }));
        let mut source = KaraokeSource::new(
            StereoTestSource {
                samples: center_vocal.clone(),
                idx: 0,
                sample_rate: sr,
            },
            params.clone(),
        );

        // Consume an odd number of samples (101) while bypassed, then enable Karaoke.
        for _ in 0..101 {
            let _ = source.next().expect("sample");
        }
        params.update(KaraokeSettings {
            enabled: true,
            method: KaraokeMethod::HardPhaseCancel,
            vocal_reduction: 1.0,
            ..Default::default()
        });
        let rest: Vec<f32> = source.collect();
        // Skip first 40ms transient after toggle
        let tail_rms = rms(&rest[3840..]);
        let in_rms = rms(&center_vocal[3840..]);
        assert!(
            tail_rms < in_rms * 0.05,
            "expected clean vocal cancellation after odd-offset toggle, got in={in_rms} out={tail_rms}"
        );
    }

    #[test]
    fn karaoke_hard_phase_cancel_attenuates_vocals_and_sibilance_keeps_bass_and_sides() {
        let sr = 48_000u32;
        let frames = 14400usize; // 300 ms
        let mut center_vocal = Vec::with_capacity(frames * 2);
        let mut center_sibilance = Vec::with_capacity(frames * 2);
        let mut center_bass = Vec::with_capacity(frames * 2);
        let mut side_only = Vec::with_capacity(frames * 2);

        for i in 0..frames {
            let t = i as f32 / sr as f32;
            let v = 0.6 * (TAU * 1000.0 * t).sin();
            center_vocal.push(v);
            center_vocal.push(v);

            let sib = 0.5 * (TAU * 5000.0 * t).sin();
            center_sibilance.push(sib);
            center_sibilance.push(sib);

            let b = 0.6 * (TAU * 75.0 * t).sin();
            center_bass.push(b);
            center_bass.push(b);

            let s = 0.5 * (TAU * 1000.0 * t).sin();
            side_only.push(s);
            side_only.push(-s);
        }

        let params = Arc::new(KaraokeDspParams::new(KaraokeSettings {
            enabled: true,
            method: KaraokeMethod::HardPhaseCancel,
            vocal_reduction: 1.0,
            low_cut_hz: 140.0,
            high_cut_hz: 10000.0,
            side_boost: 1.25,
            ..Default::default()
        }));

        let out_vocal: Vec<f32> = KaraokeSource::new(
            StereoTestSource {
                samples: center_vocal.clone(),
                idx: 0,
                sample_rate: sr,
            },
            params.clone(),
        )
        .collect();
        let out_sib: Vec<f32> = KaraokeSource::new(
            StereoTestSource {
                samples: center_sibilance.clone(),
                idx: 0,
                sample_rate: sr,
            },
            params.clone(),
        )
        .collect();
        let out_bass: Vec<f32> = KaraokeSource::new(
            StereoTestSource {
                samples: center_bass.clone(),
                idx: 0,
                sample_rate: sr,
            },
            params.clone(),
        )
        .collect();
        let out_side: Vec<f32> = KaraokeSource::new(
            StereoTestSource {
                samples: side_only.clone(),
                idx: 0,
                sample_rate: sr,
            },
            params,
        )
        .collect();

        let skip = 4800; // skip 50ms LR4 transient
        let vocal_in_rms = rms(&center_vocal[skip..]);
        let vocal_out_rms = rms(&out_vocal[skip..]);
        assert!(
            vocal_out_rms < vocal_in_rms * 0.05,
            "expected >26dB 1kHz vocal attenuation, got in={vocal_in_rms} out={vocal_out_rms}"
        );

        let sib_in_rms = rms(&center_sibilance[skip..]);
        let sib_out_rms = rms(&out_sib[skip..]);
        assert!(
            sib_out_rms < sib_in_rms * 0.05,
            "expected >26dB 5kHz sibilance attenuation, got in={sib_in_rms} out={sib_out_rms}"
        );

        let bass_in_rms = rms(&center_bass[skip..]);
        let bass_out_rms = rms(&out_bass[skip..]);
        assert!(
            bass_out_rms > bass_in_rms * 0.75,
            "expected bass preservation, got in={bass_in_rms} out={bass_out_rms}"
        );

        let side_in_rms = rms(&side_only[skip..]);
        let side_out_rms = rms(&out_side[skip..]);
        assert!(
            side_out_rms >= side_in_rms * 1.10,
            "expected side boost, got in={side_in_rms} out={side_out_rms}"
        );
    }

    #[test]
    fn karaoke_spectral_stft_suppresses_center_keeps_wide_stereo_and_bass() {
        let sr = 48_000u32;
        let frames = 12_000usize; // 250 ms
        let mut center_vocal = Vec::with_capacity(frames * 2);
        let mut wide_instrument = Vec::with_capacity(frames * 2);
        let mut center_bass = Vec::with_capacity(frames * 2);

        for i in 0..frames {
            let t = i as f32 / sr as f32;
            let v = 0.6 * (TAU * 1000.0 * t).sin();
            center_vocal.push(v);
            center_vocal.push(v);

            let inst = 0.5 * (TAU * 1000.0 * t).sin();
            wide_instrument.push(inst);
            wide_instrument.push(-inst);

            let b = 0.6 * (TAU * 75.0 * t).sin();
            center_bass.push(b);
            center_bass.push(b);
        }

        let params = Arc::new(KaraokeDspParams::new(KaraokeSettings {
            enabled: true,
            method: KaraokeMethod::SpectralCenter,
            vocal_reduction: 1.0,
            low_cut_hz: 140.0,
            high_cut_hz: 10000.0,
            side_boost: 1.20,
            spectral_aggressiveness: 2.0,
            spectral_pan_tolerance: 0.15,
            ..Default::default()
        }));

        let out_vocal: Vec<f32> = KaraokeSource::new(
            StereoTestSource {
                samples: center_vocal.clone(),
                idx: 0,
                sample_rate: sr,
            },
            params.clone(),
        )
        .collect();
        let out_wide: Vec<f32> = KaraokeSource::new(
            StereoTestSource {
                samples: wide_instrument.clone(),
                idx: 0,
                sample_rate: sr,
            },
            params.clone(),
        )
        .collect();
        let out_bass: Vec<f32> = KaraokeSource::new(
            StereoTestSource {
                samples: center_bass.clone(),
                idx: 0,
                sample_rate: sr,
            },
            params,
        )
        .collect();

        // Skip initial 3-hop STFT warm-up (~3072 stereo samples)
        let skip = 6144;
        assert!(out_vocal.iter().all(|s| s.is_finite()));
        let vocal_in = rms(&center_vocal[skip..]);
        let vocal_out = rms(&out_vocal[skip..]);
        assert!(
            vocal_out < vocal_in * 0.10,
            "expected spectral suppression of center vocal, got in={vocal_in} out={vocal_out}"
        );

        let wide_in = rms(&wide_instrument[skip..]);
        let wide_out = rms(&out_wide[skip..]);
        assert!(
            wide_out > wide_in * 0.90,
            "expected wide stereo preservation, got in={wide_in} out={wide_out}"
        );

        let bass_in = rms(&center_bass[skip..]);
        let bass_out = rms(&out_bass[skip..]);
        assert!(
            bass_out > bass_in * 0.85,
            "expected sub-bass preservation, got in={bass_in} out={bass_out}"
        );
    }

    #[test]
    fn audio_cache_enforces_five_track_lru_with_pins() {
        let dir = std::env::temp_dir().join(format!(
            "echo-audio-cache-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let mut cache = AudioCache::new(dir.clone());
        let make_entry = |id: &str| {
            let p = dir.join(format!("{id}.audio"));
            fs::write(&p, b"test-audio").expect("write dummy");
            CachedAudioEntry {
                path: p,
                total_len: 10,
                format_hint: Some("m4a"),
                release_year: None,
            }
        };

        for id in ["t1", "t2", "t3", "t4", "t5"] {
            cache.insert(id.to_string(), make_entry(id));
        }
        assert_eq!(cache.entries.len(), 5);

        // Pin t1 so inserting t6 evicts t2 (the oldest unpinned entry) instead of t1.
        cache.set_pinned(vec!["t1".to_string()]);
        cache.insert("t6".to_string(), make_entry("t6"));
        assert_eq!(cache.entries.len(), 5);
        assert!(cache.contains("t1"));
        assert!(!cache.contains("t2"));
        assert!(!cache.entry_path("t2", "audio").exists());
        assert!(cache.contains("t6"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn equalizer_biquad_bypasses_when_disabled_and_boosts_target_band() {
        let sr = 44_100u32;
        let frames = 4096usize;
        let make_stereo_sine = |freq: f32, amp: f32| -> Vec<f32> {
            let mut buf = Vec::with_capacity(frames * 2);
            for i in 0..frames {
                let s = amp * (TAU * freq * i as f32 / sr as f32).sin();
                buf.push(s);
                buf.push(s);
            }
            buf
        };
        let rms = |xs: &[f32]| -> f32 {
            (xs.iter().map(|v| v * v).sum::<f32>() / xs.len().max(1) as f32).sqrt()
        };

        let low = make_stereo_sine(64.0, 0.2);
        let high = make_stereo_sine(4000.0, 0.2);

        let disabled_params = Arc::new(EqDspParams::new(EqSettings {
            enabled: false,
            preset: crate::models::EqPreset::BassBoost,
            bands_db: [12.0; 10],
        }));
        let out_bypassed: Vec<f32> = EqSource::new(
            StereoTestSource {
                samples: low.clone(),
                idx: 0,
                sample_rate: sr,
            },
            disabled_params,
        )
        .collect();
        assert_eq!(out_bypassed, low);

        let mut bands = [0.0f32; 10];
        bands[1] = 12.0; // 64 Hz +12 dB
        let boost_params = Arc::new(EqDspParams::new(EqSettings {
            enabled: true,
            preset: crate::models::EqPreset::Custom,
            bands_db: bands,
        }));
        let out_low: Vec<f32> = EqSource::new(
            StereoTestSource {
                samples: low.clone(),
                idx: 0,
                sample_rate: sr,
            },
            boost_params.clone(),
        )
        .collect();
        let out_high: Vec<f32> = EqSource::new(
            StereoTestSource {
                samples: high.clone(),
                idx: 0,
                sample_rate: sr,
            },
            boost_params,
        )
        .collect();

        let skip = 2048;
        assert!(rms(&out_low[skip..]) > rms(&low[skip..]) * 2.5);
        assert!((rms(&out_high[skip..]) - rms(&high[skip..])).abs() < 0.02);
    }
}
