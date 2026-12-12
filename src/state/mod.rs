use std::collections::HashSet;
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use gpui::{Context, RenderImage, Task};
use tokio::runtime::Runtime;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use crate::models::{
    AlbumItem, AmbientPalette, ArtistDetail, ArtistItem, CustomPlaylist, EchoPreferencesExport,
    EqPreset, EqSettings, ExpandedTab, KaraokeMethod, KaraokeRuntimeStatus, KaraokeSettings,
    LoadState, LyricsAlign, LyricsData, LyricsSettings, LyricsSource, LyricsSourceAttemptStatus,
    LyricsTheme, MotionSettings, PlaylistModalRequest, ReleaseUpdateInfo, RepeatMode, Route,
    SearchFilterTab, SearchResults, ShaderSettings, SyncKind, Track, UpdateCheckState,
};
use crate::services::audio::{AudioCommand, AudioEvent, AudioHandle};
use crate::services::lyrics::{LyricsFetchOptions, LyricsFetchOutcome, LyricsService};
use crate::services::motion_art::{MotionArtService, decode_motion_loop};
use crate::services::smtc::{SmtcAction, WindowsSmtc};
use crate::services::stem_separator::StemSeparatorService;
use crate::services::storage::{
    ImageCache, LocalStore, build_shader_frames, decode_prebaked_backdrop,
};
use crate::services::taskbar::WindowsTaskbar;
use crate::services::temp::{self, TempStorageStats};
use crate::services::ytm::YouTubeMusicService;

pub struct Services {
    pub runtime: Arc<Runtime>,
    pub ytm: Arc<YouTubeMusicService>,
    pub lyrics: Arc<LyricsService>,
    pub motion_art: Arc<MotionArtService>,
    pub stem_separator: Arc<StemSeparatorService>,
    pub store: Arc<LocalStore>,
    pub images: Arc<ImageCache>,
    pub audio: AudioHandle,
    pub smtc_tx: UnboundedSender<SmtcAction>,
    pub smtc: Option<WindowsSmtc>,
    pub taskbar: Option<WindowsTaskbar>,
}

impl Drop for Services {
    fn drop(&mut self) {
        self.audio.send(AudioCommand::Shutdown);
    }
}

#[derive(Clone, Debug, Default)]
pub struct QueueState {
    pub tracks: Vec<Track>,
    pub current_index: Option<usize>,
    pub playlist_end_idx: usize,
    pub history: Vec<Track>,
    pub unshuffled_tracks: Option<Vec<Track>>,
}

fn fisher_yates_shuffle(slice: &mut [Track]) {
    if slice.len() <= 1 {
        return;
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9e37_79b9_7f4a_7c15);
    let mut state = nanos ^ (slice.as_ptr() as u64).rotate_left(17) ^ (slice.len() as u64);
    if state == 0 {
        state = 0x9e37_79b9_7f4a_7c15;
    }
    for i in (1..slice.len()).rev() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let j = (state as usize) % (i + 1);
        slice.swap(i, j);
    }
}

impl QueueState {
    pub fn current_track(&self) -> Option<&Track> {
        self.current_index.and_then(|idx| self.tracks.get(idx))
    }

    fn push_history(&mut self, track: Track) {
        if self.history.last().is_some_and(|t| t.id == track.id) {
            return;
        }
        self.history.push(track);
        if self.history.len() > 100 {
            self.history.remove(0);
        }
    }

    #[cfg(test)]
    pub fn play_single(&mut self, track: Track) -> Track {
        self.tracks = vec![track.clone()];
        self.current_index = Some(0);
        self.playlist_end_idx = 1;
        self.history.clear();
        self.unshuffled_tracks = None;
        track
    }

    pub fn play_list(&mut self, tracks: Vec<Track>, start_index: usize) -> Option<Track> {
        self.history.clear();
        self.unshuffled_tracks = None;
        if tracks.is_empty() {
            self.tracks.clear();
            self.current_index = None;
            self.playlist_end_idx = 0;
            return None;
        }
        let idx = start_index.min(tracks.len() - 1);
        self.tracks = tracks;
        self.playlist_end_idx = self.tracks.len();
        self.current_index = Some(idx);
        self.current_track().cloned()
    }

    pub fn set_shuffled(&mut self, shuffled: bool, radio_enabled: bool) {
        let scope_len = if radio_enabled {
            self.tracks.len()
        } else {
            self.playlist_end_idx.min(self.tracks.len())
        };
        if shuffled {
            if self.unshuffled_tracks.is_none() && scope_len > 1 {
                self.unshuffled_tracks = Some(self.tracks.clone());
            }
            if let Some(cur_idx) = self.current_index
                && cur_idx < scope_len
            {
                self.tracks.swap(0, cur_idx);
                self.current_index = Some(0);
                if scope_len > 2 {
                    fisher_yates_shuffle(&mut self.tracks[1..scope_len]);
                }
            } else if scope_len > 1 {
                fisher_yates_shuffle(&mut self.tracks[..scope_len]);
            }
        } else if let Some(mut orig) = self.unshuffled_tracks.take() {
            let current_id = self.current_track().map(|t| t.id.clone());
            let current_ids: HashSet<String> = self.tracks.iter().map(|t| t.id.clone()).collect();
            orig.retain(|t| current_ids.contains(&t.id));
            let orig_ids: HashSet<String> = orig.iter().map(|t| t.id.clone()).collect();
            for track in &self.tracks {
                if !orig_ids.contains(&track.id) {
                    orig.push(track.clone());
                }
            }
            self.tracks = orig;
            self.playlist_end_idx = self.playlist_end_idx.min(self.tracks.len());
            self.current_index = current_id
                .and_then(|id| self.tracks.iter().position(|t| t.id == id))
                .or_else(|| (!self.tracks.is_empty()).then_some(0));
        }
    }

    pub fn append_up_next(&mut self, extra: Vec<Track>) {
        let mut seen: HashSet<String> = self.tracks.iter().map(|t| t.id.clone()).collect();
        for hist in &self.history {
            seen.insert(hist.id.clone());
        }
        for track in extra {
            if seen.insert(track.id.clone()) {
                self.tracks.push(track);
            }
        }
    }

    pub fn insert_play_next(&mut self, incoming: Vec<Track>) {
        let mut seen_incoming = HashSet::new();
        let current_id = self.current_track().map(|t| t.id.clone());
        let filtered: Vec<Track> = incoming
            .into_iter()
            .filter(|t| {
                current_id.as_deref() != Some(t.id.as_str())
                    && seen_incoming.insert(t.id.clone())
            })
            .collect();
        if filtered.is_empty() {
            return;
        }
        let Some(cur) = self.current_index else {
            self.tracks = filtered;
            self.playlist_end_idx = self.tracks.len();
            self.current_index = (!self.tracks.is_empty()).then_some(0);
            return;
        };
        let insert_ids: HashSet<String> = filtered.iter().map(|t| t.id.clone()).collect();
        let mut idx = 0usize;
        while idx < self.tracks.len() {
            if idx > cur && insert_ids.contains(&self.tracks[idx].id) {
                self.tracks.remove(idx);
                if idx < self.playlist_end_idx {
                    self.playlist_end_idx -= 1;
                }
            } else {
                idx += 1;
            }
        }
        let insert_at = (cur + 1).min(self.tracks.len());
        let added = filtered.len();
        self.tracks.splice(insert_at..insert_at, filtered);
        if insert_at <= self.playlist_end_idx {
            self.playlist_end_idx = (self.playlist_end_idx + added).min(self.tracks.len());
        }
    }

    pub fn move_track(&mut self, from: usize, to: usize) -> bool {
        if from >= self.tracks.len() || to >= self.tracks.len() || from == to {
            return false;
        }
        let item = self.tracks.remove(from);
        self.tracks.insert(to, item);
        if from < self.playlist_end_idx && to >= self.playlist_end_idx {
            self.playlist_end_idx -= 1;
        } else if from >= self.playlist_end_idx && to < self.playlist_end_idx {
            self.playlist_end_idx += 1;
        }
        self.playlist_end_idx = self.playlist_end_idx.min(self.tracks.len());
        if let Some(cur) = self.current_index {
            self.current_index = Some(if cur == from {
                to
            } else if from < cur && to >= cur {
                cur - 1
            } else if from > cur && to <= cur {
                cur + 1
            } else {
                cur
            });
        }
        true
    }

    pub fn remove_at(&mut self, index: usize) -> (bool, bool) {
        if index >= self.tracks.len() {
            return (false, false);
        }
        self.tracks.remove(index);
        if index < self.playlist_end_idx {
            self.playlist_end_idx -= 1;
        }
        self.playlist_end_idx = self.playlist_end_idx.min(self.tracks.len());
        let was_current = self.current_index == Some(index);
        if self.tracks.is_empty() {
            self.current_index = None;
            return (true, was_current);
        }
        if let Some(cur) = self.current_index {
            if index < cur {
                self.current_index = Some(cur - 1);
            } else if index == cur {
                self.current_index = Some(cur.min(self.tracks.len() - 1));
            }
        }
        (true, was_current)
    }

    #[cfg(test)]
    pub fn next(&mut self) -> Option<Track> {
        let idx = self.current_index?;
        if idx + 1 < self.tracks.len() {
            self.current_index = Some(idx + 1);
            self.current_track().cloned()
        } else {
            None
        }
    }

    pub fn next_with_mode(
        &mut self,
        shuffle: bool,
        repeat: RepeatMode,
        radio_enabled: bool,
    ) -> Option<Track> {
        let idx = self.current_index?;
        if repeat == RepeatMode::One {
            return self.current_track().cloned();
        }
        let active_len = if radio_enabled {
            self.tracks.len()
        } else {
            self.playlist_end_idx.min(self.tracks.len())
        };
        if active_len == 0 {
            return None;
        }
        let prev_track = self.tracks.get(idx).cloned();
        if idx + 1 < active_len {
            if let Some(prev) = prev_track {
                self.push_history(prev);
            }
            self.current_index = Some(idx + 1);
            self.current_track().cloned()
        } else if repeat == RepeatMode::All {
            if let Some(prev) = prev_track {
                self.push_history(prev);
            }
            if shuffle && active_len > 1 {
                let last_id = self.tracks[idx].id.clone();
                fisher_yates_shuffle(&mut self.tracks[..active_len]);
                if self.tracks[0].id == last_id {
                    self.tracks.swap(0, active_len - 1);
                }
            }
            self.current_index = Some(0);
            self.current_track().cloned()
        } else {
            None
        }
    }

    pub fn prev(&mut self) -> Option<Track> {
        if let Some(last_track) = self.history.pop() {
            if let Some(pos) = self.tracks.iter().position(|t| t.id == last_track.id) {
                self.current_index = Some(pos);
                return self.current_track().cloned();
            }
            let insert_idx = self.current_index.unwrap_or(0).min(self.tracks.len());
            self.tracks.insert(insert_idx, last_track);
            self.current_index = Some(insert_idx);
            return self.current_track().cloned();
        }
        let idx = self.current_index?;
        if idx > 0 {
            self.current_index = Some(idx - 1);
            self.current_track().cloned()
        } else {
            self.current_track().cloned()
        }
    }

    pub fn jump_to(&mut self, index: usize) -> Option<Track> {
        if index < self.tracks.len() {
            if self.current_index != Some(index)
                && let Some(prev) = self.current_track().cloned()
            {
                self.push_history(prev);
            }
            self.current_index = Some(index);
            self.current_track().cloned()
        } else {
            None
        }
    }
}

pub const DEFAULT_UI_SCALE: f32 = 1.00;
pub const TOAST_DURATION_MS: u64 = 2600;
pub const MAX_SEARCH_HISTORY: usize = 6;
pub const MAX_SEARCH_SONG_HISTORY: usize = 6;

pub struct EchoState {
    pub services: Services,
    pub route: Route,
    pub previous_dashboard_route: Route,
    pub expanded_return_route: Option<Route>,
    pub last_expanded_tab: ExpandedTab,
    pub search_open: bool,
    pub search_query: String,
    pub search_results: LoadState<SearchResults>,
    pub search_filter: SearchFilterTab,
    pub search_history: Vec<String>,
    pub search_song_history: Vec<Track>,
    pub live_search_query: String,
    pub live_search_results: LoadState<SearchResults>,
    pub include_youtube_videos: bool,
    pub ui_scale: f32,

    pub home_picks: LoadState<Vec<Track>>,
    pub home_recently_played: Vec<Track>,
    pub home_playlists: LoadState<Vec<AlbumItem>>,
    pub discover_latest: LoadState<Vec<AlbumItem>>,
    pub discover_artists: LoadState<Vec<ArtistItem>>,
    pub collection_tracks: LoadState<Vec<Track>>,
    pub artist_detail: LoadState<ArtistDetail>,
    pub update_check: UpdateCheckState,

    pub saved_tracks: Vec<Track>,
    pub saved_albums: Vec<AlbumItem>,
    pub saved_track_ids: HashSet<String>,
    pub saved_album_ids: HashSet<String>,
    pub custom_playlists: Vec<CustomPlaylist>,
    pub playlist_modal_request: Option<PlaylistModalRequest>,

    pub queue: QueueState,
    pub is_playing: bool,
    pub is_buffering: bool,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub volume: f32,
    pub muted: bool,
    pub shuffle: bool,
    pub repeat_mode: RepeatMode,
    pub radio_enabled: bool,
    pub lyrics_settings: LyricsSettings,
    pub shader_settings: ShaderSettings,
    pub motion_settings: MotionSettings,
    pub karaoke_settings: KaraokeSettings,
    pub eq_settings: EqSettings,
    pub karaoke_status: KaraokeRuntimeStatus,
    pub ytm_instrumental_candidates: Vec<Track>,
    pub ytm_browse_loading: bool,
    pub crossfade_enabled: bool,
    pub crossfade_intensity: f32,
    pub expanded_fullscreen: bool,
    pub game_mode: bool,
    pub show_time_remaining: bool,
    pub error_banner: Option<String>,
    pub toast_message: Option<String>,

    pub lyrics: LoadState<LyricsData>,
    pub lyrics_lookup_attempts: Vec<(LyricsSource, LyricsSourceAttemptStatus)>,
    pub ambient_palette: AmbientPalette,
    pub ambient_angle_deg: f32,
    pub active_cover_hi: Option<Arc<RenderImage>>,
    pub motion_cover_frames: Option<Arc<RenderImage>>,
    pub motion_cover_frame_idx: usize,
    pub motion_cover_fps: f32,
    pub motion_cover_track_id: Option<String>,
    pub motion_cover_fade_gen: u64,
    pub active_cover_blurred_frames: Option<Arc<RenderImage>>,
    pub prev_cover_blurred_frames: Option<Arc<RenderImage>>,
    pub active_cover_source: Option<Arc<image::DynamicImage>>,
    pub active_cover_luminance: f32,
    pub active_smtc_cover_path: Option<std::path::PathBuf>,
    pub audio_level: f32,
    pub beat_pulse: f32,
    pub shader_transition_gen: u64,
    pub frosted_backdrop: Option<Arc<RenderImage>>,
    pub window_focused: bool,
    pub window_minimized: bool,
    pub temp_storage_stats: TempStorageStats,
    native_hwnd: isize,
    pending_atlas_drops: Vec<Arc<RenderImage>>,
    pending_working_set_trim: bool,
    pub image_version: u64,
    pub track_transition_dir: i8,
    pub track_transition_seq: u64,

    last_progress_instant: Option<Instant>,
    last_game_mode_progress_notify: Option<Instant>,
    active_playback_seq: u64,
    active_playback_seq_atomic: Arc<AtomicU64>,
    active_track_tasks: Vec<tokio::task::AbortHandle>,
    lyrics_seq: u64,
    karaoke_seq: u64,
    ytm_browse_seq: u64,
    active_karaoke_override_track: Option<String>,
    karaoke_cancel: Option<Arc<AtomicBool>>,
    live_search_seq: u64,
    radio_fetching: bool,
    radio_fetch_seq: u64,
    toast_seq: u64,
    shader_rebuild_seq: u64,
    ambient_task: Option<Task<()>>,
    lyrics_tick_task: Option<Task<()>>,
    lyrics_tick_interval_ms: u64,
    ort_idle_seq: u64,
    _ort_idle_unload_task: Option<Task<()>>,
    motion_seq: u64,
    motion_ambient_divider: u8,
    motion_decode_cancel: Option<Arc<AtomicBool>>,
    motion_tick_task: Option<Task<()>>,
    _motion_lookup_task: Option<Task<()>>,
    _motion_teardown_task: Option<Task<()>>,
    _live_search_task: Option<Task<()>>,
    _toast_task: Option<Task<()>>,
    _shader_rebuild_task: Option<Task<()>>,
    _prev_cover_clear_task: Option<Task<()>>,
    _audio_pump_task: Option<Task<()>>,
    _smtc_pump_task: Option<Task<()>>,
    _audio_prefetch_task: Option<Task<()>>,
}

impl EchoState {
    pub fn new(
        services: Services,
        audio_rx: UnboundedReceiver<AudioEvent>,
        smtc_rx: UnboundedReceiver<SmtcAction>,
        cx: &mut Context<Self>,
    ) -> Self {
        let saved_tracks = services.store.list_saved_tracks().unwrap_or_default();
        let saved_albums = services.store.list_saved_albums().unwrap_or_default();
        let saved_track_ids = saved_tracks.iter().map(|t| t.id.clone()).collect();
        let saved_album_ids = saved_albums.iter().map(|a| a.id.clone()).collect();
        let custom_playlists = services.store.list_custom_playlists().unwrap_or_default();

        let volume = services
            .store
            .get_setting("volume")
            .ok()
            .flatten()
            .and_then(|v| v.parse::<f32>().ok())
            .unwrap_or(0.85)
            .clamp(0.0, 1.0);
        let muted = services
            .store
            .get_setting("muted")
            .ok()
            .flatten()
            .is_some_and(|v| v == "1");
        let ui_scale = services
            .store
            .get_setting("ui_scale")
            .ok()
            .flatten()
            .and_then(|v| v.parse::<f32>().ok())
            .unwrap_or(DEFAULT_UI_SCALE)
            .clamp(0.55, 1.35);
        let shuffle = services
            .store
            .get_setting("shuffle")
            .ok()
            .flatten()
            .is_some_and(|v| v == "1");
        let radio_enabled = services
            .store
            .get_setting("radio_enabled")
            .ok()
            .flatten()
            .map(|v| v != "0")
            .unwrap_or(true);
        let repeat_mode = services
            .store
            .get_setting("repeat_mode")
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_str::<RepeatMode>(&v).ok())
            .unwrap_or_default();
        let last_expanded_tab = match services
            .store
            .get_setting("last_expanded_tab")
            .ok()
            .flatten()
            .as_deref()
        {
            Some("lyrics") => ExpandedTab::Lyrics,
            _ => ExpandedTab::UpNext,
        };
        let mut lyrics_settings = services
            .store
            .get_setting("lyrics_settings")
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_str::<LyricsSettings>(&v).ok())
            .unwrap_or_default();
        lyrics_settings.normalize_sources();
        let shader_settings = services
            .store
            .get_setting("shader_settings")
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_str::<ShaderSettings>(&v).ok())
            .unwrap_or_default();
        let motion_settings = services
            .store
            .get_setting("motion_settings")
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_str::<MotionSettings>(&v).ok())
            .unwrap_or_default();
        let karaoke_settings = services
            .store
            .get_setting("karaoke_settings")
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_str::<KaraokeSettings>(&v).ok())
            .unwrap_or_default()
            .clamped();
        let eq_settings = services
            .store
            .get_setting("eq_settings")
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_str::<EqSettings>(&v).ok())
            .unwrap_or_default()
            .clamped();
        services.audio.set_eq(eq_settings);
        let crossfade_enabled = services
            .store
            .get_setting("crossfade_enabled")
            .ok()
            .flatten()
            .is_some_and(|v| v == "1");
        let crossfade_intensity = services
            .store
            .get_setting("crossfade_intensity")
            .ok()
            .flatten()
            .and_then(|v| v.parse::<f32>().ok())
            .unwrap_or(0.50)
            .clamp(0.10, 1.00);
        let game_mode = services
            .store
            .get_setting("game_mode")
            .ok()
            .flatten()
            .is_some_and(|v| v == "1");
        let include_youtube_videos = services
            .store
            .get_setting("include_youtube_videos")
            .ok()
            .flatten()
            .map(|v| v != "0")
            .unwrap_or(true);
        let mut search_history = services
            .store
            .get_setting("search_history")
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_str::<Vec<String>>(&v).ok())
            .unwrap_or_default();
        search_history.truncate(MAX_SEARCH_HISTORY);

        let mut search_song_history = services
            .store
            .get_setting("search_song_history")
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_str::<Vec<Track>>(&v).ok())
            .unwrap_or_default();
        search_song_history.truncate(MAX_SEARCH_SONG_HISTORY);

        services.audio.send(AudioCommand::SetVolume(if muted { 0.0 } else { volume }));
        services.audio.send(AudioCommand::SetCrossfade {
            enabled: crossfade_enabled,
            intensity: crossfade_intensity,
        });
        services.audio.set_karaoke(karaoke_settings);

        let initial_karaoke_status = if !game_mode && karaoke_settings.enabled {
            match karaoke_settings.method {
                KaraokeMethod::HardPhaseCancel | KaraokeMethod::SpectralCenter => {
                    KaraokeRuntimeStatus::DspActive(karaoke_settings.method)
                }
                KaraokeMethod::YtmInstrumental | KaraokeMethod::AiStemSeparation => {
                    KaraokeRuntimeStatus::DspActive(karaoke_settings.fallback_dsp.to_method())
                }
            }
        } else {
            KaraokeRuntimeStatus::Off
        };

        let mut state = Self {
            services,
            route: Route::Home,
            previous_dashboard_route: Route::Home,
            expanded_return_route: None,
            last_expanded_tab,
            search_open: false,
            search_query: String::new(),
            search_results: LoadState::Idle,
            search_filter: SearchFilterTab::All,
            search_history,
            search_song_history,
            live_search_query: String::new(),
            live_search_results: LoadState::Idle,
            include_youtube_videos,
            ui_scale,
            home_picks: LoadState::Idle,
            home_recently_played: Vec::new(),
            home_playlists: LoadState::Idle,
            discover_latest: LoadState::Idle,
            discover_artists: LoadState::Idle,
            collection_tracks: LoadState::Idle,
            artist_detail: LoadState::Idle,
            update_check: UpdateCheckState::Idle,
            saved_tracks,
            saved_albums,
            saved_track_ids,
            saved_album_ids,
            custom_playlists,
            playlist_modal_request: None,
            queue: QueueState::default(),
            is_playing: false,
            is_buffering: false,
            position_ms: 0,
            duration_ms: 0,
            volume,
            muted,
            shuffle,
            repeat_mode,
            radio_enabled,
            lyrics_settings,
            shader_settings,
            motion_settings,
            karaoke_settings,
            eq_settings,
            karaoke_status: initial_karaoke_status,
            ytm_instrumental_candidates: Vec::new(),
            ytm_browse_loading: false,
            crossfade_enabled,
            crossfade_intensity,
            expanded_fullscreen: false,
            game_mode,
            show_time_remaining: false,
            error_banner: None,
            toast_message: None,
            lyrics: LoadState::Idle,
            lyrics_lookup_attempts: Vec::new(),
            ambient_palette: AmbientPalette::default(),
            ambient_angle_deg: 24.0,
            active_cover_hi: None,
            motion_cover_frames: None,
            motion_cover_frame_idx: 0,
            motion_cover_fps: 12.0,
            motion_cover_track_id: None,
            motion_cover_fade_gen: 0,
            active_cover_blurred_frames: None,
            prev_cover_blurred_frames: None,
            active_cover_source: None,
            active_cover_luminance: 0.0,
            active_smtc_cover_path: None,
            audio_level: 0.0,
            beat_pulse: 0.0,
            shader_transition_gen: 0,
            frosted_backdrop: None,
            window_focused: true,
            window_minimized: false,
            temp_storage_stats: TempStorageStats::default(),
            native_hwnd: 0,
            pending_atlas_drops: Vec::new(),
            pending_working_set_trim: false,
            image_version: 0,
            track_transition_dir: 0,
            track_transition_seq: 0,
            last_progress_instant: None,
            last_game_mode_progress_notify: None,
            active_playback_seq: 0,
            active_playback_seq_atomic: Arc::new(AtomicU64::new(0)),
            active_track_tasks: Vec::new(),
            lyrics_seq: 0,
            karaoke_seq: 0,
            ytm_browse_seq: 0,
            active_karaoke_override_track: None,
            karaoke_cancel: None,
            live_search_seq: 0,
            radio_fetching: false,
            radio_fetch_seq: 0,
            toast_seq: 0,
            shader_rebuild_seq: 0,
            ambient_task: None,
            lyrics_tick_task: None,
            lyrics_tick_interval_ms: 0,
            ort_idle_seq: 0,
            _ort_idle_unload_task: None,
            motion_seq: 0,
            motion_ambient_divider: 0,
            motion_decode_cancel: None,
            motion_tick_task: None,
            _motion_lookup_task: None,
            _motion_teardown_task: None,
            _live_search_task: None,
            _toast_task: None,
            _shader_rebuild_task: None,
            _prev_cover_clear_task: None,
            _audio_pump_task: None,
            _smtc_pump_task: None,
            _audio_prefetch_task: None,
        };

        state.start_event_pumps(audio_rx, smtc_rx, cx);
        if !state.game_mode {
            state.load_frosted_backdrop(cx);
            state.prefetch_saved_images(cx);
            state.load_home(cx);
            state.load_discover(cx);
        }
        state
    }

    pub fn attach_native_window(&mut self, hwnd: isize) {
        self.native_hwnd = hwnd;
        self.window_minimized = !is_hwnd_visible_and_not_minimized(hwnd);
        self.services.smtc = WindowsSmtc::attach_to_hwnd(hwnd, self.services.smtc_tx.clone());
        self.services.taskbar = WindowsTaskbar::new(hwnd, self.services.smtc_tx.clone());
        if let Some(track) = self.current_track().cloned() {
            let active = self.is_playing || self.is_buffering;
            let pos = self.position_ms;
            let cover = self.active_smtc_cover_path.clone();
            if let Some(smtc) = &mut self.services.smtc {
                smtc.update_metadata(&track, cover.as_deref());
                smtc.update_playback(active, Some(pos));
            }
        }
        self.sync_taskbar_state();
    }

    fn sync_taskbar_state(&mut self) {
        let track_info = self
            .current_track()
            .map(|t| (t.title.clone(), t.artist.clone()));
        let active = self.is_playing || self.is_buffering;
        if let Some(taskbar) = &mut self.services.taskbar {
            match track_info {
                Some((title, artist)) => {
                    taskbar.update(true, active, Some(&title), Some(&artist));
                }
                None => {
                    taskbar.update(false, false, None, None);
                }
            }
        }
    }

    fn load_frosted_backdrop(&self, cx: &mut Context<Self>) {
        if self.game_mode {
            return;
        }
        let rt = self.services.runtime.clone();
        self.spawn_tokio(
            rt,
            async move {
                tokio::task::spawn_blocking(|| {
                    decode_prebaked_backdrop(include_bytes!("../../assets/backdrop-frosted.png"))
                })
                .await
                .ok()
                .flatten()
            },
            cx,
            |state, frosted, cx| {
                if let Some(img) = frosted {
                    state.frosted_backdrop = Some(img);
                    cx.notify();
                }
            },
        );
    }

    pub fn queue_atlas_drop(&mut self, img: Arc<RenderImage>) {
        if !self
            .pending_atlas_drops
            .iter()
            .any(|existing| Arc::ptr_eq(existing, &img))
        {
            self.pending_atlas_drops.push(img);
        }
    }

    /// Returns images no longer referenced anywhere else so `window.drop_image` can release their atlas slots safely.
    pub fn drain_ready_atlas_drops(&mut self) -> Vec<Arc<RenderImage>> {
        for evicted in self.services.images.take_evicted() {
            self.queue_atlas_drop(evicted);
        }
        let mut ready = Vec::new();
        let mut keep = Vec::new();
        for img in self.pending_atlas_drops.drain(..) {
            if Arc::strong_count(&img) == 1 {
                ready.push(img);
            } else {
                keep.push(img);
            }
        }
        self.pending_atlas_drops = keep;
        ready
    }

    pub fn take_pending_working_set_trim(&mut self) -> bool {
        if self.pending_working_set_trim && self.pending_atlas_drops.is_empty() {
            self.pending_working_set_trim = false;
            true
        } else {
            false
        }
    }

    pub fn toggle_game_mode(&mut self, cx: &mut Context<Self>) {
        self.set_game_mode(!self.game_mode, cx);
    }

    pub fn set_game_mode(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.game_mode == enabled {
            return;
        }
        self.game_mode = enabled;
        let _ = self
            .services
            .store
            .set_setting("game_mode", if enabled { "1" } else { "0" });

        if enabled {
            self.lyrics_seq = self.lyrics_seq.wrapping_add(1);
            self.karaoke_seq = self.karaoke_seq.wrapping_add(1);
            self.motion_seq = self.motion_seq.wrapping_add(1);
            self.shader_rebuild_seq = self.shader_rebuild_seq.wrapping_add(1);

            if let Some(cancel) = self.karaoke_cancel.take() {
                cancel.store(true, Ordering::Relaxed);
            }
            if let Some(cancel) = self.motion_decode_cancel.take() {
                cancel.store(true, Ordering::Relaxed);
            }
            self._shader_rebuild_task = None;
            self._prev_cover_clear_task = None;
            self._motion_lookup_task = None;
            self._motion_teardown_task = None;
            self.motion_tick_task = None;
            self.ambient_task = None;
            self.lyrics_tick_task = None;
            self.lyrics_tick_interval_ms = 0;
            self._ort_idle_unload_task = None;

            self.active_karaoke_override_track = None;
            self.services.audio.set_karaoke_dsp_bypass(false);
            self.services.stem_separator.unload_session();
            self.karaoke_status = KaraokeRuntimeStatus::Off;

            self.teardown_motion_art();

            for img in [
                self.active_cover_hi.take(),
                self.active_cover_blurred_frames.take(),
                self.prev_cover_blurred_frames.take(),
                self.frosted_backdrop.take(),
            ]
            .into_iter()
            .flatten()
            .chain(self.services.images.clear_memory())
            {
                self.queue_atlas_drop(img);
            }

            self.active_cover_source = None;
            self.active_smtc_cover_path = None;
            self.active_cover_luminance = 0.0;
            self.beat_pulse = 0.0;
            self.audio_level = 0.0;
            self.lyrics = LoadState::Idle;
            self.lyrics_lookup_attempts.clear();
            self.expanded_fullscreen = false;
            self.last_game_mode_progress_notify = None;
            self.pending_working_set_trim = true;
            cx.notify();
        } else {
            self.pending_working_set_trim = false;
            self.last_game_mode_progress_notify = None;
            if self.frosted_backdrop.is_none() {
                self.load_frosted_backdrop(cx);
            }
            self.prefetch_saved_images(cx);
            if matches!(self.home_picks, LoadState::Idle) {
                self.load_home(cx);
            }
            if matches!(self.discover_latest, LoadState::Idle) {
                self.load_discover(cx);
            }
            if let Some(track) = self.current_track().cloned() {
                if let Some(thumb) = track.thumbnail_url.as_deref() {
                    self.ensure_image(thumb, 128, cx);
                    self.load_active_cover_and_palette(thumb, self.active_playback_seq, cx);
                }
                self.fetch_lyrics_for_track(&track, false, cx);
                self.sync_ambient_timer(cx);
                self.sync_motion_art(cx);
                self.sync_lyrics_timer(cx);
                self.prefetch_queue_images(cx);
                if self.karaoke_settings.enabled {
                    self.sync_karaoke_pipeline(cx);
                }
            }
            cx.notify();
        }
    }

    fn start_event_pumps(
        &mut self,
        mut audio_rx: UnboundedReceiver<AudioEvent>,
        mut smtc_rx: UnboundedReceiver<SmtcAction>,
        cx: &mut Context<Self>,
    ) {
        self._audio_pump_task = Some(cx.spawn(async move |this, cx| {
            while let Some(event) = audio_rx.recv().await {
                let updated = this.update(cx, |state, cx| {
                    state.handle_audio_event(event, cx);
                });
                if updated.is_err() {
                    break;
                }
            }
        }));

        self._smtc_pump_task = Some(cx.spawn(async move |this, cx| {
            while let Some(action) = smtc_rx.recv().await {
                let updated = this.update(cx, |state, cx| {
                    state.handle_smtc_action(action, cx);
                });
                if updated.is_err() {
                    break;
                }
            }
        }));
    }

    fn handle_audio_event(&mut self, event: AudioEvent, cx: &mut Context<Self>) {
        match event {
            AudioEvent::Buffering { track_id } => {
                if self.current_track_id() == Some(track_id.as_str()) {
                    self.is_buffering = true;
                    self.is_playing = false;
                    self.sync_ambient_timer(cx);
                    cx.notify();
                }
            }
            AudioEvent::Playing { track_id } => {
                if self.current_track_id() == Some(track_id.as_str()) {
                    self.is_buffering = false;
                    self.is_playing = true;
                    self.last_progress_instant = Some(Instant::now());
                    if let Some(smtc) = &mut self.services.smtc {
                        smtc.update_playback(true, Some(self.position_ms));
                    }
                    self.sync_taskbar_state();
                    self.sync_ambient_timer(cx);
                    self.sync_motion_art(cx);
                    self.sync_lyrics_timer(cx);
                    cx.notify();
                }
            }
            AudioEvent::Paused { track_id } => {
                if self.current_track_id() == Some(track_id.as_str()) {
                    self.is_buffering = false;
                    self.is_playing = false;
                    self.last_progress_instant = None;
                    if let Some(smtc) = &mut self.services.smtc {
                        smtc.update_playback(false, Some(self.position_ms));
                    }
                    self.sync_taskbar_state();
                    self.sync_ambient_timer(cx);
                    self.sync_motion_art(cx);
                    self.sync_lyrics_timer(cx);
                    cx.notify();
                }
            }
            AudioEvent::Progress {
                track_id,
                position_ms,
                duration_ms,
            } => {
                if self.current_track_id() == Some(track_id.as_str()) {
                    let now = Instant::now();
                    self.position_ms = position_ms;
                    if duration_ms > 0 {
                        self.duration_ms = duration_ms;
                    }
                    self.last_progress_instant = Some(now);
                    if !self.game_mode {
                        cx.notify();
                    } else if should_notify_game_mode_progress(
                        self.window_minimized,
                        self.last_game_mode_progress_notify,
                        now,
                    ) {
                        self.last_game_mode_progress_notify = Some(now);
                        cx.notify();
                    }
                }
            }
            AudioEvent::CrossfadeNext { track_id } => {
                if self.current_track_id() == Some(track_id.as_str()) {
                    let shuffle = self.shuffle;
                    let repeat = self.repeat_mode;
                    let radio = self.radio_enabled;
                    if let Some(next_track) = self.queue.next_with_mode(shuffle, repeat, radio) {
                        self.begin_track_playback_inner(next_track, false, true, 1, cx);
                    }
                }
            }
            AudioEvent::TrackEnded { track_id } => {
                if self.current_track_id() == Some(track_id.as_str()) {
                    self.is_playing = false;
                    self.is_buffering = false;
                    self.last_progress_instant = None;
                    let shuffle = self.shuffle;
                    let repeat = self.repeat_mode;
                    let radio = self.radio_enabled;
                    if let Some(next_track) = self.queue.next_with_mode(shuffle, repeat, radio) {
                        self.begin_track_playback_inner(next_track, false, false, 1, cx);
                    } else {
                        if let Some(smtc) = &mut self.services.smtc {
                            smtc.set_stopped();
                        }
                        self.sync_taskbar_state();
                        self.sync_ambient_timer(cx);
                        self.sync_motion_art(cx);
                        self.sync_lyrics_timer(cx);
                        cx.notify();
                    }
                }
            }
            AudioEvent::Error(msg) => {
                tracing::error!("playback error: {msg}");
                self.is_buffering = false;
                self.is_playing = false;
                self.last_progress_instant = None;
                self.error_banner = Some(msg);
                self.sync_taskbar_state();
                self.sync_ambient_timer(cx);
                self.sync_motion_art(cx);
                self.sync_lyrics_timer(cx);
                cx.notify();
            }
        }
    }

    fn handle_smtc_action(&mut self, action: SmtcAction, cx: &mut Context<Self>) {
        match action {
            SmtcAction::Play => {
                if self.current_track().is_some() {
                    self.services.audio.send(AudioCommand::Resume);
                    cx.notify();
                }
            }
            SmtcAction::Pause => {
                if self.current_track().is_some() {
                    self.services.audio.send(AudioCommand::Pause);
                    cx.notify();
                }
            }
            SmtcAction::Toggle => {
                self.toggle_play_pause(cx);
            }
            SmtcAction::Next => self.next_track(cx),
            SmtcAction::Previous => self.prev_track(cx),
            SmtcAction::Stop => {
                self.services.audio.send(AudioCommand::Stop);
                self.is_playing = false;
                self.is_buffering = false;
                self.position_ms = 0;
                self.last_progress_instant = None;
                if let Some(smtc) = &mut self.services.smtc {
                    smtc.set_stopped();
                }
                self.sync_taskbar_state();
                self.sync_ambient_timer(cx);
                self.sync_motion_art(cx);
                self.sync_lyrics_timer(cx);
                cx.notify();
            }
            SmtcAction::SeekTo(pos) => self.seek_to(pos, cx),
            SmtcAction::TaskbarCreated => {
                let has_track = self.current_track().is_some();
                let active = self.is_playing || self.is_buffering;
                if let Some(taskbar) = &mut self.services.taskbar {
                    taskbar.recreate_buttons(has_track, active);
                }
                self.sync_taskbar_state();
            }
        }
    }

    pub fn current_track(&self) -> Option<&Track> {
        self.queue.current_track()
    }

    fn current_track_id(&self) -> Option<&str> {
        self.queue.current_track().map(|t| t.id.as_str())
    }

    /// Interpolated playback position for smooth 50ms lyric word highlighting without audio-thread spam.
    pub fn effective_position_ms(&self) -> u64 {
        if self.is_playing
            && let Some(instant) = self.last_progress_instant
        {
            let elapsed = instant.elapsed().as_millis() as u64;
            let raw = self.position_ms.saturating_add(elapsed.min(350));
            if self.duration_ms > 0 {
                return raw.min(self.duration_ms);
            }
            return raw;
        }
        self.position_ms
    }

    pub fn set_window_focused(&mut self, focused: bool, cx: &mut Context<Self>) {
        if self.window_focused != focused {
            self.window_focused = focused;
            self.sync_ambient_timer(cx);
        }
    }

    pub fn set_window_minimized(&mut self, minimized: bool, cx: &mut Context<Self>) {
        if self.window_minimized != minimized {
            self.window_minimized = minimized;
            self.sync_ambient_timer(cx);
            self.sync_motion_art(cx);
            self.sync_lyrics_timer(cx);
            if self.game_mode {
                if minimized {
                    crate::services::power::trim_working_set();
                } else {
                    self.last_game_mode_progress_notify = None;
                    cx.notify();
                }
            }
        }
    }

    pub fn refresh_temp_storage_stats(&self, cx: &mut Context<Self>) {
        let rt = self.services.runtime.clone();
        self.spawn_tokio(
            rt,
            async move { tokio::task::spawn_blocking(temp::measure_temp_storage).await.ok() },
            cx,
            |state, stats_opt, cx| {
                if let Some(stats) = stats_opt
                    && state.temp_storage_stats != stats
                {
                    state.temp_storage_stats = stats;
                    cx.notify();
                }
            },
        );
    }

    pub fn clear_temp_files(&mut self, cx: &mut Context<Self>) {
        self.teardown_motion_art();
        self.services.audio.clear_cache();
        let _ = self.services.store.clear_motion_art_cache();
        let rt = self.services.runtime.clone();
        self.spawn_tokio(
            rt,
            async move {
                tokio::task::spawn_blocking(|| {
                    let removed = temp::clear_all_temp_files();
                    let stats = temp::measure_temp_storage();
                    (removed, stats)
                })
                .await
                .ok()
            },
            cx,
            |state, res, cx| {
                if let Some((removed, stats)) = res {
                    state.temp_storage_stats = stats;
                    let msg = if removed > 0 {
                        format!("Cleared {} of temporary files", temp::format_bytes(removed))
                    } else {
                        "Temporary files already clean".to_string()
                    };
                    state.sync_motion_art(cx);
                    state.show_toast(msg, cx);
                }
            },
        );
    }

    pub fn underlying_dashboard_route(&self) -> &Route {
        match &self.route {
            Route::Expanded(_) => self
                .expanded_return_route
                .as_ref()
                .unwrap_or(&self.previous_dashboard_route),
            r => r,
        }
    }

    pub fn set_route(&mut self, route: Route, cx: &mut Context<Self>) {
        if matches!(
            route,
            Route::Home | Route::Discover | Route::Saved | Route::Search
        ) {
            self.previous_dashboard_route = route.clone();
        }
        self.expanded_return_route = None;
        self.route = route;
        self.prefetch_images_for_route(cx);
        self.sync_ambient_timer(cx);
        self.sync_motion_art(cx);
        self.sync_lyrics_timer(cx);
        cx.notify();
    }

    pub fn toggle_expanded(&mut self, cx: &mut Context<Self>) {
        if matches!(self.route, Route::Expanded(_)) {
            self.expanded_fullscreen = false;
            self.route = self
                .expanded_return_route
                .take()
                .unwrap_or_else(|| self.previous_dashboard_route.clone());
        } else {
            self.expanded_return_route = Some(self.route.clone());
            self.route = Route::Expanded(self.last_expanded_tab);
        }
        self.prefetch_images_for_route(cx);
        self.sync_ambient_timer(cx);
        self.sync_motion_art(cx);
        self.sync_lyrics_timer(cx);
        cx.notify();
    }

    pub fn toggle_expanded_fullscreen(&mut self, cx: &mut Context<Self>) {
        if matches!(self.route, Route::Expanded(_)) {
            self.expanded_fullscreen = !self.expanded_fullscreen;
            cx.notify();
        }
    }

    pub fn show_toast(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.toast_message = Some(message.into());
        self.toast_seq = self.toast_seq.wrapping_add(1);
        let seq = self.toast_seq;
        self._toast_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(TOAST_DURATION_MS))
                .await;
            let _ = this.update(cx, |state, cx| {
                if state.toast_seq == seq {
                    state.toast_message = None;
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    pub fn toggle_time_remaining(&mut self, cx: &mut Context<Self>) {
        self.show_time_remaining = !self.show_time_remaining;
        cx.notify();
    }

    pub fn open_expanded_tab(&mut self, tab: ExpandedTab, cx: &mut Context<Self>) {
        if !matches!(self.route, Route::Expanded(_)) {
            self.expanded_return_route = Some(self.route.clone());
        }
        self.last_expanded_tab = tab;
        let val = match tab {
            ExpandedTab::UpNext => "up_next",
            ExpandedTab::Lyrics => "lyrics",
        };
        let _ = self.services.store.set_setting("last_expanded_tab", val);
        self.route = Route::Expanded(tab);
        self.sync_ambient_timer(cx);
        self.sync_motion_art(cx);
        self.sync_lyrics_timer(cx);
        cx.notify();
    }

    pub fn set_search_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.search_open = open;
        if open {
            for track in &self.search_song_history {
                if let Some(url) = &track.thumbnail_url {
                    self.ensure_image(url, 160, cx);
                }
            }
        } else {
            self.live_search_seq = self.live_search_seq.wrapping_add(1);
            self._live_search_task = None;
            if matches!(self.route, Route::Search) {
                self.route = self.previous_dashboard_route.clone();
            }
        }
        cx.notify();
    }

    pub fn set_ui_scale(&mut self, scale: f32, cx: &mut Context<Self>) {
        let clamped = scale.clamp(0.55, 1.35);
        self.ui_scale = clamped;
        let _ = self
            .services
            .store
            .set_setting("ui_scale", &format!("{clamped:.2}"));
        cx.notify();
    }

    pub fn request_live_search(&mut self, query: String, cx: &mut Context<Self>) {
        let trimmed = crate::services::ytm::sanitize_search_query(&query);
        self.live_search_query = trimmed.clone();
        self.live_search_seq = self.live_search_seq.wrapping_add(1);
        let seq = self.live_search_seq;

        if trimmed.chars().count() < 2 {
            self.live_search_results = LoadState::Idle;
            self._live_search_task = None;
            cx.notify();
            return;
        }

        self.live_search_results = LoadState::Loading;
        cx.notify();

        let ytm = self.services.ytm.clone();
        let rt = self.services.runtime.clone();
        let include_videos = self.include_youtube_videos;
        self._live_search_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(280))
                .await;

            let (tx, rx) = tokio::sync::oneshot::channel();
            rt.spawn(async move {
                let _ = tx.send(ytm.search(&trimmed, include_videos).await);
            });
            if let Ok(res) = rx.await {
                let _ = this.update(cx, |state, cx| {
                    if state.live_search_seq != seq {
                        return;
                    }
                    match res {
                        Ok(results) => {
                            state.prefetch_live_search_images(&results, cx);
                            state.live_search_results = LoadState::Loaded(results);
                        }
                        Err(err) => {
                            state.live_search_results = LoadState::Error(err.to_string());
                        }
                    }
                    cx.notify();
                });
            }
        }));
    }

    pub fn check_for_updates(&mut self, cx: &mut Context<Self>) {
        if matches!(self.update_check, UpdateCheckState::Checking) {
            return;
        }
        self.update_check = UpdateCheckState::Checking;
        cx.notify();

        let rt = self.services.runtime.clone();
        let current_ver = env!("CARGO_PKG_VERSION").to_string();
        self.spawn_tokio(
            rt,
            async move {
                #[derive(serde::Deserialize)]
                struct GhAsset {
                    name: String,
                    browser_download_url: String,
                }
                #[derive(serde::Deserialize)]
                struct GhRelease {
                    tag_name: String,
                    #[serde(default)]
                    name: String,
                    #[serde(default)]
                    body: String,
                    html_url: String,
                    #[serde(default)]
                    assets: Vec<GhAsset>,
                }

                let client = reqwest::Client::builder()
                    .timeout(Duration::from_secs(10))
                    .user_agent(format!("Echo/{current_ver} (Windows)"))
                    .build()
                    .map_err(|e| e.to_string())?;
                let resp = client
                    .get("https://api.github.com/repos/leanwell/echo-windows/releases/latest")
                    .header(reqwest::header::ACCEPT, "application/vnd.github+json")
                    .send()
                    .await
                    .map_err(|e| format!("Network error: {e}"))?;

                if resp.status() == reqwest::StatusCode::NOT_FOUND {
                    return Ok::<Option<ReleaseUpdateInfo>, String>(None);
                }
                if !resp.status().is_success() {
                    return Err(format!("GitHub API returned {}", resp.status()));
                }
                let rel: GhRelease = resp
                    .json()
                    .await
                    .map_err(|e| format!("Invalid release response: {e}"))?;
                let version = rel.tag_name.trim_start_matches(['v', 'V']).to_string();
                if !crate::models::is_newer_semver(&rel.tag_name, &current_ver) {
                    return Ok(None);
                }
                let asset_pairs: Vec<(String, String)> = rel
                    .assets
                    .iter()
                    .map(|a| (a.name.clone(), a.browser_download_url.clone()))
                    .collect();
                let download_url =
                    select_release_asset_url(&asset_pairs, is_portable_install())
                        .unwrap_or_else(|| rel.html_url.clone());
                let notes = rel
                    .body
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .take(3)
                    .collect::<Vec<_>>()
                    .join(" · ");
                Ok(Some(ReleaseUpdateInfo {
                    version,
                    tag: rel.tag_name,
                    name: rel.name,
                    notes,
                    release_url: rel.html_url,
                    download_url,
                }))
            },
            cx,
            |state, res, cx| {
                let current = env!("CARGO_PKG_VERSION").to_string();
                match res {
                    Ok(Some(info)) => {
                        let msg = format!("Update available: v{}", info.version);
                        state.update_check = UpdateCheckState::Available(info);
                        state.show_toast(msg, cx);
                    }
                    Ok(None) => {
                        state.update_check = UpdateCheckState::UpToDate {
                            current: current.clone(),
                        };
                        state.show_toast(format!("Echo is up to date (v{current})"), cx);
                    }
                    Err(err) => {
                        state.update_check = UpdateCheckState::Error(err.clone());
                        state.show_toast(format!("Update check failed: {err}"), cx);
                    }
                }
                cx.notify();
            },
        );
    }

    pub fn dismiss_error(&mut self, cx: &mut Context<Self>) {
        self.error_banner = None;
        cx.notify();
    }

    pub fn load_home(&mut self, cx: &mut Context<Self>) {
        self.load_home_inner(false, cx);
    }

    pub fn reload_home(&mut self, cx: &mut Context<Self>) {
        self.load_home_inner(true, cx);
    }

    fn load_home_inner(&mut self, force_refresh: bool, cx: &mut Context<Self>) {
        const HOME_CACHE_TTL_SECS: i64 = 15 * 60;

        let dismissed = self
            .services
            .store
            .list_dismissed_home_tracks()
            .unwrap_or_default();
        let recent: Vec<Track> = self
            .services
            .store
            .recently_played_tracks(12)
            .unwrap_or_default()
            .into_iter()
            .filter(|t| !dismissed.contains(&t.id))
            .collect();
        self.home_recently_played = recent;

        if !force_refresh
            && let Some((ytm_tracks, playlists)) =
                self.services.store.get_cached_home_feeds(HOME_CACHE_TTL_SECS)
        {
            let history = self
                .services
                .store
                .top_played_tracks(5)
                .unwrap_or_default();
            let mut blended: Vec<Track> = history
                .into_iter()
                .filter(|t| !dismissed.contains(&t.id))
                .collect();
            let mut seen: HashSet<String> = blended.iter().map(|t| t.id.clone()).collect();
            for t in ytm_tracks {
                if !dismissed.contains(&t.id) && seen.insert(t.id.clone()) {
                    blended.push(t);
                }
            }
            self.home_picks = LoadState::Loaded(blended);
            self.home_playlists = LoadState::Loaded(playlists);
            self.prefetch_home_images(cx);
            cx.notify();
            return;
        }

        self.home_picks = LoadState::Loading;
        self.home_playlists = LoadState::Loading;
        cx.notify();

        let ytm = self.services.ytm.clone();
        let store = self.services.store.clone();
        let rt = self.services.runtime.clone();

        self.spawn_tokio(
            rt,
            async move {
                let history = store.top_played_tracks(5).unwrap_or_default();
                let recent = store.recently_played_tracks(12).unwrap_or_default();
                let dismissed = store.list_dismissed_home_tracks().unwrap_or_default();
                let feeds = ytm.fetch_home_feeds().await;
                if let Ok((ref ytm_tracks, ref playlists)) = feeds {
                    let _ = store.put_cached_home_feeds(ytm_tracks, playlists);
                }
                (history, recent, dismissed, feeds)
            },
            cx,
            |state, (history, recent, dismissed, res), cx| {
                state.home_recently_played = recent
                    .into_iter()
                    .filter(|t| !dismissed.contains(&t.id))
                    .collect();
                match res {
                    Ok((ytm_tracks, playlists)) => {
                        let mut blended: Vec<Track> = history
                            .into_iter()
                            .filter(|t| !dismissed.contains(&t.id))
                            .collect();
                        let mut seen: HashSet<String> =
                            blended.iter().map(|t| t.id.clone()).collect();
                        for t in ytm_tracks {
                            if !dismissed.contains(&t.id) && seen.insert(t.id.clone()) {
                                blended.push(t);
                            }
                        }
                        state.home_picks = LoadState::Loaded(blended);
                        state.home_playlists = LoadState::Loaded(playlists);
                        state.prefetch_home_images(cx);
                        cx.notify();
                    }
                    Err(err) => {
                        let filtered: Vec<Track> = history
                            .into_iter()
                            .filter(|t| !dismissed.contains(&t.id))
                            .collect();
                        if !filtered.is_empty() {
                            state.home_picks = LoadState::Loaded(filtered);
                        } else {
                            state.home_picks = LoadState::Error(err.to_string());
                        }
                        state.home_playlists = LoadState::Error(err.to_string());
                        cx.notify();
                    }
                }
            },
        );
    }

    pub fn remove_home_track(&mut self, track_id: &str, cx: &mut Context<Self>) {
        if let LoadState::Loaded(tracks) = &mut self.home_picks {
            tracks.retain(|t| t.id != track_id);
        }
        self.home_recently_played.retain(|t| t.id != track_id);
        let _ = self.services.store.remove_play_history(track_id);
        let _ = self.services.store.dismiss_home_track(track_id);
        self.show_toast("Removed from list", cx);
        cx.notify();
    }

    pub fn load_discover(&mut self, cx: &mut Context<Self>) {
        self.discover_latest = LoadState::Loading;
        self.discover_artists = LoadState::Loading;
        cx.notify();

        let ytm = self.services.ytm.clone();
        let rt = self.services.runtime.clone();

        self.spawn_tokio(
            rt,
            async move { ytm.fetch_discover_feeds().await },
            cx,
            |state, res, cx| match res {
                Ok((albums, artists)) => {
                    state.discover_latest = LoadState::Loaded(albums);
                    state.discover_artists = LoadState::Loaded(artists);
                    state.prefetch_discover_images(cx);
                    cx.notify();
                }
                Err(err) => {
                    state.discover_latest = LoadState::Error(err.to_string());
                    state.discover_artists = LoadState::Error(err.to_string());
                    cx.notify();
                }
            },
        );
    }

    pub fn record_search_history(&mut self, query: &str) {
        let sanitized = crate::services::ytm::sanitize_search_query(query);
        let trimmed = sanitized.as_str();
        if trimmed.is_empty() {
            return;
        }
        self.search_history
            .retain(|q| !q.eq_ignore_ascii_case(trimmed));
        self.search_history.insert(0, trimmed.to_string());
        self.search_history.truncate(MAX_SEARCH_HISTORY);
        if let Ok(json) = serde_json::to_string(&self.search_history) {
            let _ = self.services.store.set_setting("search_history", &json);
        }
    }

    pub fn remove_search_history(&mut self, query: &str, cx: &mut Context<Self>) {
        self.search_history.retain(|q| q != query);
        if let Ok(json) = serde_json::to_string(&self.search_history) {
            let _ = self.services.store.set_setting("search_history", &json);
        }
        cx.notify();
    }

    pub fn clear_search_history(&mut self, cx: &mut Context<Self>) {
        self.search_history.clear();
        let _ = self.services.store.set_setting("search_history", "[]");
        cx.notify();
    }

    pub fn record_search_song_history(&mut self, track: Track, cx: &mut Context<Self>) {
        if let Some(url) = &track.thumbnail_url {
            self.ensure_image(url, 160, cx);
        }
        self.search_song_history.retain(|t| t.id != track.id);
        self.search_song_history.insert(0, track);
        self.search_song_history.truncate(MAX_SEARCH_SONG_HISTORY);
        if let Ok(json) = serde_json::to_string(&self.search_song_history) {
            let _ = self.services.store.set_setting("search_song_history", &json);
        }
    }

    #[allow(dead_code)]
    pub fn remove_search_song_history(&mut self, track_id: &str, cx: &mut Context<Self>) {
        self.search_song_history.retain(|t| t.id != track_id);
        if let Ok(json) = serde_json::to_string(&self.search_song_history) {
            let _ = self.services.store.set_setting("search_song_history", &json);
        }
        cx.notify();
    }

    #[allow(dead_code)]
    pub fn clear_search_song_history(&mut self, cx: &mut Context<Self>) {
        self.search_song_history.clear();
        let _ = self.services.store.set_setting("search_song_history", "[]");
        cx.notify();
    }

    pub fn set_search_filter(&mut self, filter: SearchFilterTab, cx: &mut Context<Self>) {
        if self.search_filter == filter {
            return;
        }
        self.search_filter = filter;
        cx.notify();
    }

    pub fn set_include_youtube_videos(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.include_youtube_videos = enabled;
        let _ = self
            .services
            .store
            .set_setting("include_youtube_videos", if enabled { "1" } else { "0" });
        if !self.live_search_query.is_empty() {
            let q = self.live_search_query.clone();
            self.request_live_search(q, cx);
        }
        if self.route == Route::Search && !self.search_query.is_empty() {
            let q = self.search_query.clone();
            self.submit_search(q, cx);
            return;
        }
        cx.notify();
    }

    pub fn submit_search(&mut self, query: String, cx: &mut Context<Self>) {
        let trimmed = crate::services::ytm::sanitize_search_query(&query);
        self.search_query = trimmed.clone();
        self.search_filter = SearchFilterTab::All;
        if trimmed.is_empty() {
            return;
        }
        self.record_search_history(&trimmed);
        self.expanded_fullscreen = false;
        self.expanded_return_route = None;
        self.search_open = true;
        self.route = Route::Search;
        self.search_results = LoadState::Loading;
        self.sync_ambient_timer(cx);
        self.sync_lyrics_timer(cx);
        cx.notify();

        let ytm = self.services.ytm.clone();
        let rt = self.services.runtime.clone();
        let include_videos = self.include_youtube_videos;
        self.spawn_tokio(
            rt,
            async move { ytm.search(&trimmed, include_videos).await },
            cx,
            |state, res, cx| {
                match res {
                    Ok(results) => {
                        state.prefetch_search_result_images(&results, cx);
                        state.search_results = LoadState::Loaded(results);
                    }
                    Err(err) => {
                        state.search_results = LoadState::Error(err.to_string());
                    }
                }
                cx.notify();
            },
        );
    }

    pub fn open_artist(&mut self, artist: ArtistItem, cx: &mut Context<Self>) {
        self.expanded_fullscreen = false;
        self.expanded_return_route = None;
        if let Some(url) = &artist.thumbnail_url {
            self.ensure_image(url, 320, cx);
        }
        self.route = Route::ArtistDetail(artist.clone());
        self.artist_detail = LoadState::Loading;
        self.sync_ambient_timer(cx);
        cx.notify();

        let ytm = self.services.ytm.clone();
        let rt = self.services.runtime.clone();
        let artist_id = artist.id;
        self.spawn_tokio(
            rt,
            async move { ytm.fetch_artist_detail(&artist_id).await },
            cx,
            |state, res, cx| {
                state.artist_detail = match res {
                    Ok(detail) => LoadState::Loaded(detail),
                    Err(err) => LoadState::Error(err.to_string()),
                };
                state.prefetch_artist_images(cx);
                cx.notify();
            },
        );
    }

    pub fn open_collection(&mut self, album: AlbumItem, cx: &mut Context<Self>) {
        self.expanded_fullscreen = false;
        self.expanded_return_route = None;
        let id = album.id.clone();
        let is_playlist = album.is_playlist;
        if id.starts_with("local-pl-") {
            if let Some(pl) = self.custom_playlists.iter().find(|p| p.id == id).cloned() {
                self.route = Route::CollectionDetail(pl.to_album_item());
                self.collection_tracks = LoadState::Loaded(pl.tracks);
                self.prefetch_collection_images(cx);
                self.sync_ambient_timer(cx);
                cx.notify();
                return;
            }
        }
        self.route = Route::CollectionDetail(album);
        self.collection_tracks = LoadState::Loading;
        self.sync_ambient_timer(cx);
        cx.notify();

        let ytm = self.services.ytm.clone();
        let rt = self.services.runtime.clone();
        self.spawn_tokio(
            rt,
            async move { ytm.fetch_collection_tracks(&id, is_playlist).await },
            cx,
            |state, res, cx| {
                state.collection_tracks = match res {
                    Ok(tracks) => LoadState::Loaded(tracks),
                    Err(err) => LoadState::Error(err.to_string()),
                };
                state.prefetch_collection_images(cx);
                cx.notify();
            },
        );
    }

    pub fn open_track_artist(&mut self, track: Track, cx: &mut Context<Self>) {
        let primary_name = track
            .artist
            .split(',')
            .next()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(track.artist.as_str())
            .to_string();

        if let Some(artist_id) = track.artist_id {
            self.open_artist(
                ArtistItem {
                    id: artist_id,
                    name: primary_name,
                    thumbnail_url: track.thumbnail_url,
                },
                cx,
            );
            return;
        }

        let ytm = self.services.ytm.clone();
        let rt = self.services.runtime.clone();
        let video_id = track.id.clone();
        self.spawn_tokio(
            rt,
            async move {
                let meta = ytm.fetch_track_metadata(&video_id, track.album_id.as_deref()).await;
                if let Some(id) = meta.artist_id {
                    return Ok::<Option<ArtistItem>, ()>(Some(ArtistItem {
                        id,
                        name: primary_name.clone(),
                        thumbnail_url: track.thumbnail_url.clone(),
                    }));
                }
                Ok(ytm.resolve_artist_by_name(&primary_name).await)
            },
            cx,
            move |state, res, cx| {
                if let Ok(Some(artist)) = res {
                    state.open_artist(artist, cx);
                } else {
                    state.submit_search(track.artist.clone(), cx);
                }
            },
        );
    }

    pub fn open_track_album(&mut self, track: Track, cx: &mut Context<Self>) {
        if let Some(album_id) = track.album_id.clone() {
            let subtitle = match &track.year {
                Some(y) => format!("{} - {y}", track.artist),
                None => track.artist.clone(),
            };
            self.open_collection(
                AlbumItem {
                    id: album_id,
                    title: track.album.unwrap_or_else(|| track.title.clone()),
                    subtitle,
                    thumbnail_url: track.thumbnail_url,
                    is_playlist: false,
                },
                cx,
            );
            return;
        }

        let ytm = self.services.ytm.clone();
        let rt = self.services.runtime.clone();
        let track_clone = track.clone();
        self.spawn_tokio(
            rt,
            async move {
                let meta = ytm.fetch_track_metadata(&track_clone.id, None).await;
                if let Some(id) = meta.album_id {
                    let title = meta
                        .album
                        .or_else(|| track_clone.album.clone())
                        .unwrap_or_else(|| track_clone.title.clone());
                    let year = meta.year.or_else(|| track_clone.year.clone());
                    let subtitle = match year {
                        Some(y) => format!("{} - {y}", track_clone.artist),
                        None => track_clone.artist.clone(),
                    };
                    return Some(AlbumItem {
                        id,
                        title,
                        subtitle,
                        thumbnail_url: track_clone.thumbnail_url.clone(),
                        is_playlist: false,
                    });
                }
                let q = match &track_clone.album {
                    Some(alb) => format!("{} {alb}", track_clone.artist),
                    None => format!("{} {}", track_clone.artist, track_clone.title),
                };
                ytm.resolve_album_by_query(&q).await
            },
            cx,
            move |state, alb_opt, cx| {
                if let Some(album) = alb_opt {
                    state.open_collection(album, cx);
                } else {
                    state.open_track_artist(track.clone(), cx);
                }
            },
        );
    }

    pub fn open_track_album_or_artist(&mut self, track: Track, cx: &mut Context<Self>) {
        if track.album_id.is_some() || track.album.is_some() {
            self.open_track_album(track, cx);
            return;
        }

        let ytm = self.services.ytm.clone();
        let rt = self.services.runtime.clone();
        let track_clone = track.clone();
        self.spawn_tokio(
            rt,
            async move { ytm.fetch_track_metadata(&track_clone.id, None).await },
            cx,
            move |state, meta, cx| {
                if let Some(album_id) = meta.album_id {
                    let year = meta.year.or_else(|| track.year.clone());
                    let subtitle = match year {
                        Some(y) => format!("{} - {y}", track.artist),
                        None => track.artist.clone(),
                    };
                    state.open_collection(
                        AlbumItem {
                            id: album_id,
                            title: meta
                                .album
                                .or_else(|| track.album.clone())
                                .unwrap_or_else(|| track.title.clone()),
                            subtitle,
                            thumbnail_url: track.thumbnail_url.clone(),
                            is_playlist: false,
                        },
                        cx,
                    );
                } else {
                    let mut enriched = track.clone();
                    if enriched.artist_id.is_none() {
                        enriched.artist_id = meta.artist_id;
                    }
                    state.open_track_artist(enriched, cx);
                }
            },
        );
    }

    pub fn play_collection(&mut self, album: AlbumItem, cx: &mut Context<Self>) {
        if album.id.starts_with("local-pl-") {
            self.play_custom_playlist(&album.id, 0, cx);
            return;
        }
        let ytm = self.services.ytm.clone();
        let rt = self.services.runtime.clone();
        let id = album.id;
        let is_playlist = album.is_playlist;
        self.services.audio.send(AudioCommand::Stop);
        self.error_banner = None;
        self.is_playing = false;
        self.is_buffering = true;
        self.last_progress_instant = None;
        cx.notify();

        self.spawn_tokio(
            rt,
            async move { ytm.fetch_collection_tracks(&id, is_playlist).await },
            cx,
            move |state, res, cx| match res {
                Ok(tracks) => {
                    let seed_id = (!is_playlist).then(|| tracks.last().map(|t| t.id.clone())).flatten();
                    if let Some(first) = state.queue.play_list(tracks, 0) {
                        if state.shuffle {
                            state.queue.set_shuffled(true, state.radio_enabled);
                        }
                        let active = state.queue.current_track().cloned().unwrap_or(first);
                        state.begin_track_playback(active, false, cx);
                        if let Some(seed) = seed_id
                            && state.radio_enabled
                        {
                            state.fetch_and_append_up_next(seed, state.active_playback_seq, cx);
                        }
                    } else {
                        state.is_buffering = false;
                        state.error_banner = Some("No playable tracks in this collection.".to_string());
                        cx.notify();
                    }
                }
                Err(err) => {
                    let msg = err.to_string();
                    tracing::error!("playback collection error: {msg}");
                    state.is_buffering = false;
                    state.error_banner = Some(msg);
                    cx.notify();
                }
            },
        );
    }

    pub fn play_track_with_radio(&mut self, track: Track, cx: &mut Context<Self>) {
        if let Some(active) = self.queue.play_list(vec![track], 0) {
            self.begin_track_playback(active, true, cx);
        }
    }

    pub fn play_tracks_at(&mut self, tracks: Vec<Track>, index: usize, cx: &mut Context<Self>) {
        let fetch_up_next = tracks.len() <= 1;
        if let Some(active) = self.queue.play_list(tracks, index) {
            if self.shuffle {
                self.queue.set_shuffled(true, self.radio_enabled);
            }
            let current = self.queue.current_track().cloned().unwrap_or(active);
            self.begin_track_playback(current, fetch_up_next, cx);
        }
    }

    pub fn play_playlist_tracks_at(
        &mut self,
        tracks: Vec<Track>,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        if let Some(active) = self.queue.play_list(tracks, index) {
            if self.shuffle {
                self.queue.set_shuffled(true, self.radio_enabled);
            }
            let current = self.queue.current_track().cloned().unwrap_or(active);
            self.begin_track_playback(current, false, cx);
        }
    }

    pub fn play_tracks_shuffled(&mut self, tracks: Vec<Track>, cx: &mut Context<Self>) {
        if tracks.is_empty() {
            return;
        }
        self.shuffle = true;
        let _ = self.services.store.set_setting("shuffle", "1");
        if let Some(active) = self.queue.play_list(tracks, 0) {
            self.queue.set_shuffled(true, self.radio_enabled);
            let current = self.queue.current_track().cloned().unwrap_or(active);
            self.begin_track_playback(current, false, cx);
        }
    }

    pub fn enqueue_track(&mut self, track: Track, cx: &mut Context<Self>) {
        let title = track.title.clone();
        if self.queue.current_track().is_none() {
            if let Some(active) = self.queue.play_list(vec![track], 0) {
                self.begin_track_playback(active, true, cx);
                self.show_toast(format!("Playing \"{title}\""), cx);
            }
            return;
        }
        self.queue.insert_play_next(vec![track]);
        self.prefetch_queue_images(cx);
        self.prefetch_queue_audio(cx);
        self.show_toast(format!("Added \"{title}\" to Up Next"), cx);
    }

    pub fn enqueue_collection(&mut self, album: AlbumItem, cx: &mut Context<Self>) {
        if album.id.starts_with("local-pl-") {
            if let Some(pl) = self.custom_playlists.iter().find(|p| p.id == album.id).cloned() {
                if pl.tracks.is_empty() {
                    self.show_toast("Playlist is empty", cx);
                    return;
                }
                let count = pl.tracks.len();
                let title = pl.name;
                if self.queue.current_track().is_none() {
                    if let Some(first) = self.queue.play_list(pl.tracks, 0) {
                        if self.shuffle {
                            self.queue.set_shuffled(true, self.radio_enabled);
                        }
                        let active = self.queue.current_track().cloned().unwrap_or(first);
                        self.begin_track_playback(active, false, cx);
                        self.show_toast(format!("Playing \"{title}\""), cx);
                    }
                } else {
                    self.queue.insert_play_next(pl.tracks);
                    self.prefetch_queue_images(cx);
                    self.prefetch_queue_audio(cx);
                    self.show_toast(
                        format!("Added {count} tracks from \"{title}\" to Up Next"),
                        cx,
                    );
                }
            }
            return;
        }
        let ytm = self.services.ytm.clone();
        let rt = self.services.runtime.clone();
        let id = album.id;
        let is_playlist = album.is_playlist;
        let album_title = album.title;
        self.spawn_tokio(
            rt,
            async move { ytm.fetch_collection_tracks(&id, is_playlist).await },
            cx,
            move |state, res, cx| match res {
                Ok(tracks) => {
                    if tracks.is_empty() {
                        state.error_banner = Some("No tracks to add to queue.".to_string());
                        cx.notify();
                        return;
                    }
                    let count = tracks.len();
                    if state.queue.current_track().is_none() {
                        if let Some(first) = state.queue.play_list(tracks, 0) {
                            state.begin_track_playback(first, false, cx);
                            state.show_toast(format!("Playing \"{album_title}\""), cx);
                        }
                    } else {
                        state.queue.insert_play_next(tracks);
                        state.prefetch_queue_images(cx);
                        state.prefetch_queue_audio(cx);
                        state.show_toast(
                            format!("Added {count} tracks from \"{album_title}\" to Up Next"),
                            cx,
                        );
                    }
                }
                Err(err) => {
                    state.error_banner = Some(err.to_string());
                    cx.notify();
                }
            },
        );
    }

    pub fn move_queue_track(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        if self.queue.move_track(from, to) {
            self.prefetch_queue_audio(cx);
            cx.notify();
        }
    }

    pub fn play_next_from_queue(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(track) = self.queue.tracks.get(index).cloned() else {
            return;
        };
        if self.queue.current_index == Some(index) {
            return;
        }
        let title = track.title.clone();
        self.queue.remove_at(index);
        self.queue.insert_play_next(vec![track]);
        self.prefetch_queue_audio(cx);
        self.show_toast(format!("Moved \"{title}\" to Play Next"), cx);
    }

    pub fn remove_queue_track(&mut self, index: usize, cx: &mut Context<Self>) {
        let (removed, was_current) = self.queue.remove_at(index);
        if !removed {
            return;
        }
        if was_current {
            if let Some(next) = self.queue.current_track().cloned() {
                self.begin_track_playback(next, false, cx);
            } else {
                self.services.audio.send(AudioCommand::Stop);
                self.is_playing = false;
                self.is_buffering = false;
                self.position_ms = 0;
                self.duration_ms = 0;
                self.last_progress_instant = None;
                if let Some(old) = self.active_cover_hi.take() {
                    self.queue_atlas_drop(old);
                }
                if let Some(old) = self.active_cover_blurred_frames.take() {
                    self.queue_atlas_drop(old);
                }
                if let Some(old) = self.prev_cover_blurred_frames.take() {
                    self.queue_atlas_drop(old);
                }
                self.active_cover_source = None;
                self.active_cover_luminance = 0.0;
                self.active_smtc_cover_path = None;
                if let Some(smtc) = &mut self.services.smtc {
                    smtc.set_stopped();
                }
                self.sync_taskbar_state();
                self.sync_ambient_timer(cx);
                self.sync_motion_art(cx);
                self.sync_lyrics_timer(cx);
                cx.notify();
            }
        } else {
            self.prefetch_queue_audio(cx);
            cx.notify();
        }
    }

    pub fn jump_queue(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(active) = self.queue.jump_to(index) {
            self.begin_track_playback(active, false, cx);
        }
    }

    pub fn next_track(&mut self, cx: &mut Context<Self>) {
        let effective_repeat = match self.repeat_mode {
            RepeatMode::One => RepeatMode::All,
            other => other,
        };
        if let Some(next) =
            self.queue
                .next_with_mode(self.shuffle, effective_repeat, self.radio_enabled)
        {
            self.begin_track_playback_inner(next, false, false, 1, cx);
        }
    }

    pub fn toggle_shuffle(&mut self, cx: &mut Context<Self>) {
        self.shuffle = !self.shuffle;
        self.queue.set_shuffled(self.shuffle, self.radio_enabled);
        self.prefetch_queue_images(cx);
        self.prefetch_queue_audio(cx);
        let _ = self
            .services
            .store
            .set_setting("shuffle", if self.shuffle { "1" } else { "0" });
        cx.notify();
    }

    pub fn toggle_radio(&mut self, cx: &mut Context<Self>) {
        self.radio_enabled = !self.radio_enabled;
        let _ = self
            .services
            .store
            .set_setting("radio_enabled", if self.radio_enabled { "1" } else { "0" });
        let label = if self.radio_enabled {
            "Autoplay Radio: On"
        } else {
            "Autoplay Radio: Off"
        };
        self.show_toast(label, cx);
        if self.radio_enabled {
            self.ensure_infinite_radio(cx);
        }
        cx.notify();
    }

    pub fn cycle_repeat(&mut self, cx: &mut Context<Self>) {
        self.repeat_mode = match self.repeat_mode {
            RepeatMode::Off => RepeatMode::One,
            RepeatMode::One => RepeatMode::All,
            RepeatMode::All => RepeatMode::Off,
        };
        if let Ok(json) = serde_json::to_string(&self.repeat_mode) {
            let _ = self.services.store.set_setting("repeat_mode", &json);
        }
        self.prefetch_queue_audio(cx);
        cx.notify();
    }

    pub fn update_lyrics_settings(
        &mut self,
        f: impl FnOnce(&mut LyricsSettings),
        cx: &mut Context<Self>,
    ) {
        let prev = self.lyrics_settings.clone();
        f(&mut self.lyrics_settings);
        if let Ok(json) = serde_json::to_string(&self.lyrics_settings) {
            let _ = self.services.store.set_setting("lyrics_settings", &json);
        }
        let sources_changed = prev.source_order != self.lyrics_settings.source_order;
        let lang_changed = prev.translate_lyrics != self.lyrics_settings.translate_lyrics
            || prev.translation_lang != self.lyrics_settings.translation_lang
            || prev.romanize_lyrics != self.lyrics_settings.romanize_lyrics;
        let anim_changed = prev.letter_wave != self.lyrics_settings.letter_wave
            || prev.stylized_animations != self.lyrics_settings.stylized_animations
            || prev.word_sync != self.lyrics_settings.word_sync;
        if anim_changed {
            self.sync_lyrics_timer(cx);
        }
        if sources_changed && self.current_track().is_some() {
            self.retry_lyrics(cx);
            return;
        }
        if lang_changed
            && (self.lyrics_settings.translate_lyrics || self.lyrics_settings.romanize_lyrics)
            && self.current_track().is_some()
        {
            self.retry_lyrics(cx);
            return;
        }
        cx.notify();
    }

    pub fn apply_lyrics_theme(&mut self, theme: LyricsTheme, cx: &mut Context<Self>) {
        let mut rebuild_shader = false;
        self.lyrics_settings.theme = theme;
        match theme {
            LyricsTheme::Default => {
                self.lyrics_settings.align = LyricsAlign::Left;
                self.lyrics_settings.glow = true;
                self.lyrics_settings.focus_fade = true;
                self.lyrics_settings.stylized_animations = true;
                self.lyrics_settings.letter_wave = false;
                self.lyrics_settings.font_size = 32.0;
                self.lyrics_settings.line_gap = 24.0;
            }
            LyricsTheme::Hdr => {
                self.lyrics_settings.align = LyricsAlign::Left;
                self.lyrics_settings.glow = true;
                self.lyrics_settings.focus_fade = true;
                self.lyrics_settings.stylized_animations = true;
                self.lyrics_settings.font_size = 34.0;
                self.shader_settings.saturation = 1.75;
                self.shader_settings.opacity = 0.95;
                self.shader_settings.dim_bright_artwork = true;
                self.shader_settings.dim_strength = 0.35;
                rebuild_shader = true;
            }
            LyricsTheme::Spotlight => {
                self.lyrics_settings.align = LyricsAlign::Left;
                self.lyrics_settings.glow = true;
                self.lyrics_settings.focus_fade = true;
                self.lyrics_settings.stylized_animations = true;
                self.lyrics_settings.font_size = 36.0;
                self.lyrics_settings.line_gap = 28.0;
            }
            LyricsTheme::Minimal => {
                self.lyrics_settings.align = LyricsAlign::Left;
                self.lyrics_settings.glow = false;
                self.lyrics_settings.focus_fade = true;
                self.lyrics_settings.stylized_animations = true;
                self.lyrics_settings.letter_wave = false;
                self.lyrics_settings.font_size = 30.0;
                self.lyrics_settings.line_gap = 20.0;
            }
            LyricsTheme::AppleMusic => {
                self.lyrics_settings.align = LyricsAlign::Left;
                self.lyrics_settings.glow = false;
                self.lyrics_settings.focus_fade = true;
                self.lyrics_settings.stylized_animations = true;
                self.lyrics_settings.letter_wave = false;
                self.lyrics_settings.font_size = 34.0;
                self.lyrics_settings.line_gap = 26.0;
            }
            LyricsTheme::DynamicBackground => {
                self.lyrics_settings.align = LyricsAlign::Left;
                self.lyrics_settings.glow = true;
                self.lyrics_settings.focus_fade = true;
                self.lyrics_settings.stylized_animations = true;
                self.shader_settings.enabled = true;
                self.shader_settings.opacity = 1.0;
                self.shader_settings.saturation = 1.65;
                self.shader_settings.warp_intensity = 0.85;
                rebuild_shader = true;
            }
            LyricsTheme::Lucid => {
                self.lyrics_settings.align = LyricsAlign::Center;
                self.lyrics_settings.glow = true;
                self.lyrics_settings.focus_fade = true;
                self.lyrics_settings.stylized_animations = true;
                self.lyrics_settings.letter_wave = true;
                self.lyrics_settings.font_size = 32.0;
                self.lyrics_settings.line_gap = 30.0;
            }
        }
        if let Ok(json) = serde_json::to_string(&self.lyrics_settings) {
            let _ = self.services.store.set_setting("lyrics_settings", &json);
        }
        if let Ok(json) = serde_json::to_string(&self.shader_settings) {
            let _ = self.services.store.set_setting("shader_settings", &json);
        }
        if rebuild_shader {
            self.schedule_shader_rebuild(cx);
        }
        self.sync_lyrics_timer(cx);
        self.sync_ambient_timer(cx);
        self.show_toast(format!("Applied {} theme", theme.display_name()), cx);
    }

    pub fn retry_current_track(&mut self, cx: &mut Context<Self>) {
        if let Some(track) = self.current_track().cloned() {
            self.error_banner = None;
            self.begin_track_playback(track, false, cx);
        }
    }

    pub fn set_crossfade(&mut self, enabled: bool, intensity: f32, cx: &mut Context<Self>) {
        self.crossfade_enabled = enabled;
        self.crossfade_intensity = intensity.clamp(0.10, 1.00);
        let _ = self
            .services
            .store
            .set_setting("crossfade_enabled", if enabled { "1" } else { "0" });
        let _ = self
            .services
            .store
            .set_setting("crossfade_intensity", &format!("{:.2}", self.crossfade_intensity));
        self.services.audio.send(AudioCommand::SetCrossfade {
            enabled: self.crossfade_enabled,
            intensity: self.crossfade_intensity,
        });
        cx.notify();
    }

    pub fn update_shader_settings(
        &mut self,
        rebuild_frames: bool,
        f: impl FnOnce(&mut ShaderSettings),
        cx: &mut Context<Self>,
    ) {
        let was_enabled = self.shader_settings.enabled;
        let was_browse = self.shader_settings.show_on_browse_pages;
        f(&mut self.shader_settings);
        if let Ok(json) = serde_json::to_string(&self.shader_settings) {
            let _ = self.services.store.set_setting("shader_settings", &json);
        }
        if was_enabled != self.shader_settings.enabled
            || was_browse != self.shader_settings.show_on_browse_pages
        {
            self.shader_transition_gen = self.shader_transition_gen.wrapping_add(1);
        }
        if !self.shader_settings.enabled {
            self.release_shader_frames();
        } else if rebuild_frames || (!was_enabled && self.active_cover_blurred_frames.is_none()) {
            self.schedule_shader_rebuild(cx);
        }
        self.sync_ambient_timer(cx);
        self.sync_motion_art(cx);
        cx.notify();
    }

    fn release_shader_frames(&mut self) {
        self.shader_rebuild_seq = self.shader_rebuild_seq.wrapping_add(1);
        self._shader_rebuild_task = None;
        self._prev_cover_clear_task = None;
        if let Some(old) = self.active_cover_blurred_frames.take() {
            self.queue_atlas_drop(old);
        }
        if let Some(old) = self.prev_cover_blurred_frames.take() {
            self.queue_atlas_drop(old);
        }
    }

    pub fn update_motion_settings(
        &mut self,
        f: impl FnOnce(&mut MotionSettings),
        cx: &mut Context<Self>,
    ) {
        f(&mut self.motion_settings);
        self.motion_settings.fluidness = self.motion_settings.fluidness.clamp(0.0, 1.5);
        if let Ok(json) = serde_json::to_string(&self.motion_settings) {
            let _ = self.services.store.set_setting("motion_settings", &json);
        }
        cx.notify();
    }

    pub fn toggle_karaoke(&mut self, cx: &mut Context<Self>) {
        self.karaoke_settings.enabled = !self.karaoke_settings.enabled;
        let enabled = self.karaoke_settings.enabled;
        if let Ok(json) = serde_json::to_string(&self.karaoke_settings) {
            let _ = self.services.store.set_setting("karaoke_settings", &json);
        }
        self.sync_karaoke_pipeline(cx);
        self.show_toast(
            if enabled {
                format!("Karaoke: {}", self.karaoke_settings.method.display_name())
            } else {
                "Karaoke mode off".to_string()
            },
            cx,
        );
    }

    pub fn set_karaoke_method(&mut self, method: KaraokeMethod, cx: &mut Context<Self>) {
        self.karaoke_settings.method = method;
        self.karaoke_settings.enabled = true;
        if let Ok(json) = serde_json::to_string(&self.karaoke_settings) {
            let _ = self.services.store.set_setting("karaoke_settings", &json);
        }
        self.sync_karaoke_pipeline(cx);
        self.show_toast(format!("Karaoke method: {}", method.display_name()), cx);
    }

    pub fn update_karaoke_settings(
        &mut self,
        f: impl FnOnce(&mut KaraokeSettings),
        cx: &mut Context<Self>,
    ) {
        let prev_method = self.karaoke_settings.method;
        let prev_enabled = self.karaoke_settings.enabled;
        let prev_fallback = self.karaoke_settings.fallback_dsp;
        let prev_diff = self.karaoke_settings.ytm_max_duration_diff_secs;
        let prev_preview = self.karaoke_settings.ai_preview_dsp;

        f(&mut self.karaoke_settings);
        self.karaoke_settings = self.karaoke_settings.clamped();
        self.services.audio.set_karaoke(self.karaoke_settings);
        if let Ok(json) = serde_json::to_string(&self.karaoke_settings) {
            let _ = self.services.store.set_setting("karaoke_settings", &json);
        }

        let pipeline_changed = prev_method != self.karaoke_settings.method
            || prev_enabled != self.karaoke_settings.enabled
            || prev_fallback != self.karaoke_settings.fallback_dsp
            || prev_diff != self.karaoke_settings.ytm_max_duration_diff_secs
            || prev_preview != self.karaoke_settings.ai_preview_dsp;

        if pipeline_changed {
            self.sync_karaoke_pipeline(cx);
        } else {
            cx.notify();
        }
    }

    pub fn select_ytm_instrumental_candidate(&mut self, candidate: Track, cx: &mut Context<Self>) {
        let Some(orig_track) = self.current_track().cloned() else {
            return;
        };
        self.karaoke_settings.enabled = true;
        self.karaoke_settings.method = KaraokeMethod::YtmInstrumental;
        self.services.audio.set_karaoke(self.karaoke_settings);
        if let Ok(json) = serde_json::to_string(&self.karaoke_settings) {
            let _ = self.services.store.set_setting("karaoke_settings", &json);
        }

        self.karaoke_seq = self.karaoke_seq.wrapping_add(1);
        if let Some(cancel) = self.karaoke_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        let seq = self.karaoke_seq;
        let existing_candidates = if !self.ytm_instrumental_candidates.is_empty() {
            self.ytm_instrumental_candidates.clone()
        } else {
            match &self.karaoke_status {
                KaraokeRuntimeStatus::YtmMatched { candidates, .. }
                | KaraokeRuntimeStatus::YtmFallbackDsp { candidates, .. } => candidates.clone(),
                _ => vec![candidate.clone()],
            }
        };
        self.karaoke_status = KaraokeRuntimeStatus::SearchingYtm;
        cx.notify();

        let ytm = self.services.ytm.clone();
        let rt = self.services.runtime.clone();
        let cand_id = candidate.id.clone();
        let orig_id = orig_track.id.clone();
        let orig_dur = orig_track.duration_secs;
        self.spawn_tokio(
            rt,
            async move { ytm.resolve_audio_stream(&cand_id).await },
            cx,
            move |state, res, cx| {
                if state.karaoke_seq != seq
                    || state.current_track().is_none_or(|t| t.id != orig_id)
                {
                    return;
                }
                match res {
                    Ok(resolved) => {
                        let start_pos = Duration::from_millis(state.effective_position_ms());
                        let start_paused = !state.is_playing;
                        state.active_karaoke_override_track = Some(orig_id.clone());
                        state.services.audio.send(AudioCommand::PlayUrlAt {
                            track_id: orig_id,
                            url: resolved.url,
                            user_agent: resolved.user_agent,
                            content_length: resolved.content_length,
                            format_hint: resolved.format_hint,
                            duration_secs: orig_dur,
                            start_pos,
                            start_paused,
                            bypass_dsp: true,
                        });
                        let cand_title = candidate.title.clone();
                        state.karaoke_status = KaraokeRuntimeStatus::YtmMatched {
                            matched: candidate,
                            candidates: existing_candidates,
                        };
                        state.show_toast(format!("Swapped to {cand_title}"), cx);
                    }
                    Err(err) => {
                        state.services.audio.set_karaoke_dsp_bypass(false);
                        state.karaoke_status = KaraokeRuntimeStatus::YtmFallbackDsp {
                            reason: err.to_string(),
                            candidates: existing_candidates,
                        };
                        cx.notify();
                    }
                }
            },
        );
    }

    fn swap_to_original_track_at(
        &mut self,
        track: &Track,
        start_pos: Duration,
        start_paused: bool,
        cx: &mut Context<Self>,
    ) {
        let track_id = track.id.clone();
        let duration_secs = track.duration_secs;
        if let Some(cached) = self.services.audio.get_cached(&track_id) {
            self.services.audio.send(AudioCommand::PlayFileAt {
                track_id,
                path: cached.path,
                total_len: cached.total_len,
                format_hint: cached.format_hint,
                duration_secs,
                start_pos,
                start_paused,
                bypass_dsp: false,
            });
            return;
        }

        let seq = self.karaoke_seq;
        let ytm = self.services.ytm.clone();
        let rt = self.services.runtime.clone();
        let tid_async = track_id.clone();
        self.spawn_tokio(
            rt,
            async move { ytm.resolve_audio_stream(&tid_async).await },
            cx,
            move |state, res, cx| {
                if state.karaoke_seq != seq
                    || state.current_track().is_none_or(|t| t.id != track_id)
                {
                    return;
                }
                if let Ok(resolved) = res {
                    let latest_pos = Duration::from_millis(state.effective_position_ms());
                    let latest_paused = !state.is_playing;
                    state.services.audio.send(AudioCommand::PlayUrlAt {
                        track_id,
                        url: resolved.url,
                        user_agent: resolved.user_agent,
                        content_length: resolved.content_length,
                        format_hint: resolved.format_hint,
                        duration_secs,
                        start_pos: latest_pos,
                        start_paused: latest_paused,
                        bypass_dsp: false,
                    });
                }
                cx.notify();
            },
        );
    }

    fn sync_karaoke_pipeline(&mut self, cx: &mut Context<Self>) {
        if self.game_mode {
            self.karaoke_seq = self.karaoke_seq.wrapping_add(1);
            if let Some(cancel) = self.karaoke_cancel.take() {
                cancel.store(true, Ordering::Relaxed);
            }
            self.ort_idle_seq = self.ort_idle_seq.wrapping_add(1);
            self._ort_idle_unload_task = None;
            self.services.stem_separator.unload_session();
            self.services.audio.set_karaoke_dsp_bypass(false);
            self.active_karaoke_override_track = None;
            self.karaoke_status = KaraokeRuntimeStatus::Off;
            return;
        }
        self.karaoke_seq = self.karaoke_seq.wrapping_add(1);
        if let Some(cancel) = self.karaoke_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        let seq = self.karaoke_seq;
        self.services.audio.set_karaoke(self.karaoke_settings);

        let cur_track = self.current_track().cloned();
        let cur_pos = Duration::from_millis(self.effective_position_ms());
        let start_paused = !self.is_playing;

        if !self.karaoke_settings.enabled {
            self.ort_idle_seq = self.ort_idle_seq.wrapping_add(1);
            self._ort_idle_unload_task = None;
            self.services.stem_separator.unload_session();
            self.services.audio.set_karaoke_dsp_bypass(false);
            if let Some(overridden_id) = self.active_karaoke_override_track.take()
                && let Some(track) = cur_track.as_ref().filter(|t| t.id == overridden_id)
            {
                self.swap_to_original_track_at(track, cur_pos, start_paused, cx);
            }
            self.karaoke_status = KaraokeRuntimeStatus::Off;
            cx.notify();
            return;
        }

        let method = self.karaoke_settings.method;
        if method != KaraokeMethod::AiStemSeparation {
            self.ort_idle_seq = self.ort_idle_seq.wrapping_add(1);
            self._ort_idle_unload_task = None;
            self.services.stem_separator.unload_session();
        }
        match method {
            KaraokeMethod::HardPhaseCancel | KaraokeMethod::SpectralCenter => {
                self.services.audio.set_karaoke_dsp_bypass(false);
                if let Some(overridden_id) = self.active_karaoke_override_track.take()
                    && let Some(track) = cur_track.as_ref().filter(|t| t.id == overridden_id)
                {
                    self.swap_to_original_track_at(track, cur_pos, start_paused, cx);
                }
                self.karaoke_status = KaraokeRuntimeStatus::DspActive(method);
                cx.notify();
            }
            KaraokeMethod::YtmInstrumental => {
                let Some(track) = cur_track else {
                    self.services.audio.set_karaoke_dsp_bypass(false);
                    self.karaoke_status = KaraokeRuntimeStatus::SearchingYtm;
                    cx.notify();
                    return;
                };
                if let Some(overridden_id) = self.active_karaoke_override_track.take()
                    && overridden_id == track.id
                {
                    self.swap_to_original_track_at(&track, cur_pos, start_paused, cx);
                } else {
                    self.services.audio.set_karaoke_dsp_bypass(false);
                }
                self.karaoke_status = KaraokeRuntimeStatus::SearchingYtm;
                cx.notify();

                let ytm = self.services.ytm.clone();
                let rt = self.services.runtime.clone();
                let orig_id = track.id.clone();
                let title = track.title.clone();
                let artist = track.artist.clone();
                let orig_dur = track.duration_secs;
                let max_diff = self.karaoke_settings.ytm_max_duration_diff_secs;

                self.spawn_tokio(
                    rt,
                    async move {
                        let candidates = ytm
                            .search_instrumental_candidates(&title, &artist, &orig_id, orig_dur)
                            .await?;
                        let matched_opt = candidates
                            .iter()
                            .find(|c| orig_dur == 0 || c.duration_secs.abs_diff(orig_dur) <= max_diff)
                            .cloned();
                        if let Some(matched) = matched_opt {
                            let resolved = ytm.resolve_audio_stream(&matched.id).await?;
                            Ok::<_, crate::error::YtmError>((Some((matched, resolved)), candidates))
                        } else {
                            Ok((None, candidates))
                        }
                    },
                    cx,
                    move |state, res, cx| {
                        if state.karaoke_seq != seq
                            || state.current_track().is_none_or(|t| t.id != track.id)
                        {
                            return;
                        }
                        match res {
                            Ok((Some((matched, resolved)), candidates)) => {
                                let latest_pos =
                                    Duration::from_millis(state.effective_position_ms());
                                let latest_paused = !state.is_playing;
                                state.active_karaoke_override_track = Some(track.id.clone());
                                state.ytm_instrumental_candidates = candidates.clone();
                                state.services.audio.send(AudioCommand::PlayUrlAt {
                                    track_id: track.id.clone(),
                                    url: resolved.url,
                                    user_agent: resolved.user_agent,
                                    content_length: resolved.content_length,
                                    format_hint: resolved.format_hint,
                                    duration_secs: orig_dur,
                                    start_pos: latest_pos,
                                    start_paused: latest_paused,
                                    bypass_dsp: true,
                                });
                                let matched_title = matched.title.clone();
                                state.karaoke_status = KaraokeRuntimeStatus::YtmMatched {
                                    matched,
                                    candidates,
                                };
                                state.show_toast(
                                    format!("YTM instrumental: {matched_title}"),
                                    cx,
                                );
                            }
                            Ok((None, candidates)) => {
                                state.ytm_instrumental_candidates = candidates.clone();
                                state.services.audio.set_karaoke_dsp_bypass(false);
                                state.karaoke_status = KaraokeRuntimeStatus::YtmFallbackDsp {
                                    reason: format!(
                                        "No match within ±{max_diff}s; using {}",
                                        state.karaoke_settings.fallback_dsp.display_name()
                                    ),
                                    candidates,
                                };
                                cx.notify();
                            }
                            Err(err) => {
                                state.services.audio.set_karaoke_dsp_bypass(false);
                                state.karaoke_status = KaraokeRuntimeStatus::YtmFallbackDsp {
                                    reason: err.to_string(),
                                    candidates: Vec::new(),
                                };
                                cx.notify();
                            }
                        }
                    },
                );
            }
            KaraokeMethod::AiStemSeparation => {
                if !self.services.stem_separator.is_model_installed() {
                    self.services
                        .audio
                        .set_karaoke_dsp_bypass(!self.karaoke_settings.ai_preview_dsp);
                    self.karaoke_status = KaraokeRuntimeStatus::AiModelMissing;
                    cx.notify();
                    return;
                }
                let Some(track) = cur_track else {
                    self.services.audio.set_karaoke_dsp_bypass(false);
                    self.karaoke_status = KaraokeRuntimeStatus::AiReady {
                        track_id: String::new(),
                        backend: self.services.stem_separator.active_backend_label(),
                    };
                    cx.notify();
                    return;
                };

                if let Some((wav_path, wav_len)) =
                    self.services.stem_separator.get_cached_stem(&track.id)
                {
                    let backend = self.services.stem_separator.active_backend_label();
                    self.active_karaoke_override_track = Some(track.id.clone());
                    self.services.audio.send(AudioCommand::PlayFileAt {
                        track_id: track.id.clone(),
                        path: wav_path,
                        total_len: wav_len,
                        format_hint: Some("wav"),
                        duration_secs: track.duration_secs,
                        start_pos: cur_pos,
                        start_paused,
                        bypass_dsp: true,
                    });
                    self.karaoke_status = KaraokeRuntimeStatus::AiReady {
                        track_id: track.id,
                        backend,
                    };
                    self.schedule_ort_idle_unload(cx);
                    cx.notify();
                    return;
                }

                self.ort_idle_seq = self.ort_idle_seq.wrapping_add(1);
                self._ort_idle_unload_task = None;
                let using_preview = self.karaoke_settings.ai_preview_dsp;
                if let Some(overridden_id) = self.active_karaoke_override_track.take()
                    && overridden_id == track.id
                {
                    self.swap_to_original_track_at(&track, cur_pos, start_paused, cx);
                }
                self.services.audio.set_karaoke_dsp_bypass(!using_preview);
                self.karaoke_status = KaraokeRuntimeStatus::AiSeparating {
                    progress: 0.0,
                    using_preview,
                    backend: "Preparing audio...".to_string(),
                };
                cx.notify();

                let cancel = Arc::new(AtomicBool::new(false));
                self.karaoke_cancel = Some(cancel.clone());

                let (prog_tx, mut prog_rx) = tokio::sync::mpsc::unbounded_channel::<(f32, String)>();
                let (done_tx, done_rx) =
                    tokio::sync::oneshot::channel::<Result<(std::path::PathBuf, u64, String), String>>();

                let rt = self.services.runtime.clone();
                let ytm = self.services.ytm.clone();
                let audio = self.services.audio.clone();
                let sep = self.services.stem_separator.clone();
                let tid = track.id.clone();
                let rt_dl = rt.clone();

                rt.spawn(async move {
                    let cached = if let Some(entry) = audio.get_cached(&tid) {
                        Ok(entry)
                    } else {
                        match ytm.resolve_audio_stream(&tid).await {
                            Ok(resolved) => audio.ensure_cached_file(rt_dl, tid.clone(), resolved).await.map_err(|e| e.to_string()),
                            Err(err) => Err(err.to_string()),
                        }
                    };
                    let res = match cached {
                        Ok(entry) => {
                            let cancel_blk = cancel.clone();
                            let tid_blk = tid.clone();
                            tokio::task::spawn_blocking(move || {
                                sep.separate_file_to_wav(
                                    &tid_blk,
                                    &entry.path,
                                    entry.total_len,
                                    entry.format_hint,
                                    &cancel_blk,
                                    |p, b| {
                                        let _ = prog_tx.send((p, b.to_string()));
                                    },
                                )
                            })
                            .await
                            .unwrap_or_else(|e| Err(e.to_string()))
                        }
                        Err(err) => Err(err),
                    };
                    let _ = done_tx.send(res);
                });

                let track_id_cb = track.id.clone();
                let track_dur = track.duration_secs;
                cx.spawn(async move |this, cx| {
                    let mut last_pct: i32 = -1;
                    while let Some((p, backend)) = prog_rx.recv().await {
                        let pct = (p * 100.0).round() as i32;
                        if pct == last_pct {
                            continue;
                        }
                        last_pct = pct;
                        let keep = this
                            .update(cx, |state, cx| {
                                if state.karaoke_seq != seq
                                    || state.current_track().is_none_or(|t| t.id != track_id_cb)
                                {
                                    return false;
                                }
                                state.karaoke_status = KaraokeRuntimeStatus::AiSeparating {
                                    progress: p,
                                    using_preview,
                                    backend,
                                };
                                cx.notify();
                                true
                            })
                            .unwrap_or(false);
                        if !keep {
                            break;
                        }
                    }

                    if let Ok(res) = done_rx.await {
                        let _ = this.update(cx, |state, cx| {
                            if state.karaoke_seq != seq
                                || state.current_track().is_none_or(|t| t.id != track_id_cb)
                            {
                                return;
                            }
                            match res {
                                Ok((wav_path, wav_len, backend)) => {
                                    let latest_pos =
                                        Duration::from_millis(state.effective_position_ms());
                                    let latest_paused = !state.is_playing;
                                    state.active_karaoke_override_track = Some(track_id_cb.clone());
                                    state.services.audio.send(AudioCommand::PlayFileAt {
                                        track_id: track_id_cb.clone(),
                                        path: wav_path,
                                        total_len: wav_len,
                                        format_hint: Some("wav"),
                                        duration_secs: track_dur,
                                        start_pos: latest_pos,
                                        start_paused: latest_paused,
                                        bypass_dsp: true,
                                    });
                                    state.karaoke_status = KaraokeRuntimeStatus::AiReady {
                                        track_id: track_id_cb,
                                        backend: backend.clone(),
                                    };
                                    state.show_toast(
                                        format!("AI instrumental ready ({backend})"),
                                        cx,
                                    );
                                }
                                Err(err) if err == "Cancelled" => {}
                                Err(err) => {
                                    state.services.audio.set_karaoke_dsp_bypass(false);
                                    state.karaoke_status = KaraokeRuntimeStatus::Error(err.clone());
                                    state.show_toast(format!("AI separation failed: {err}"), cx);
                                }
                            }
                            state.schedule_ort_idle_unload(cx);
                        });
                    }
                })
                .detach();
            }
        }
    }

    fn schedule_ort_idle_unload(&mut self, cx: &mut Context<Self>) {
        if !self.services.stem_separator.has_loaded_session() {
            return;
        }
        self.ort_idle_seq = self.ort_idle_seq.wrapping_add(1);
        let seq = self.ort_idle_seq;
        self._ort_idle_unload_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(90))
                .await;
            let _ = this.update(cx, |state, _| {
                if state.ort_idle_seq == seq
                    && !matches!(
                        state.karaoke_status,
                        KaraokeRuntimeStatus::AiSeparating { .. }
                    )
                {
                    state.services.stem_separator.unload_session();
                    state._ort_idle_unload_task = None;
                }
            });
        }));
    }

    pub fn download_ai_karaoke_model(&mut self, cx: &mut Context<Self>) {
        if matches!(
            self.karaoke_status,
            KaraokeRuntimeStatus::AiDownloadingModel { .. }
        ) {
            return;
        }
        self.karaoke_status = KaraokeRuntimeStatus::AiDownloadingModel { progress: 0.0 };
        cx.notify();

        let (prog_tx, mut prog_rx) = tokio::sync::mpsc::unbounded_channel::<f32>();
        let (done_tx, done_rx) = tokio::sync::oneshot::channel::<Result<(), String>>();
        let sep = self.services.stem_separator.clone();

        self.services.runtime.spawn(async move {
            let res = sep
                .download_model(|p| {
                    let _ = prog_tx.send(p);
                })
                .await
                .map(|_| ());
            let _ = done_tx.send(res);
        });

        cx.spawn(async move |this, cx| {
            while let Some(p) = prog_rx.recv().await {
                let keep = this
                    .update(cx, |state, cx| {
                        state.karaoke_status =
                            KaraokeRuntimeStatus::AiDownloadingModel { progress: p };
                        cx.notify();
                    })
                    .is_ok();
                if !keep {
                    break;
                }
            }
            if let Ok(res) = done_rx.await {
                let _ = this.update(cx, |state, cx| match res {
                    Ok(()) => {
                        state.show_toast("AI MDX-Net model downloaded", cx);
                        if state.karaoke_settings.enabled
                            && state.karaoke_settings.method == KaraokeMethod::AiStemSeparation
                        {
                            state.sync_karaoke_pipeline(cx);
                        } else {
                            state.karaoke_status = KaraokeRuntimeStatus::Off;
                            cx.notify();
                        }
                    }
                    Err(err) => {
                        state.karaoke_status = KaraokeRuntimeStatus::Error(err.clone());
                        state.show_toast(format!("Model download failed: {err}"), cx);
                    }
                });
            }
        })
        .detach();
    }

    pub fn delete_ai_karaoke_model(&mut self, cx: &mut Context<Self>) {
        if let Err(err) = self.services.stem_separator.delete_model() {
            self.show_toast(format!("Failed to delete model: {err}"), cx);
            return;
        }
        if self.karaoke_settings.enabled
            && self.karaoke_settings.method == KaraokeMethod::AiStemSeparation
        {
            self.sync_karaoke_pipeline(cx);
        } else {
            cx.notify();
        }
        self.show_toast("Deleted AI karaoke model", cx);
    }

    pub fn clear_ai_stem_cache(&mut self, cx: &mut Context<Self>) {
        if let Err(err) = self.services.stem_separator.clear_stem_cache() {
            self.show_toast(format!("Failed to clear stem cache: {err}"), cx);
            return;
        }
        self.show_toast("Cleared cached AI instrumentals", cx);
    }

    pub fn browse_ytm_instrumentals(
        &mut self,
        custom_query: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(track) = self.current_track().cloned() else {
            return;
        };
        self.ytm_browse_seq = self.ytm_browse_seq.wrapping_add(1);
        let seq = self.ytm_browse_seq;
        self.ytm_browse_loading = true;
        cx.notify();

        let ytm = self.services.ytm.clone();
        let rt = self.services.runtime.clone();
        let orig_id = track.id.clone();
        let title = track.title.clone();
        let artist = track.artist.clone();
        let dur = track.duration_secs;
        let query_clean = custom_query
            .map(|q| crate::services::ytm::sanitize_search_query(&q))
            .filter(|q| !q.is_empty());

        self.spawn_tokio(
            rt,
            async move {
                ytm.search_instrumental_candidates_with_query(
                    &title,
                    &artist,
                    &orig_id,
                    dur,
                    query_clean.as_deref(),
                    12,
                )
                .await
            },
            cx,
            move |state, res, cx| {
                if state.ytm_browse_seq != seq
                    || state.current_track().is_none_or(|t| t.id != track.id)
                {
                    return;
                }
                state.ytm_browse_loading = false;
                match res {
                    Ok(candidates) => {
                        state.ytm_instrumental_candidates = candidates.clone();
                        match &mut state.karaoke_status {
                            KaraokeRuntimeStatus::YtmMatched { candidates: c, .. }
                            | KaraokeRuntimeStatus::YtmFallbackDsp { candidates: c, .. } => {
                                *c = candidates;
                            }
                            _ => {}
                        }
                    }
                    Err(err) => {
                        state.show_toast(format!("YTM search error: {err}"), cx);
                    }
                }
                cx.notify();
            },
        );
    }

    pub fn reset_shader_settings(&mut self, cx: &mut Context<Self>) {
        self.shader_settings = ShaderSettings::default();
        self.lyrics_settings = LyricsSettings::default();
        self.motion_settings = MotionSettings::default();
        self.karaoke_settings = KaraokeSettings::default();
        self.eq_settings = EqSettings::default();
        self.crossfade_enabled = false;
        self.crossfade_intensity = 0.50;
        self.include_youtube_videos = true;
        let _ = self.services.store.set_setting("crossfade_enabled", "0");
        let _ = self.services.store.set_setting("crossfade_intensity", "0.50");
        let _ = self
            .services
            .store
            .set_setting("include_youtube_videos", "1");
        self.services.audio.send(AudioCommand::SetCrossfade {
            enabled: false,
            intensity: 0.50,
        });
        self.services.audio.set_karaoke(self.karaoke_settings);
        self.services.audio.set_eq(self.eq_settings);
        self.sync_karaoke_pipeline(cx);
        if let Ok(json) = serde_json::to_string(&self.eq_settings) {
            let _ = self.services.store.set_setting("eq_settings", &json);
        }
        if let Ok(json) = serde_json::to_string(&self.shader_settings) {
            let _ = self.services.store.set_setting("shader_settings", &json);
        }
        if let Ok(json) = serde_json::to_string(&self.lyrics_settings) {
            let _ = self.services.store.set_setting("lyrics_settings", &json);
        }
        if let Ok(json) = serde_json::to_string(&self.motion_settings) {
            let _ = self.services.store.set_setting("motion_settings", &json);
        }
        if let Ok(json) = serde_json::to_string(&self.karaoke_settings) {
            let _ = self.services.store.set_setting("karaoke_settings", &json);
        }
        self.services.audio.set_eq(self.eq_settings);
        if let Ok(json) = serde_json::to_string(&self.eq_settings) {
            let _ = self.services.store.set_setting("eq_settings", &json);
        }
        self.shader_transition_gen = self.shader_transition_gen.wrapping_add(1);
        if !self.shader_settings.enabled {
            self.release_shader_frames();
        } else {
            self.schedule_shader_rebuild(cx);
        }
        self.sync_ambient_timer(cx);
        self.sync_motion_art(cx);
        self.sync_lyrics_timer(cx);
        self.show_toast("Reset motion, shader, lyrics, and audio settings", cx);
    }

    pub fn update_eq_settings(
        &mut self,
        f: impl FnOnce(&mut EqSettings),
        cx: &mut Context<Self>,
    ) {
        f(&mut self.eq_settings);
        self.eq_settings = self.eq_settings.clamped();
        self.services.audio.set_eq(self.eq_settings);
        if let Ok(json) = serde_json::to_string(&self.eq_settings) {
            let _ = self.services.store.set_setting("eq_settings", &json);
        }
        cx.notify();
    }

    pub fn apply_eq_preset(&mut self, preset: EqPreset, cx: &mut Context<Self>) {
        self.update_eq_settings(
            |eq| {
                eq.preset = preset;
                if preset != EqPreset::Custom {
                    eq.bands_db = preset.gains_db();
                }
            },
            cx,
        );
    }

    pub fn export_preferences_json(&self) -> String {
        let payload = EchoPreferencesExport {
            ui_scale: self.ui_scale,
            lyrics_settings: self.lyrics_settings.clone(),
            shader_settings: self.shader_settings,
            motion_settings: self.motion_settings,
            karaoke_settings: self.karaoke_settings,
            eq_settings: self.eq_settings,
            crossfade_enabled: self.crossfade_enabled,
            crossfade_intensity: self.crossfade_intensity,
            game_mode: self.game_mode,
            include_youtube_videos: self.include_youtube_videos,
        };
        serde_json::to_string_pretty(&payload).unwrap_or_default()
    }

    pub fn import_preferences_json(&mut self, raw: &str, cx: &mut Context<Self>) -> bool {
        let Ok(parsed) = serde_json::from_str::<EchoPreferencesExport>(raw.trim()) else {
            self.show_toast("Clipboard does not contain valid Echo settings JSON", cx);
            return false;
        };
        let scale = parsed.ui_scale.clamp(0.55, 1.35);
        self.ui_scale = scale;
        self.lyrics_settings = parsed.lyrics_settings;
        self.lyrics_settings.normalize_sources();
        self.shader_settings = parsed.shader_settings;
        self.motion_settings = parsed.motion_settings;
        self.motion_settings.fluidness = self.motion_settings.fluidness.clamp(0.0, 1.5);
        self.karaoke_settings = parsed.karaoke_settings.clamped();
        self.eq_settings = parsed.eq_settings.clamped();
        self.crossfade_enabled = parsed.crossfade_enabled;
        self.crossfade_intensity = parsed.crossfade_intensity.clamp(0.10, 1.00);
        self.include_youtube_videos = parsed.include_youtube_videos;
        let _ = self.services.store.set_setting("ui_scale", &format!("{scale:.2}"));
        let _ = self.services.store.set_setting(
            "include_youtube_videos",
            if self.include_youtube_videos { "1" } else { "0" },
        );
        let _ = self.services.store.set_setting(
            "crossfade_enabled",
            if self.crossfade_enabled { "1" } else { "0" },
        );
        let _ = self.services.store.set_setting(
            "crossfade_intensity",
            &format!("{:.2}", self.crossfade_intensity),
        );
        self.services.audio.send(AudioCommand::SetCrossfade {
            enabled: self.crossfade_enabled,
            intensity: self.crossfade_intensity,
        });
        self.services.audio.set_karaoke(self.karaoke_settings);
        if self.game_mode != parsed.game_mode {
            self.set_game_mode(parsed.game_mode, cx);
        }
        self.sync_karaoke_pipeline(cx);
        if let Ok(json) = serde_json::to_string(&self.lyrics_settings) {
            let _ = self.services.store.set_setting("lyrics_settings", &json);
        }
        if let Ok(json) = serde_json::to_string(&self.shader_settings) {
            let _ = self.services.store.set_setting("shader_settings", &json);
        }
        if let Ok(json) = serde_json::to_string(&self.motion_settings) {
            let _ = self.services.store.set_setting("motion_settings", &json);
        }
        if let Ok(json) = serde_json::to_string(&self.karaoke_settings) {
            let _ = self.services.store.set_setting("karaoke_settings", &json);
        }
        self.services.audio.set_eq(self.eq_settings);
        if let Ok(json) = serde_json::to_string(&self.eq_settings) {
            let _ = self.services.store.set_setting("eq_settings", &json);
        }
        self.shader_transition_gen = self.shader_transition_gen.wrapping_add(1);
        if !self.shader_settings.enabled {
            self.release_shader_frames();
        } else {
            self.schedule_shader_rebuild(cx);
        }
        self.sync_ambient_timer(cx);
        self.sync_motion_art(cx);
        self.sync_lyrics_timer(cx);
        self.show_toast("Imported Echo settings", cx);
        true
    }

    fn schedule_shader_rebuild(&mut self, cx: &mut Context<Self>) {
        if self.game_mode || !self.shader_settings.enabled {
            return;
        }
        let Some(source) = self.active_cover_source.clone() else {
            return;
        };
        self.shader_rebuild_seq = self.shader_rebuild_seq.wrapping_add(1);
        let seq = self.shader_rebuild_seq;
        let cfg = self.shader_settings;
        let rt = self.services.runtime.clone();
        self._shader_rebuild_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(80))
                .await;
            let handle = rt.spawn_blocking(move || build_shader_frames(&source, cfg));
            if let Ok(frames) = handle.await {
                let _ = this.update(cx, |state, cx| {
                    if state.shader_rebuild_seq == seq && state.shader_settings.enabled {
                        if let Some(old) = state.active_cover_blurred_frames.replace(frames) {
                            state.queue_atlas_drop(old);
                        }
                        state.image_version = state.image_version.wrapping_add(1);
                        state.sync_ambient_timer(cx);
                        cx.notify();
                    }
                });
            }
        }));
    }

    pub fn prev_track(&mut self, cx: &mut Context<Self>) {
        if self.effective_position_ms() > 3500 {
            self.seek_to(Duration::ZERO, cx);
            return;
        }
        if let Some(prev) = self.queue.prev() {
            self.begin_track_playback_inner(prev, false, false, -1, cx);
        }
    }

    pub fn toggle_play_pause(&mut self, cx: &mut Context<Self>) {
        if self.current_track().is_none() {
            return;
        }
        self.services.audio.send(AudioCommand::TogglePlayPause);
        cx.notify();
    }

    pub fn seek_to(&mut self, pos: Duration, cx: &mut Context<Self>) {
        if self.current_track().is_none() {
            return;
        }
        let max_ms = self.duration_ms.max(1);
        let clamped_ms = (pos.as_millis() as u64).min(max_ms);
        self.position_ms = clamped_ms;
        self.last_progress_instant = Some(Instant::now());
        self.services
            .audio
            .send(AudioCommand::Seek(Duration::from_millis(clamped_ms)));
        if let Some(smtc) = &mut self.services.smtc {
            smtc.update_playback(self.is_playing, Some(clamped_ms));
        }
        cx.notify();
    }

    pub fn seek_relative(&mut self, delta_secs: i64, cx: &mut Context<Self>) {
        let cur = self.effective_position_ms() as i64;
        let next = (cur + delta_secs * 1000).max(0) as u64;
        self.seek_to(Duration::from_millis(next), cx);
    }

    pub fn set_volume(&mut self, volume: f32, cx: &mut Context<Self>) {
        self.volume = volume.clamp(0.0, 1.0);
        self.muted = self.volume <= 0.001;
        let effective = if self.muted { 0.0 } else { self.volume };
        self.services.audio.send(AudioCommand::SetVolume(effective));
        let _ = self
            .services
            .store
            .set_setting("volume", &format!("{:.3}", self.volume));
        let _ = self
            .services
            .store
            .set_setting("muted", if self.muted { "1" } else { "0" });
        cx.notify();
    }

    pub fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        self.muted = !self.muted;
        let effective = if self.muted { 0.0 } else { self.volume };
        self.services.audio.send(AudioCommand::SetVolume(effective));
        let _ = self
            .services
            .store
            .set_setting("muted", if self.muted { "1" } else { "0" });
        cx.notify();
    }

    pub fn toggle_save_track(&mut self, track: Track, cx: &mut Context<Self>) {
        if self.saved_track_ids.contains(&track.id) {
            self.saved_track_ids.remove(&track.id);
            self.saved_tracks.retain(|t| t.id != track.id);
            let _ = self.services.store.remove_saved_track(&track.id);
        } else {
            self.saved_track_ids.insert(track.id.clone());
            self.saved_tracks.insert(0, track.clone());
            let _ = self.services.store.save_track(&track);
        }
        cx.notify();
    }

    pub fn toggle_save_album(&mut self, album: AlbumItem, cx: &mut Context<Self>) {
        if self.saved_album_ids.contains(&album.id) {
            self.saved_album_ids.remove(&album.id);
            self.saved_albums.retain(|a| a.id != album.id);
            let _ = self.services.store.remove_saved_album(&album.id);
        } else {
            self.saved_album_ids.insert(album.id.clone());
            self.saved_albums.insert(0, album.clone());
            let _ = self.services.store.save_album(&album);
        }
        cx.notify();
    }

    pub fn create_custom_playlist(
        &mut self,
        name: String,
        cover_url: Option<String>,
        initial_track: Option<Track>,
        cx: &mut Context<Self>,
    ) -> CustomPlaylist {
        let clean_name = {
            let trimmed = name.trim();
            if trimmed.is_empty() {
                format!("Playlist #{}", self.custom_playlists.len() + 1)
            } else {
                trimmed.to_string()
            }
        };
        let clean_cover = cover_url
            .map(|c| c.trim().to_string())
            .filter(|c| !c.is_empty());
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let id = format!("local-pl-{nanos:x}");
        let tracks = initial_track.into_iter().collect::<Vec<_>>();
        let playlist = CustomPlaylist {
            id,
            name: clean_name.clone(),
            cover_url: clean_cover.clone(),
            tracks,
            created_at: now,
            updated_at: now,
        };
        if let Some(url) = &clean_cover {
            self.ensure_image(url, 320, cx);
        }
        for url in playlist.collage_urls() {
            self.ensure_image(&url, 320, cx);
        }
        self.custom_playlists.insert(0, playlist.clone());
        let _ = self.services.store.save_custom_playlist(&playlist);
        self.show_toast(format!("Created playlist \"{clean_name}\""), cx);
        cx.notify();
        playlist
    }

    pub fn update_custom_playlist(
        &mut self,
        id: &str,
        name: String,
        cover_url: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let clean_cover = cover_url
            .map(|c| c.trim().to_string())
            .filter(|c| !c.is_empty());
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let Some(pos) = self.custom_playlists.iter().position(|p| p.id == id) else {
            return;
        };
        let clean_name = {
            let trimmed = name.trim();
            if trimmed.is_empty() {
                self.custom_playlists[pos].name.clone()
            } else {
                trimmed.to_string()
            }
        };
        let updated = {
            let pl = &mut self.custom_playlists[pos];
            pl.name = clean_name.clone();
            pl.cover_url = clean_cover.clone();
            pl.updated_at = now;
            pl.clone()
        };
        if let Some(url) = &clean_cover {
            self.ensure_image(url, 320, cx);
        }
        for url in updated.collage_urls() {
            self.ensure_image(&url, 320, cx);
        }
        let _ = self.services.store.save_custom_playlist(&updated);
        if let Route::CollectionDetail(ref mut alb) = self.route
            && alb.id == id
        {
            *alb = updated.to_album_item();
        }
        self.show_toast(format!("Updated \"{clean_name}\""), cx);
        cx.notify();
    }

    pub fn delete_custom_playlist(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(pos) = self.custom_playlists.iter().position(|p| p.id == id) else {
            return;
        };
        let removed = self.custom_playlists.remove(pos);
        let _ = self.services.store.delete_custom_playlist(id);
        if let Route::CollectionDetail(ref alb) = self.route
            && alb.id == id
        {
            let back = self.previous_dashboard_route.clone();
            self.set_route(back, cx);
        }
        self.show_toast(format!("Deleted \"{}\"", removed.name), cx);
        cx.notify();
    }

    pub fn add_track_to_custom_playlist(
        &mut self,
        playlist_id: &str,
        track: Track,
        cx: &mut Context<Self>,
    ) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let Some(pos) = self.custom_playlists.iter().position(|p| p.id == playlist_id) else {
            return;
        };
        let track_title = track.title.clone();
        let pl_name = self.custom_playlists[pos].name.clone();
        if self.custom_playlists[pos]
            .tracks
            .iter()
            .any(|t| t.id == track.id)
        {
            self.show_toast(format!("\"{track_title}\" is already in \"{pl_name}\""), cx);
            return;
        }
        let updated = {
            let pl = &mut self.custom_playlists[pos];
            pl.tracks.push(track);
            pl.updated_at = now;
            pl.clone()
        };
        for url in updated.collage_urls() {
            self.ensure_image(&url, 320, cx);
        }
        let _ = self.services.store.save_custom_playlist(&updated);
        if let Route::CollectionDetail(ref mut alb) = self.route
            && alb.id == playlist_id
        {
            *alb = updated.to_album_item();
            self.collection_tracks = LoadState::Loaded(updated.tracks.clone());
        }
        self.show_toast(format!("Added \"{track_title}\" to \"{pl_name}\""), cx);
        cx.notify();
    }

    pub fn remove_track_from_custom_playlist(
        &mut self,
        playlist_id: &str,
        track_id: &str,
        cx: &mut Context<Self>,
    ) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let Some(pos) = self.custom_playlists.iter().position(|p| p.id == playlist_id) else {
            return;
        };
        let updated = {
            let pl = &mut self.custom_playlists[pos];
            pl.tracks.retain(|t| t.id != track_id);
            pl.updated_at = now;
            pl.clone()
        };
        let _ = self.services.store.save_custom_playlist(&updated);
        if let Route::CollectionDetail(ref mut alb) = self.route
            && alb.id == playlist_id
        {
            *alb = updated.to_album_item();
            self.collection_tracks = LoadState::Loaded(updated.tracks.clone());
        }
        cx.notify();
    }

    pub fn play_custom_playlist(
        &mut self,
        playlist_id: &str,
        start_index: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(pl) = self
            .custom_playlists
            .iter()
            .find(|p| p.id == playlist_id)
            .cloned()
        else {
            return;
        };
        if pl.tracks.is_empty() {
            self.show_toast(format!("\"{}\" has no songs yet", pl.name), cx);
            return;
        }
        self.play_playlist_tracks_at(pl.tracks, start_index, cx);
    }

    pub fn request_create_playlist(
        &mut self,
        initial_track: Option<Track>,
        cx: &mut Context<Self>,
    ) {
        self.playlist_modal_request = Some(PlaylistModalRequest::Create { initial_track });
        cx.notify();
    }

    pub fn request_edit_playlist(&mut self, playlist_id: &str, cx: &mut Context<Self>) {
        if let Some(pl) = self.custom_playlists.iter().find(|p| p.id == playlist_id) {
            self.playlist_modal_request = Some(PlaylistModalRequest::Edit {
                playlist_id: pl.id.clone(),
                name: pl.name.clone(),
                cover_url: pl.cover_url.clone(),
            });
            cx.notify();
        }
    }

    pub fn retry_lyrics(&mut self, cx: &mut Context<Self>) {
        if let Some(track) = self.current_track().cloned() {
            self.fetch_lyrics_for_track_with_options(
                &track,
                LyricsFetchOptions {
                    force_refresh: true,
                    ..Default::default()
                },
                cx,
            );
        }
    }

    pub fn fetch_lyrics_custom(
        &mut self,
        target_source: Option<LyricsSource>,
        custom_title: Option<String>,
        custom_artist: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(track) = self.current_track().cloned() {
            self.fetch_lyrics_for_track_with_options(
                &track,
                LyricsFetchOptions {
                    force_refresh: true,
                    target_source,
                    custom_title: custom_title
                        .map(|s| crate::services::ytm::sanitize_search_query(&s))
                        .filter(|s| !s.is_empty()),
                    custom_artist: custom_artist
                        .map(|s| crate::services::ytm::sanitize_search_query(&s))
                        .filter(|s| !s.is_empty()),
                },
                cx,
            );
        }
    }

    pub fn get_image(&self, url: &str) -> Option<Arc<RenderImage>> {
        self.services.images.get_cached(url)
    }

    pub fn ensure_image(&self, url: &str, max_dim: u32, cx: &mut Context<Self>) {
        if self.game_mode
            || self.services.images.get_cached(url).is_some()
            || !self.services.images.mark_inflight(url)
        {
            return;
        }
        let images = self.services.images.clone();
        let rt = self.services.runtime.clone();
        let url_owned = url.to_string();
        self.spawn_tokio(
            rt,
            async move {
                let res = images.load_image(&url_owned, max_dim, false).await;
                images.clear_inflight(&url_owned);
                res.is_some()
            },
            cx,
            |state, loaded, cx| {
                if loaded {
                    state.image_version = state.image_version.wrapping_add(1);
                    cx.notify();
                }
            },
        );
    }

    fn begin_track_playback(&mut self, track: Track, fetch_up_next: bool, cx: &mut Context<Self>) {
        self.begin_track_playback_inner(track, fetch_up_next, false, 0, cx);
    }

    fn begin_track_playback_inner(
        &mut self,
        track: Track,
        fetch_up_next: bool,
        crossfade_in: bool,
        transition_dir: i8,
        cx: &mut Context<Self>,
    ) {
        self.track_transition_dir = transition_dir;
        self.track_transition_seq = self.track_transition_seq.wrapping_add(1);
        for handle in self.active_track_tasks.drain(..) {
            handle.abort();
        }
        let seq = self
            .active_playback_seq_atomic
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_add(1);
        self.active_playback_seq = seq;
        self.active_karaoke_override_track = None;
        self.karaoke_seq = self.karaoke_seq.wrapping_add(1);
        self.ytm_browse_seq = self.ytm_browse_seq.wrapping_add(1);
        self.ytm_instrumental_candidates.clear();
        self.ytm_browse_loading = false;
        if let Some(cancel) = self.karaoke_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.services.audio.set_karaoke_dsp_bypass(false);

        if !crossfade_in {
            self.services.audio.send(AudioCommand::Stop);
        }

        self.error_banner = None;
        self.is_buffering = !crossfade_in;
        self.is_playing = crossfade_in;
        self.position_ms = 0;
        self.duration_ms = u64::from(track.duration_secs) * 1000;
        self.last_progress_instant = crossfade_in.then(Instant::now);
        if let Some(old) = self.active_cover_hi.take() {
            self.queue_atlas_drop(old);
        }
        self.active_cover_source = None;
        self.active_cover_luminance = 0.0;
        self.active_smtc_cover_path = None;

        let _ = self.services.store.record_play(&track);
        self.home_recently_played.retain(|t| t.id != track.id);
        self.home_recently_played.insert(0, track.clone());
        self.home_recently_played.truncate(12);
        if let Some(smtc) = &mut self.services.smtc {
            smtc.update_metadata(&track, None);
            smtc.update_playback(true, Some(0));
        }
        self.sync_taskbar_state();
        self.sync_ambient_timer(cx);
        self.sync_motion_art(cx);
        self.sync_lyrics_timer(cx);
        cx.notify();

        let ytm = self.services.ytm.clone();
        let rt = self.services.runtime.clone();
        let track_id = track.id.clone();
        let duration_secs = track.duration_secs;
        let thumb_url = track.thumbnail_url.clone();
        let vid_for_next = track.id.clone();
        let needs_meta =
            track.year.is_none() || track.album_id.is_none() || track.artist_id.is_none();
        let known_album_id = track.album_id.clone();

        self.fetch_lyrics_for_track(&track, false, cx);

        if needs_meta {
            let ytm_meta = ytm.clone();
            let rt_meta = rt.clone();
            let vid_meta = track.id.clone();
            let vid_meta_cb = vid_meta.clone();
            self.spawn_track_tokio(
                rt_meta,
                async move {
                    ytm_meta
                        .fetch_track_metadata(&vid_meta, known_album_id.as_deref())
                        .await
                },
                cx,
                move |state, meta, cx| {
                    if let Some(idx) = state.queue.current_index
                        && let Some(active) = state.queue.tracks.get_mut(idx)
                        && active.id == vid_meta_cb
                    {
                        let mut changed = false;
                        let mut got_album = false;
                        if active.album.is_none() && meta.album.is_some() {
                            active.album = meta.album;
                            changed = true;
                            got_album = true;
                        }
                        if active.album_id.is_none() && meta.album_id.is_some() {
                            active.album_id = meta.album_id;
                            changed = true;
                        }
                        if active.artist_id.is_none() && meta.artist_id.is_some() {
                            active.artist_id = meta.artist_id;
                            changed = true;
                        }
                        if active.year.is_none() && meta.year.is_some() {
                            active.year = meta.year;
                            changed = true;
                        }
                        if changed {
                            let updated_track = active.clone();
                            let cover_path = state.active_smtc_cover_path.clone();
                            if let Some(smtc) = &mut state.services.smtc {
                                smtc.update_metadata(&updated_track, cover_path.as_deref());
                            }
                            if got_album && state.motion_cover_frames.is_none() {
                                state.motion_cover_track_id = None;
                                state.sync_motion_art(cx);
                            }
                            cx.notify();
                        }
                    }
                },
            );
        }

        if let Some(cached) = self.services.audio.get_cached(&track.id) {
            if let Some(year) = cached.release_year
                && let Some(idx) = self.queue.current_index
                && let Some(active) = self.queue.tracks.get_mut(idx)
                && active.id == track.id
                && active.year.is_none()
            {
                active.year = Some(year);
            }
            self.services.audio.send(AudioCommand::PlayFile {
                track_id: track.id.clone(),
                path: cached.path,
                total_len: cached.total_len,
                format_hint: cached.format_hint,
                duration_secs,
                crossfade_in,
            });
        } else {
            let rt_dl = rt.clone();
            self.spawn_track_tokio(
                rt,
                async move { ytm.resolve_audio_stream(&track_id).await },
                cx,
                move |state, res, cx| {
                    if state.active_playback_seq != seq {
                        return;
                    }
                    match res {
                        Ok(resolved) => {
                            if let Some(year) = resolved.release_year.clone()
                                && let Some(idx) = state.queue.current_index
                                && let Some(active) = state.queue.tracks.get_mut(idx)
                                && active.id == track.id
                                && active.year.is_none()
                            {
                                active.year = Some(year);
                                cx.notify();
                            }
                            if state.services.audio.try_mark_prefetch_inflight(&track.id) {
                                state.services.audio.download_and_cache(
                                    rt_dl.clone(),
                                    track.id.clone(),
                                    resolved.clone(),
                                );
                            }
                            state.services.audio.send(AudioCommand::PlayUrl {
                                track_id: track.id.clone(),
                                url: resolved.url,
                                user_agent: resolved.user_agent,
                                content_length: resolved.content_length,
                                format_hint: resolved.format_hint,
                                duration_secs,
                                crossfade_in,
                            });
                        }
                        Err(err) => {
                            let msg = err.to_string();
                            tracing::error!("stream resolution error: {msg}");
                            state.is_buffering = false;
                            state.is_playing = false;
                            state.error_banner = Some(msg);
                            cx.notify();
                        }
                    }
                },
            );
        }

        if let Some(thumb) = thumb_url {
            self.ensure_image(&thumb, 128, cx);
            self.load_active_cover_and_palette(&thumb, seq, cx);
        } else {
            self.ambient_palette = AmbientPalette::default();
        }

        if fetch_up_next && self.radio_enabled {
            self.fetch_and_append_up_next(vid_for_next, seq, cx);
        } else {
            self.ensure_infinite_radio(cx);
        }
        self.prefetch_queue_audio(cx);
        if self.karaoke_settings.enabled {
            self.sync_karaoke_pipeline(cx);
        }
    }

    fn prefetch_queue_audio(&mut self, cx: &mut Context<Self>) {
        self._audio_prefetch_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            let _ = this.update(cx, |state, cx| {
                state.run_prefetch_queue_audio();
                state.prefetch_queue_images(cx);
            });
        }));
    }

    fn run_prefetch_queue_audio(&self) {
        let Some(cur_idx) = self.queue.current_index else {
            return;
        };
        let len = self.queue.tracks.len();
        if len == 0 {
            return;
        }
        let max_prefetch = if self.game_mode { 2 } else { 3 };
        let mut target_ids: Vec<String> = Vec::with_capacity(max_prefetch);
        let steps = if self.repeat_mode == RepeatMode::All {
            len.min(max_prefetch)
        } else {
            (len - cur_idx).min(max_prefetch)
        };
        for offset in 0..steps {
            let idx = (cur_idx + offset) % len;
            let id = &self.queue.tracks[idx].id;
            if !target_ids.iter().any(|existing| existing == id) {
                target_ids.push(id.clone());
            }
        }
        self.services.audio.set_pinned(target_ids.clone());

        for tid in target_ids.into_iter().skip(1) {
            if !self.services.audio.try_mark_prefetch_inflight(&tid) {
                continue;
            }
            let ytm = self.services.ytm.clone();
            let audio = self.services.audio.clone();
            let rt = self.services.runtime.clone();
            self.services.runtime.spawn(async move {
                match ytm.resolve_audio_stream(&tid).await {
                    Ok(resolved) => {
                        audio.download_and_cache(rt, tid, resolved);
                    }
                    Err(_) => {
                        audio.clear_prefetch_inflight(&tid);
                    }
                }
            });
        }
    }

    fn fallback_search_videos_for_queue(&self, exclude_id: &str) -> Vec<Track> {
        let source_videos: Option<&Vec<Track>> = match &self.search_results {
            LoadState::Loaded(res) if !res.videos.is_empty() => Some(&res.videos),
            _ => match &self.live_search_results {
                LoadState::Loaded(res) if !res.videos.is_empty() => Some(&res.videos),
                _ => None,
            },
        };
        source_videos
            .map(|videos| {
                videos
                    .iter()
                    .filter(|t| t.id != exclude_id)
                    .take(15)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    fn fetch_and_append_up_next(&mut self, seed_video_id: String, seq: u64, cx: &mut Context<Self>) {
        self.radio_fetching = true;
        self.radio_fetch_seq = self.radio_fetch_seq.wrapping_add(1);
        let rseq = self.radio_fetch_seq;
        let seed_artist_id = self
            .current_track()
            .filter(|t| t.id == seed_video_id)
            .and_then(|t| t.artist_id.clone());
        let seed_is_video = self
            .current_track()
            .filter(|t| t.id == seed_video_id)
            .is_some_and(|t| t.is_video);
        let ytm = self.services.ytm.clone();
        let rt = self.services.runtime.clone();
        let vid_for_cb = seed_video_id.clone();
        self.spawn_track_tokio(
            rt,
            async move {
                ytm.fetch_up_next(&seed_video_id, seed_artist_id.as_deref())
                    .await
            },
            cx,
            move |state, res, cx| {
                if state.radio_fetch_seq == rseq {
                    state.radio_fetching = false;
                }
                if state.active_playback_seq == seq {
                    let mut related = res.unwrap_or_default();
                    if related.is_empty() && seed_is_video {
                        related = state.fallback_search_videos_for_queue(&vid_for_cb);
                    }
                    if !related.is_empty() {
                        state.queue.append_up_next(related);
                        state.prefetch_queue_images(cx);
                        state.prefetch_queue_audio(cx);
                        cx.notify();
                    }
                }
            },
        );
    }

    fn ensure_infinite_radio(&mut self, cx: &mut Context<Self>) {
        if !self.radio_enabled || self.radio_fetching {
            return;
        }
        let Some(cur_idx) = self.queue.current_index else {
            return;
        };
        let remaining = self.queue.tracks.len().saturating_sub(cur_idx + 1);
        if remaining > 2 {
            return;
        }
        let Some(seed_track) = self
            .queue
            .tracks
            .last()
            .or_else(|| self.current_track())
            .cloned()
        else {
            return;
        };
        let seed_id = seed_track.id;
        let seed_artist_id = seed_track.artist_id;
        let seed_is_video = seed_track.is_video;
        self.radio_fetching = true;
        self.radio_fetch_seq = self.radio_fetch_seq.wrapping_add(1);
        let rseq = self.radio_fetch_seq;
        let ytm = self.services.ytm.clone();
        let rt = self.services.runtime.clone();
        let seed_id_cb = seed_id.clone();
        self.spawn_tokio(
            rt,
            async move { ytm.fetch_up_next(&seed_id, seed_artist_id.as_deref()).await },
            cx,
            move |state, res, cx| {
                if state.radio_fetch_seq != rseq {
                    return;
                }
                state.radio_fetching = false;
                let mut related = res.unwrap_or_default();
                if related.is_empty() && seed_is_video {
                    related = state.fallback_search_videos_for_queue(&seed_id_cb);
                }
                if !related.is_empty() {
                    let before = state.queue.tracks.len();
                    state.queue.append_up_next(related);
                    if state.queue.tracks.len() > before {
                        state.prefetch_queue_images(cx);
                        state.prefetch_queue_audio(cx);
                        cx.notify();
                    }
                }
            },
        );
    }

    fn load_active_cover_and_palette(&mut self, url: &str, seq: u64, cx: &mut Context<Self>) {
        if self.game_mode {
            return;
        }
        let images = self.services.images.clone();
        let rt = self.services.runtime.clone();
        let url_owned = url.to_string();
        let shader = self.shader_settings;
        let active_seq = self.active_playback_seq_atomic.clone();
        self.spawn_track_tokio(
            rt,
            async move {
                images
                    .load_active_artwork_cancellable(&url_owned, shader, &active_seq, seq)
                    .await
            },
            cx,
            move |state, res, cx| {
                if let Some(artwork) = res
                    && state.active_playback_seq == seq
                {
                    if let Some(old_hi) = state.active_cover_hi.replace(artwork.hi_res) {
                        state.queue_atlas_drop(old_hi);
                    }
                    if state.shader_settings.enabled
                        && let Some(new_frames) = artwork.blurred_frames
                    {
                        let displaced_prev = state.prev_cover_blurred_frames.take();
                        if let Some(old_prev) = displaced_prev {
                            state.queue_atlas_drop(old_prev);
                        }
                        state.prev_cover_blurred_frames =
                            state.active_cover_blurred_frames.replace(new_frames);
                    } else {
                        state.release_shader_frames();
                    }
                    state.active_cover_source = Some(artwork.source_img);
                    state.active_cover_luminance = artwork.cover_luminance;
                    state.ambient_palette = artwork.palette;
                    state.active_smtc_cover_path = artwork.local_cover_path.clone();
                    if let (Some(track), Some(smtc)) =
                        (state.queue.current_track(), &mut state.services.smtc)
                        && state.active_smtc_cover_path.is_some()
                    {
                        smtc.update_metadata(track, state.active_smtc_cover_path.as_deref());
                    }
                    state.shader_transition_gen = state.shader_transition_gen.wrapping_add(1);
                    let trans_gen = state.shader_transition_gen;
                    let trans_ms = state
                        .shader_settings
                        .transition_duration_ms
                        .clamp(150, 2500) as u64;
                    if state.prev_cover_blurred_frames.is_some() {
                        state._prev_cover_clear_task = Some(cx.spawn(async move |this, cx| {
                            cx.background_executor()
                                .timer(Duration::from_millis(trans_ms + 120))
                                .await;
                            let _ = this.update(cx, |s, cx| {
                                if s.shader_transition_gen == trans_gen
                                    && let Some(old_prev) = s.prev_cover_blurred_frames.take()
                                {
                                    s.queue_atlas_drop(old_prev);
                                    cx.notify();
                                }
                            });
                        }));
                    } else {
                        state._prev_cover_clear_task = None;
                    }
                    state.image_version = state.image_version.wrapping_add(1);
                    state.sync_ambient_timer(cx);
                    cx.notify();
                }
            },
        );
    }

    fn fetch_lyrics_for_track(&mut self, track: &Track, force: bool, cx: &mut Context<Self>) {
        if self.game_mode {
            return;
        }
        self.lyrics_lookup_attempts.clear();
        self.fetch_lyrics_for_track_with_options(
            track,
            LyricsFetchOptions {
                force_refresh: force,
                ..Default::default()
            },
            cx,
        );
    }

    fn fetch_lyrics_for_track_with_options(
        &mut self,
        track: &Track,
        options: LyricsFetchOptions,
        cx: &mut Context<Self>,
    ) {
        if self.game_mode {
            return;
        }
        self.lyrics_seq = self.lyrics_seq.wrapping_add(1);
        let seq = self.lyrics_seq;
        let is_targeted = options.target_source.is_some();
        self.lyrics = LoadState::Loading;
        cx.notify();

        let lyrics = self.services.lyrics.clone();
        let rt = self.services.runtime.clone();
        let vid = track.id.clone();
        let title = track.title.clone();
        let artist = track.artist.clone();
        let duration_secs = track.duration_secs;
        let cfg = self.lyrics_settings.clone();

        self.spawn_track_tokio(
            rt,
            async move {
                let mut outcome = lyrics
                    .fetch_lyrics_with_options(
                        &vid,
                        &title,
                        &artist,
                        duration_secs,
                        &cfg.source_order,
                        options,
                    )
                    .await?;
                if let Some(data) = outcome.data.take() {
                    let enhanced = if cfg.translate_lyrics || cfg.romanize_lyrics {
                        lyrics
                            .enhance_lyrics(
                                data,
                                &cfg.translation_lang,
                                cfg.translate_lyrics,
                                cfg.romanize_lyrics,
                            )
                            .await
                    } else {
                        data
                    };
                    outcome.data = Some(enhanced);
                }
                Ok::<LyricsFetchOutcome, crate::error::LyricsError>(outcome)
            },
            cx,
            move |state, res, cx| {
                if state.lyrics_seq != seq {
                    return;
                }
                match res {
                    Ok(outcome) => {
                        if is_targeted {
                            for (src, status) in outcome.attempts {
                                if let Some(existing) = state
                                    .lyrics_lookup_attempts
                                    .iter_mut()
                                    .find(|(s, _)| *s == src)
                                {
                                    existing.1 = status;
                                } else {
                                    state.lyrics_lookup_attempts.push((src, status));
                                }
                            }
                        } else {
                            state.lyrics_lookup_attempts = outcome.attempts;
                        }
                        state.lyrics = match outcome.data {
                            Some(data) => LoadState::Loaded(data),
                            None => LoadState::Idle,
                        };
                    }
                    Err(err) => {
                        state.lyrics = LoadState::Error(err.to_string());
                    }
                }
                state.sync_lyrics_timer(cx);
                cx.notify();
            },
        );
    }

    pub fn ambient_timer_active(&self) -> bool {
        self.ambient_task.is_some()
    }

    fn teardown_motion_art(&mut self) {
        self.motion_seq = self.motion_seq.wrapping_add(1);
        if let Some(cancel) = self.motion_decode_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self._motion_lookup_task = None;
        self._motion_teardown_task = None;
        self.motion_tick_task = None;
        if let Some(old) = self.motion_cover_frames.take() {
            self.queue_atlas_drop(old);
        }
        self.motion_cover_frame_idx = 0;
        self.motion_ambient_divider = 0;
        self.motion_cover_track_id = None;
    }

    fn sync_motion_tick(&mut self, cx: &mut Context<Self>) {
        let window_visible =
            !self.window_minimized && is_hwnd_visible_and_not_minimized(self.native_hwnd);
        // When ambient_task (50 ms / 20 Hz) is active, it drives motion frames at 10 Hz every 2nd tick.
        let should_run = self.ambient_task.is_none()
            && self.shader_settings.animated_cover_art
            && self
                .motion_cover_frames
                .as_ref()
                .is_some_and(|f| f.frame_count() > 1)
            && matches!(self.route, Route::Expanded(_))
            && self.is_playing
            && window_visible;
        if !should_run {
            self.motion_tick_task = None;
            return;
        }
        if self.motion_tick_task.is_some() {
            return;
        }
        let fps = self.motion_cover_fps.clamp(6.0, 12.0);
        let interval = Duration::from_millis((1000.0 / fps).round() as u64);
        self.motion_tick_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(interval).await;
                let keep_going = this
                    .update(cx, |state, cx| {
                        let visible = !state.window_minimized
                            && is_hwnd_visible_and_not_minimized(state.native_hwnd);
                        let total = state
                            .motion_cover_frames
                            .as_ref()
                            .map(|f| f.frame_count())
                            .unwrap_or(0);
                        let active = state.ambient_task.is_none()
                            && state.shader_settings.animated_cover_art
                            && total > 1
                            && matches!(state.route, Route::Expanded(_))
                            && state.is_playing
                            && visible;
                        if !active {
                            state.motion_tick_task = None;
                            return false;
                        }
                        state.motion_cover_frame_idx =
                            (state.motion_cover_frame_idx + 1) % total;
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));
    }

    fn sync_motion_art(&mut self, cx: &mut Context<Self>) {
        if self.game_mode || !self.shader_settings.animated_cover_art {
            self.teardown_motion_art();
            return;
        }
        let Some(track) = self.current_track().cloned() else {
            self.teardown_motion_art();
            return;
        };
        if self.motion_cover_track_id.as_deref() != Some(track.id.as_str()) {
            self.teardown_motion_art();
        }

        let in_expanded = matches!(self.route, Route::Expanded(_));
        if !in_expanded {
            self._motion_lookup_task = None;
            self.sync_motion_tick(cx);
            if self.motion_cover_frames.is_some() && self._motion_teardown_task.is_none() {
                let seq = self.motion_seq;
                self._motion_teardown_task = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_secs(5)).await;
                    let _ = this.update(cx, |state, cx| {
                        if state.motion_seq == seq
                            && (!matches!(state.route, Route::Expanded(_))
                                || !state.shader_settings.animated_cover_art)
                        {
                            state.teardown_motion_art();
                            cx.notify();
                        }
                    });
                }));
            }
            return;
        }

        self._motion_teardown_task = None;
        self.sync_motion_tick(cx);

        if self.motion_cover_frames.is_some()
            || self.motion_cover_track_id.as_deref() == Some(track.id.as_str())
        {
            return;
        }

        // Delay lookup & MP4 download until audio has started so it never stalls initial buffering.
        if !self.is_playing || self.is_buffering {
            return;
        }

        self.motion_cover_track_id = Some(track.id.clone());
        self.motion_seq = self.motion_seq.wrapping_add(1);
        let seq = self.motion_seq;
        let cancel = Arc::new(AtomicBool::new(false));
        self.motion_decode_cancel = Some(cancel.clone());
        let track_id_cb = track.id.clone();
        let motion_art = self.services.motion_art.clone();
        let rt = self.services.runtime.clone();

        self._motion_lookup_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            let should_continue = this
                .update(cx, |state, _| {
                    state.motion_seq == seq
                        && state.shader_settings.animated_cover_art
                        && matches!(state.route, Route::Expanded(_))
                        && state.is_playing
                        && !state.is_buffering
                        && state.current_track_id() == Some(track_id_cb.as_str())
                })
                .unwrap_or(false);
            if !should_continue {
                return;
            }
            let (tx, rx) = tokio::sync::oneshot::channel();
            rt.spawn(async move {
                if cancel.load(Ordering::Relaxed) {
                    let _ = tx.send(None);
                    return;
                }
                let Some((cache_key, mp4_path)) = motion_art.resolve_and_download(&track).await
                else {
                    let _ = tx.send(None);
                    return;
                };
                if cancel.load(Ordering::Relaxed) {
                    let _ = tx.send(None);
                    return;
                }
                let cancel_blk = cancel.clone();
                let decoded =
                    tokio::task::spawn_blocking(move || decode_motion_loop(&mp4_path, &cancel_blk))
                        .await
                        .ok()
                        .flatten();
                if decoded.is_none() && !cancel.load(Ordering::Relaxed) {
                    motion_art.mark_session_unsupported(&cache_key);
                }
                let _ = tx.send(decoded);
            });
            let Ok(Some(loop_data)) = rx.await else {
                return;
            };
            let _ = this.update(cx, |state, cx| {
                if state.motion_seq != seq
                    || !state.shader_settings.animated_cover_art
                    || !matches!(state.route, Route::Expanded(_))
                    || state.current_track_id() != Some(track_id_cb.as_str())
                {
                    return;
                }
                if let Some(old) = state.motion_cover_frames.replace(loop_data.frames) {
                    state.queue_atlas_drop(old);
                }
                state.motion_cover_frame_idx = 0;
                state.motion_cover_fps = loop_data.fps;
                state.motion_cover_fade_gen = state.motion_cover_fade_gen.wrapping_add(1);
                state.sync_motion_tick(cx);
                cx.notify();
            });
        }));
    }

    fn desired_lyrics_timer_ms(&self) -> Option<u64> {
        let window_visible =
            !self.window_minimized && is_hwnd_visible_and_not_minimized(self.native_hwnd);
        let on_lyrics_tab = matches!(self.route, Route::Expanded(ExpandedTab::Lyrics));
        let is_rich_word = matches!(
            &self.lyrics,
            LoadState::Loaded(data) if data.sync_kind == SyncKind::RichWord
        );
        lyrics_timer_interval_ms_in_mode(
            self.game_mode,
            self.is_playing,
            window_visible,
            on_lyrics_tab,
            self.ambient_task.is_some(),
            is_rich_word,
            self.lyrics_settings.word_sync,
        )
    }

    fn sync_lyrics_timer(&mut self, cx: &mut Context<Self>) {
        if self.game_mode {
            self.lyrics_tick_task = None;
            self.lyrics_tick_interval_ms = 0;
            return;
        }
        let Some(desired_ms) = self.desired_lyrics_timer_ms() else {
            self.lyrics_tick_task = None;
            self.lyrics_tick_interval_ms = 0;
            return;
        };
        if self.lyrics_tick_task.is_some() && self.lyrics_tick_interval_ms == desired_ms {
            return;
        }
        self.lyrics_tick_interval_ms = desired_ms;
        let interval = Duration::from_millis(desired_ms);
        self.lyrics_tick_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(interval).await;
                let keep_going = this
                    .update(cx, |state, cx| {
                        state.window_minimized =
                            !is_hwnd_visible_and_not_minimized(state.native_hwnd);
                        if state.desired_lyrics_timer_ms() != Some(desired_ms) {
                            state.lyrics_tick_task = None;
                            state.lyrics_tick_interval_ms = 0;
                            state.sync_lyrics_timer(cx);
                            return false;
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));
    }

    fn should_run_ambient(&self) -> bool {
        let window_visible =
            !self.window_minimized && is_hwnd_visible_and_not_minimized(self.native_hwnd);
        should_run_ambient_timer_in_mode(
            self.game_mode,
            self.shader_settings.enabled,
            self.active_cover_blurred_frames.is_some(),
            matches!(self.route, Route::Expanded(_)),
            self.shader_settings.show_on_browse_pages,
            window_visible,
            self.window_focused,
            self.shader_settings.pause_when_inactive,
            self.is_playing,
            self.beat_pulse,
            self.shader_settings.animation_speed,
            self.shader_settings.audio_reactive,
        )
    }

    fn sync_ambient_timer(&mut self, cx: &mut Context<Self>) {
        if !self.should_run_ambient() {
            let was_some = self.ambient_task.take().is_some();
            if was_some {
                self.sync_lyrics_timer(cx);
                self.sync_motion_tick(cx);
            }
            return;
        }
        if self.ambient_task.is_some() {
            return;
        }
        self.lyrics_tick_task = None;
        self.lyrics_tick_interval_ms = 0;
        self.motion_tick_task = None;
        self.ambient_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let keep_going = this
                    .update(cx, |state, cx| {
                        state.window_minimized =
                            !is_hwnd_visible_and_not_minimized(state.native_hwnd);
                        if !state.should_run_ambient() {
                            state.ambient_task = None;
                            state.sync_lyrics_timer(cx);
                            state.sync_motion_tick(cx);
                            return false;
                        }
                        let total_frames = state
                            .active_cover_blurred_frames
                            .as_ref()
                            .map(|f| f.frame_count().max(1))
                            .unwrap_or(1);
                        let prev_frame = ((state.ambient_angle_deg / 360.0)
                            * (total_frames as f32))
                            .floor()
                            .max(0.0) as usize
                            % total_frames;
                        let prev_pulse = state.beat_pulse;

                        let raw_level = if state.is_playing && state.shader_settings.audio_reactive
                        {
                            state.services.audio.level()
                        } else {
                            0.0
                        };
                        state.audio_level = state.audio_level * 0.65 + raw_level * 0.35;
                        let threshold = state.shader_settings.beat_threshold.clamp(0.05, 1.0);
                        let target_pulse = if state.is_playing && raw_level >= threshold {
                            ((raw_level - threshold) / (1.0 - threshold).max(0.05)).clamp(0.25, 1.0)
                        } else {
                            0.0
                        };
                        state.beat_pulse = (state.beat_pulse * 0.80).max(target_pulse);
                        if !state.is_playing && state.beat_pulse < 0.01 {
                            state.beat_pulse = 0.0;
                            state.audio_level = 0.0;
                        }

                        if state.is_playing {
                            let base_step = 1.8 * state.shader_settings.animation_speed.max(0.0);
                            let boost = if state.shader_settings.audio_reactive {
                                1.0 + state.beat_pulse
                                    * (state.shader_settings.speed_multiplier - 1.0).max(0.0)
                            } else {
                                1.0
                            };
                            state.ambient_angle_deg =
                                (state.ambient_angle_deg + base_step * boost) % 360.0;
                        }

                        let mut motion_advanced = false;
                        if state.is_playing
                            && state.shader_settings.animated_cover_art
                            && matches!(state.route, Route::Expanded(_))
                            && let Some(m_frames) = &state.motion_cover_frames
                        {
                            let m_total = m_frames.frame_count();
                            if m_total > 1 {
                                state.motion_ambient_divider =
                                    state.motion_ambient_divider.wrapping_add(1) & 1;
                                if state.motion_ambient_divider == 0 {
                                    state.motion_cover_frame_idx =
                                        (state.motion_cover_frame_idx + 1) % m_total;
                                    motion_advanced = true;
                                }
                            }
                        }

                        let new_frame = ((state.ambient_angle_deg / 360.0)
                            * (total_frames as f32))
                            .floor()
                            .max(0.0) as usize
                            % total_frames;
                        if new_frame != prev_frame
                            || (state.beat_pulse - prev_pulse).abs() > 0.004
                            || motion_advanced
                        {
                            cx.notify();
                        }

                        if !state.should_run_ambient() {
                            state.ambient_task = None;
                            state.sync_lyrics_timer(cx);
                            state.sync_motion_tick(cx);
                            return false;
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));
    }

    fn prefetch_images_for_route(&self, cx: &mut Context<Self>) {
        match &self.route {
            Route::Home => self.prefetch_home_images(cx),
            Route::Discover => self.prefetch_discover_images(cx),
            Route::Saved => self.prefetch_saved_images(cx),
            Route::Search => {
                if let LoadState::Loaded(res) = &self.search_results {
                    self.prefetch_search_result_images(res, cx);
                }
            }
            Route::CollectionDetail(_) => self.prefetch_collection_images(cx),
            Route::ArtistDetail(_) => self.prefetch_artist_images(cx),
            Route::Expanded(_) => self.prefetch_queue_images(cx),
        }
    }

    fn prefetch_home_images(&self, cx: &mut Context<Self>) {
        for pl in &self.custom_playlists {
            if let Some(url) = pl.to_album_item().thumbnail_url {
                self.ensure_image(&url, 320, cx);
            }
            for url in pl.collage_urls() {
                self.ensure_image(&url, 320, cx);
            }
        }
        for t in &self.home_recently_played {
            if let Some(url) = &t.thumbnail_url {
                self.ensure_image(url, 320, cx);
            }
        }
        if let LoadState::Loaded(tracks) = &self.home_picks {
            for t in tracks {
                if let Some(url) = &t.thumbnail_url {
                    self.ensure_image(url, 320, cx);
                }
            }
        }
        if let LoadState::Loaded(playlists) = &self.home_playlists {
            for p in playlists {
                if let Some(url) = &p.thumbnail_url {
                    self.ensure_image(url, 320, cx);
                }
            }
        }
    }

    fn prefetch_discover_images(&self, cx: &mut Context<Self>) {
        if let LoadState::Loaded(albums) = &self.discover_latest {
            for a in albums {
                if let Some(url) = &a.thumbnail_url {
                    self.ensure_image(url, 320, cx);
                }
            }
        }
        if let LoadState::Loaded(artists) = &self.discover_artists {
            for a in artists {
                if let Some(url) = &a.thumbnail_url {
                    self.ensure_image(url, 320, cx);
                }
            }
        }
    }

    fn prefetch_saved_images(&self, cx: &mut Context<Self>) {
        if self.game_mode {
            return;
        }
        for pl in &self.custom_playlists {
            if let Some(url) = pl.to_album_item().thumbnail_url {
                self.ensure_image(&url, 320, cx);
            }
            for url in pl.collage_urls() {
                self.ensure_image(&url, 320, cx);
            }
        }
        for t in &self.saved_tracks {
            if let Some(url) = &t.thumbnail_url {
                self.ensure_image(url, 320, cx);
            }
        }
        for a in &self.saved_albums {
            if let Some(url) = &a.thumbnail_url {
                self.ensure_image(url, 320, cx);
            }
        }
    }

    fn prefetch_live_search_images(&self, res: &SearchResults, cx: &mut Context<Self>) {
        let mut count = 0usize;
        let mut used_songs = 0usize;
        for t in res.songs.iter().take(2) {
            if let Some(url) = &t.thumbnail_url {
                self.ensure_image(url, 160, cx);
            }
            used_songs += 1;
            count += 1;
        }
        let video_slots = if used_songs < 2 { 3 - used_songs } else { 2 };
        let mut used_videos = 0usize;
        for v in res.videos.iter().take(video_slots) {
            if count >= 6 {
                break;
            }
            if let Some(url) = &v.thumbnail_url {
                self.ensure_image(url, 160, cx);
            }
            used_videos += 1;
            count += 1;
        }
        if count < 6
            && let Some(alb) = res.albums.iter().find(|a| !a.is_playlist)
        {
            if let Some(url) = &alb.thumbnail_url {
                self.ensure_image(url, 160, cx);
            }
            count += 1;
        }
        if count < 6
            && let Some(pl) = res.albums.iter().find(|a| a.is_playlist)
        {
            if let Some(url) = &pl.thumbnail_url {
                self.ensure_image(url, 160, cx);
            }
            count += 1;
        }
        if count < 6
            && let Some(art) = res.artists.first()
        {
            if let Some(url) = &art.thumbnail_url {
                self.ensure_image(url, 160, cx);
            }
            count += 1;
        }
        for t in res.songs.iter().skip(used_songs) {
            if count >= 6 {
                break;
            }
            if let Some(url) = &t.thumbnail_url {
                self.ensure_image(url, 160, cx);
            }
            count += 1;
        }
        for v in res.videos.iter().skip(used_videos) {
            if count >= 6 {
                break;
            }
            if let Some(url) = &v.thumbnail_url {
                self.ensure_image(url, 160, cx);
            }
            count += 1;
        }
    }

    fn prefetch_search_result_images(&self, res: &SearchResults, cx: &mut Context<Self>) {
        for t in &res.songs {
            if let Some(url) = &t.thumbnail_url {
                self.ensure_image(url, 160, cx);
            }
        }
        for v in &res.videos {
            if let Some(url) = &v.thumbnail_url {
                self.ensure_image(url, 160, cx);
            }
        }
        for a in &res.albums {
            if let Some(url) = &a.thumbnail_url {
                self.ensure_image(url, 320, cx);
            }
        }
        for a in &res.artists {
            if let Some(url) = &a.thumbnail_url {
                self.ensure_image(url, 320, cx);
            }
        }
    }

    fn prefetch_collection_images(&self, cx: &mut Context<Self>) {
        if let LoadState::Loaded(tracks) = &self.collection_tracks {
            for t in tracks {
                if let Some(url) = &t.thumbnail_url {
                    self.ensure_image(url, 160, cx);
                }
            }
        }
    }

    fn prefetch_artist_images(&self, cx: &mut Context<Self>) {
        if let LoadState::Loaded(detail) = &self.artist_detail {
            if let Some(url) = &detail.thumbnail_url {
                self.ensure_image(url, 320, cx);
            }
            for t in &detail.tracks {
                if let Some(url) = &t.thumbnail_url {
                    self.ensure_image(url, 160, cx);
                }
            }
            for a in &detail.albums {
                if let Some(url) = &a.thumbnail_url {
                    self.ensure_image(url, 320, cx);
                }
            }
            for sim in &detail.similar_artists {
                if let Some(url) = &sim.thumbnail_url {
                    self.ensure_image(url, 320, cx);
                }
            }
        }
    }

    fn prefetch_queue_images(&self, cx: &mut Context<Self>) {
        if self.game_mode {
            return;
        }
        let len = self.queue.tracks.len();
        if len == 0 {
            return;
        }
        let cur = self.queue.current_index.unwrap_or(0).min(len - 1);
        let start = cur.saturating_sub(1);
        let end = (start + 6).min(len);
        for t in &self.queue.tracks[start..end] {
            if let Some(url) = &t.thumbnail_url {
                self.ensure_image(url, 128, cx);
            }
        }
    }

    fn spawn_track_tokio<F, T, C>(
        &mut self,
        runtime: Arc<Runtime>,
        fut: F,
        cx: &mut Context<Self>,
        on_done: C,
    ) where
        F: Future<Output = T> + Send + 'static,
        T: Send + 'static,
        C: FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let handle = runtime.spawn(async move {
            let _ = tx.send(fut.await);
        });
        self.active_track_tasks.push(handle.abort_handle());
        cx.spawn(async move |this, cx| {
            if let Ok(result) = rx.await {
                let _ = this.update(cx, |state, cx| {
                    on_done(state, result, cx);
                });
            }
        })
        .detach();
    }

    fn spawn_tokio<F, T, C>(&self, runtime: Arc<Runtime>, fut: F, cx: &mut Context<Self>, on_done: C)
    where
        F: Future<Output = T> + Send + 'static,
        T: Send + 'static,
        C: FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        runtime.spawn(async move {
            let _ = tx.send(fut.await);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(result) = rx.await {
                let _ = this.update(cx, |state, cx| {
                    on_done(state, result, cx);
                });
            }
        })
        .detach();
    }
}

pub fn is_portable_install() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("portable.txt").is_file()))
        .unwrap_or(false)
}

pub fn select_release_asset_url(assets: &[(String, String)], portable: bool) -> Option<String> {
    let find_ext = |exts: &[&str]| -> Option<String> {
        assets.iter().find_map(|(name, url)| {
            let low = name.to_ascii_lowercase();
            exts.iter().any(|ext| low.ends_with(ext)).then(|| url.clone())
        })
    };
    if portable {
        find_ext(&[".zip"]).or_else(|| find_ext(&[".exe", ".msi"]))
    } else {
        find_ext(&[".exe", ".msi"]).or_else(|| find_ext(&[".zip"]))
    }
}

pub fn should_notify_game_mode_progress(
    window_minimized: bool,
    last_notify: Option<Instant>,
    now: Instant,
) -> bool {
    if window_minimized {
        return false;
    }
    match last_notify {
        None => true,
        Some(prev) => now.saturating_duration_since(prev) >= Duration::from_secs(1),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn should_run_ambient_timer_in_mode(
    game_mode: bool,
    shader_enabled: bool,
    has_blurred_frames: bool,
    in_expanded: bool,
    show_on_browse_pages: bool,
    window_visible: bool,
    window_focused: bool,
    pause_when_inactive: bool,
    is_playing: bool,
    beat_pulse: f32,
    animation_speed: f32,
    audio_reactive: bool,
) -> bool {
    if game_mode {
        return false;
    }
    should_run_ambient_timer(
        shader_enabled,
        has_blurred_frames,
        in_expanded,
        show_on_browse_pages,
        window_visible,
        window_focused,
        pause_when_inactive,
        is_playing,
        beat_pulse,
        animation_speed,
        audio_reactive,
    )
}

pub fn lyrics_timer_interval_ms_in_mode(
    game_mode: bool,
    is_playing: bool,
    window_visible: bool,
    on_lyrics_tab: bool,
    ambient_active: bool,
    is_rich_word: bool,
    word_sync_enabled: bool,
) -> Option<u64> {
    if game_mode {
        return None;
    }
    lyrics_timer_interval_ms(
        is_playing,
        window_visible,
        on_lyrics_tab,
        ambient_active,
        is_rich_word,
        word_sync_enabled,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn should_run_ambient_timer(
    shader_enabled: bool,
    has_blurred_frames: bool,
    in_expanded: bool,
    show_on_browse_pages: bool,
    window_visible: bool,
    window_focused: bool,
    pause_when_inactive: bool,
    is_playing: bool,
    beat_pulse: f32,
    animation_speed: f32,
    audio_reactive: bool,
) -> bool {
    if !shader_enabled || !has_blurred_frames {
        return false;
    }
    if !(in_expanded || show_on_browse_pages) {
        return false;
    }
    if !window_visible {
        return false;
    }
    if pause_when_inactive && !window_focused {
        return false;
    }
    if !(is_playing || beat_pulse > 0.01) {
        return false;
    }
    animation_speed > 0.001 || (audio_reactive && (is_playing || beat_pulse > 0.01))
}

pub fn lyrics_timer_interval_ms(
    is_playing: bool,
    window_visible: bool,
    on_lyrics_tab: bool,
    ambient_active: bool,
    is_rich_word: bool,
    word_sync_enabled: bool,
) -> Option<u64> {
    if !is_playing || !window_visible || !on_lyrics_tab || ambient_active {
        return None;
    }
    if is_rich_word && word_sync_enabled {
        Some(50)
    } else {
        Some(250)
    }
}

pub fn is_hwnd_visible_and_not_minimized(hwnd: isize) -> bool {
    #[cfg(windows)]
    {
        if hwnd == 0 {
            return true;
        }
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::IsIconic(hwnd as _) == 0
                && windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(hwnd as _) != 0
        }
    }
    #[cfg(not(windows))]
    {
        let _ = hwnd;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_track(id: &str) -> Track {
        Track {
            id: id.to_string(),
            title: format!("Title {id}"),
            artist: "Artist".to_string(),
            artist_id: None,
            album: None,
            album_id: None,
            year: None,
            duration_secs: 180,
            thumbnail_url: None,
            is_video: false,
        }
    }

    #[test]
    fn queue_transitions() {
        let mut q = QueueState::default();
        assert!(q.current_track().is_none());
        assert!(q.next().is_none());
        assert!(q.prev().is_none());

        q.play_single(sample_track("a"));
        assert_eq!(q.current_track().map(|t| t.id.as_str()), Some("a"));

        q.append_up_next(vec![sample_track("a"), sample_track("b"), sample_track("c")]);
        assert_eq!(q.tracks.len(), 3);
        assert_eq!(q.next().map(|t| t.id), Some("b".to_string()));
        assert_eq!(q.next().map(|t| t.id), Some("c".to_string()));
        assert!(q.next().is_none());
        assert_eq!(q.prev().map(|t| t.id), Some("b".to_string()));
        assert_eq!(q.jump_to(0).map(|t| t.id), Some("a".to_string()));
        assert!(q.jump_to(99).is_none());

        assert!(q.play_list(Vec::new(), 0).is_none());
        assert!(q.current_track().is_none());
    }

    #[test]
    fn queue_play_next_move_and_remove() {
        let mut q = QueueState::default();
        q.play_list(
            vec![sample_track("a"), sample_track("b"), sample_track("c")],
            0,
        );
        q.insert_play_next(vec![sample_track("d")]);
        let ids: Vec<&str> = q.tracks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["a", "d", "b", "c"]);

        assert!(q.move_track(3, 1));
        let ids: Vec<&str> = q.tracks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["a", "c", "d", "b"]);
        assert_eq!(q.current_index, Some(0));

        assert!(q.move_track(0, 2));
        assert_eq!(q.current_index, Some(2));
        assert_eq!(q.current_track().map(|t| t.id.as_str()), Some("a"));

        let (removed, was_current) = q.remove_at(0);
        assert!(removed && !was_current);
        assert_eq!(q.current_index, Some(1));
        assert_eq!(q.current_track().map(|t| t.id.as_str()), Some("a"));

        let (removed, was_current) = q.remove_at(1);
        assert!(removed && was_current);
        assert_eq!(q.current_track().map(|t| t.id.as_str()), Some("b"));
    }

    #[test]
    fn queue_repeat_modes_and_shuffle() {
        let mut q = QueueState::default();
        q.play_list(vec![sample_track("a"), sample_track("b")], 0);
        assert_eq!(
            q.next_with_mode(false, RepeatMode::One, true).map(|t| t.id),
            Some("a".to_string())
        );
        assert_eq!(
            q.next_with_mode(false, RepeatMode::Off, true).map(|t| t.id),
            Some("b".to_string())
        );
        assert!(q.next_with_mode(false, RepeatMode::Off, true).is_none());
        assert_eq!(
            q.next_with_mode(false, RepeatMode::All, true).map(|t| t.id),
            Some("a".to_string())
        );
        assert_eq!(
            q.next_with_mode(true, RepeatMode::Off, true).map(|t| t.id),
            Some("b".to_string())
        );
    }

    #[test]
    fn queue_shuffle_and_prev_history() {
        let mut q = QueueState::default();
        let tracks: Vec<Track> = ["a", "b", "c", "d", "e"]
            .into_iter()
            .map(sample_track)
            .collect();
        q.play_list(tracks, 2); // start at "c"
        assert_eq!(q.current_track().map(|t| t.id.as_str()), Some("c"));

        q.set_shuffled(true, true);
        // Current track "c" stays active at index 0.
        assert_eq!(q.current_index, Some(0));
        assert_eq!(q.current_track().map(|t| t.id.as_str()), Some("c"));
        assert_eq!(q.tracks.len(), 5);

        let next1 = q.next_with_mode(true, RepeatMode::Off, true).expect("next1");
        let next2 = q.next_with_mode(true, RepeatMode::Off, true).expect("next2");
        assert_ne!(next1.id, "c");
        assert_ne!(next2.id, next1.id);

        // Previous must return to next1, then to "c".
        assert_eq!(q.prev().map(|t| t.id), Some(next1.id));
        assert_eq!(q.prev().map(|t| t.id), Some("c".to_string()));

        // Unshuffling restores original order and keeps "c" selected.
        q.set_shuffled(false, true);
        let ids: Vec<&str> = q.tracks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["a", "b", "c", "d", "e"]);
        assert_eq!(q.current_track().map(|t| t.id.as_str()), Some("c"));
    }

    #[test]
    fn queue_radio_off_scopes_repeat_and_shuffle_to_playlist() {
        let mut q = QueueState::default();
        q.play_list(vec![sample_track("p1"), sample_track("p2")], 0);
        q.append_up_next(vec![sample_track("r1"), sample_track("r2")]);
        assert_eq!(q.playlist_end_idx, 2);
        assert_eq!(q.tracks.len(), 4);

        // With radio_enabled=false, Repeat::Off stops at p2 instead of entering r1.
        assert_eq!(
            q.next_with_mode(false, RepeatMode::Off, false).map(|t| t.id),
            Some("p2".to_string())
        );
        assert!(q.next_with_mode(false, RepeatMode::Off, false).is_none());

        // With radio_enabled=false, Repeat::All loops back to p1.
        assert_eq!(
            q.next_with_mode(false, RepeatMode::All, false).map(|t| t.id),
            Some("p1".to_string())
        );

        // With radio_enabled=false, shuffle keeps radio tracks after playlist_end_idx untouched.
        q.set_shuffled(true, false);
        assert_eq!(q.tracks[2].id, "r1");
        assert_eq!(q.tracks[3].id, "r2");

        // With radio_enabled=true, playback advances into r1 after p2.
        q.jump_to(1);
        assert_eq!(
            q.next_with_mode(false, RepeatMode::Off, true).map(|t| t.id),
            Some("r1".to_string())
        );
    }

    #[test]
    fn should_run_ambient_timer_gates_idle_paused_and_minimized_states() {
        // Active case: expanded, shaders on, playing, visible, focused.
        assert!(should_run_ambient_timer(
            true, true, true, false, true, true, true, true, 0.0, 1.0, true
        ));
        // Shaders disabled -> off even in expanded.
        assert!(!should_run_ambient_timer(
            false, true, true, false, true, true, true, true, 0.0, 1.0, true
        ));
        // No blurred frames -> off.
        assert!(!should_run_ambient_timer(
            true, false, true, false, true, true, true, true, 0.0, 1.0, true
        ));
        // Paused with zero pulse -> off; paused while pulse fading out -> on.
        assert!(!should_run_ambient_timer(
            true, true, true, false, true, true, true, false, 0.0, 1.0, true
        ));
        assert!(should_run_ambient_timer(
            true, true, true, false, true, true, true, false, 0.3, 1.0, true
        ));
        // Minimized / hidden -> off.
        assert!(!should_run_ambient_timer(
            true, true, true, false, false, true, true, true, 0.0, 1.0, true
        ));
        // Unfocused respects pause_when_inactive.
        assert!(!should_run_ambient_timer(
            true, true, true, false, true, false, true, true, 0.0, 1.0, true
        ));
        assert!(should_run_ambient_timer(
            true, true, true, false, true, false, false, true, 0.0, 1.0, true
        ));
        // Browse page requires show_on_browse_pages.
        assert!(!should_run_ambient_timer(
            true, true, false, false, true, true, true, true, 0.0, 1.0, true
        ));
        assert!(should_run_ambient_timer(
            true, true, false, true, true, true, true, true, 0.0, 1.0, true
        ));
        // Speed 0 and audio_reactive false -> off.
        assert!(!should_run_ambient_timer(
            true, true, true, false, true, true, true, true, 0.0, 0.0, false
        ));
    }

    #[test]
    fn select_release_asset_url_matches_install_kind() {
        let assets = vec![
            (
                "Echo-Portable-v0.2.0-x64.zip".to_string(),
                "https://example.com/portable.zip".to_string(),
            ),
            (
                "Echo-Setup-v0.2.0-x64.exe".to_string(),
                "https://example.com/setup.exe".to_string(),
            ),
            (
                "SHA256SUMS.txt".to_string(),
                "https://example.com/sums.txt".to_string(),
            ),
        ];
        assert_eq!(
            select_release_asset_url(&assets, false).as_deref(),
            Some("https://example.com/setup.exe")
        );
        assert_eq!(
            select_release_asset_url(&assets, true).as_deref(),
            Some("https://example.com/portable.zip")
        );
    }

    #[test]
    fn lyrics_timer_interval_gates_visibility_tab_and_sync_kind() {
        assert_eq!(
            lyrics_timer_interval_ms(true, true, true, false, true, true),
            Some(50)
        );
        assert_eq!(
            lyrics_timer_interval_ms(true, true, true, false, true, false),
            Some(250)
        );
        assert_eq!(
            lyrics_timer_interval_ms(true, true, true, false, false, true),
            Some(250)
        );
        // Paused, minimized, off-tab, or ambient active -> disabled.
        assert_eq!(
            lyrics_timer_interval_ms(false, true, true, false, true, true),
            None
        );
        assert_eq!(
            lyrics_timer_interval_ms(true, false, true, false, true, true),
            None
        );
        assert_eq!(
            lyrics_timer_interval_ms(true, true, false, false, true, true),
            None
        );
        assert_eq!(
            lyrics_timer_interval_ms(true, true, true, true, true, true),
            None
        );
    }

    #[test]
    fn should_notify_game_mode_progress_throttles_and_respects_minimized() {
        let t0 = Instant::now();
        assert!(!should_notify_game_mode_progress(true, None, t0));
        assert!(should_notify_game_mode_progress(false, None, t0));
        assert!(!should_notify_game_mode_progress(
            false,
            Some(t0),
            t0 + Duration::from_millis(999)
        ));
        assert!(should_notify_game_mode_progress(
            false,
            Some(t0),
            t0 + Duration::from_millis(1000)
        ));
        assert!(!should_notify_game_mode_progress(
            true,
            Some(t0),
            t0 + Duration::from_secs(5)
        ));
    }

    #[test]
    fn game_mode_gates_ambient_and_lyrics_timers() {
        assert!(should_run_ambient_timer_in_mode(
            false, true, true, true, false, true, true, true, true, 0.0, 1.0, true
        ));
        assert!(!should_run_ambient_timer_in_mode(
            true, true, true, true, false, true, true, true, true, 0.0, 1.0, true
        ));
        assert_eq!(
            lyrics_timer_interval_ms_in_mode(false, true, true, true, false, true, true),
            Some(50)
        );
        assert_eq!(
            lyrics_timer_interval_ms_in_mode(true, true, true, true, false, true, true),
            None
        );
    }
}
