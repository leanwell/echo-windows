use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use reqwest::Client;
use rodio::{Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, Source};
use tokio::runtime::Runtime;
use tokio::sync::mpsc::UnboundedSender;

use crate::error::AudioError;
use crate::services::ytm::parse_content_range_total;

const CHUNK_SIZE: u64 = 512 * 1024;
static STREAM_SEQ: AtomicU64 = AtomicU64::new(0);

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
    Progress { position_ms: u64, duration_ms: u64 },
    CrossfadeNext { track_id: String },
    TrackEnded { track_id: String },
    Error(String),
}

#[derive(Clone)]
pub struct AudioHandle {
    tx: Sender<AudioCommand>,
    level_bits: Arc<AtomicU32>,
}

impl AudioHandle {
    pub fn spawn(runtime: Arc<Runtime>, event_tx: UnboundedSender<AudioEvent>) -> Self {
        let (tx, rx) = mpsc::channel();
        let level_bits = Arc::new(AtomicU32::new(0.0f32.to_bits()));
        let level_worker = level_bits.clone();
        thread::Builder::new()
            .name("echo-audio".to_string())
            .spawn(move || run_audio_worker(rx, runtime, event_tx, level_worker))
            .ok();
        Self { tx, level_bits }
    }

    pub fn send(&self, cmd: AudioCommand) {
        let _ = self.tx.send(cmd);
    }

    pub fn level(&self) -> f32 {
        f32::from_bits(self.level_bits.load(Ordering::Relaxed))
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
) {
    let mut device_sink: Option<MixerDeviceSink> = None;
    let mut player: Option<Player> = None;
    let mut active: Option<ActivePlayback> = None;
    let mut fading_out: Option<FadeOutPlayer> = None;
    let mut fade_in: Option<FadeInState> = None;
    let mut volume: f32 = 0.85;
    let mut crossfade_enabled = false;
    let mut crossfade_intensity: f32 = 0.50;

    loop {
        let timeout = if fading_out.is_some() || fade_in.is_some() {
            Duration::from_millis(45)
        } else {
            match &active {
                Some(state) if !state.is_paused => Duration::from_millis(90),
                _ => Duration::from_secs(60),
            }
        };

        let cmd = match rx.recv_timeout(timeout) {
            Ok(cmd) => Some(cmd),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => break,
        };

        if let Some(cmd) = cmd {
            match cmd {
                AudioCommand::Shutdown => {
                    if let Some(p) = player.take() {
                        p.stop();
                    }
                    if let Some(fo) = fading_out.take() {
                        fo.player.stop();
                    }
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
                    let should_crossfade = crossfade_enabled
                        && player.is_some()
                        && active.as_ref().is_some_and(|a| !a.is_paused);

                    if !should_crossfade {
                        if let Some(p) = player.take() {
                            p.stop();
                        }
                        if let Some(fo) = fading_out.take() {
                            fo.player.stop();
                        }
                        fade_in = None;
                        active = None;
                        level_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
                        let _ = event_tx.send(AudioEvent::Buffering {
                            track_id: track_id.clone(),
                        });
                    }

                    tracing::info!("opening audio stream for {track_id} (crossfade={should_crossfade})");

                    if device_sink.is_none() {
                        match DeviceSinkBuilder::open_default_sink() {
                            Ok(mut sink) => {
                                sink.log_on_drop(false);
                                device_sink = Some(sink);
                            }
                            Err(err) => {
                                let msg = AudioError::Device(err.to_string()).to_string();
                                tracing::error!("{msg}");
                                let _ = event_tx.send(AudioEvent::Error(msg));
                                continue;
                            }
                        }
                    }

                    let Some(sink) = device_sink.as_ref() else {
                        continue;
                    };

                    match open_chunked_decoder(
                        runtime.clone(),
                        url,
                        user_agent,
                        content_length,
                        format_hint,
                    ) {
                        Ok(source) => {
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
                                    fading_out = Some(FadeOutPlayer {
                                        player: old_p,
                                        started_at: Instant::now(),
                                        duration: fade_dur,
                                        start_volume: volume,
                                    });
                                }
                            }

                            let new_player = Player::connect_new(sink.mixer());
                            if should_crossfade {
                                new_player.set_volume(0.0);
                                fade_in = Some(FadeInState {
                                    started_at: Instant::now(),
                                    duration: fade_dur,
                                });
                            } else {
                                new_player.set_volume(volume);
                                fade_in = None;
                            }
                            new_player.append(AudioLevelSource::new(source, level_bits.clone()));
                            new_player.play();
                            player = Some(new_player);
                            active = Some(ActivePlayback {
                                track_id: track_id.clone(),
                                duration_ms,
                                is_paused: false,
                                crossfade_triggered: false,
                            });
                            let _ = event_tx.send(AudioEvent::Playing { track_id });
                        }
                        Err(err) => {
                            if let Some(p) = player.take() {
                                p.stop();
                            }
                            if let Some(fo) = fading_out.take() {
                                fo.player.stop();
                            }
                            fade_in = None;
                            active = None;
                            let msg = err.to_string();
                            tracing::error!("{msg}");
                            let _ = event_tx.send(AudioEvent::Error(msg));
                        }
                    }
                }
            }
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
                    position_ms: pos_ms,
                    duration_ms: state.duration_ms,
                });
            }
        }
    }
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
