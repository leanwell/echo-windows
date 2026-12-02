use std::collections::HashSet;
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{Context, RenderImage, Task};
use tokio::runtime::Runtime;
use tokio::sync::mpsc::UnboundedReceiver;

use crate::models::{
    AlbumItem, AmbientPalette, ArtistItem, EchoPreferencesExport, ExpandedTab, LoadState,
    LyricsAlign, LyricsData, LyricsSettings, LyricsTheme, MotionSettings, RepeatMode, Route,
    SearchResults, ShaderSettings, Track,
};
use crate::services::audio::{AudioCommand, AudioEvent, AudioHandle};
use crate::services::lyrics::LyricsService;
use crate::services::smtc::{SmtcAction, WindowsSmtc};
use crate::services::storage::{
    ImageCache, LocalStore, build_frosted_backdrop, build_shader_frames,
};
use crate::services::ytm::YouTubeMusicService;

pub struct Services {
    pub runtime: Arc<Runtime>,
    pub ytm: Arc<YouTubeMusicService>,
    pub lyrics: Arc<LyricsService>,
    pub store: Arc<LocalStore>,
    pub images: Arc<ImageCache>,
    pub audio: AudioHandle,
    pub smtc: Option<WindowsSmtc>,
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
}

impl QueueState {
    pub fn current_track(&self) -> Option<&Track> {
        self.current_index.and_then(|idx| self.tracks.get(idx))
    }

    #[cfg(test)]
    pub fn play_single(&mut self, track: Track) -> Track {
        self.tracks = vec![track.clone()];
        self.current_index = Some(0);
        track
    }

    pub fn play_list(&mut self, tracks: Vec<Track>, start_index: usize) -> Option<Track> {
        if tracks.is_empty() {
            self.tracks.clear();
            self.current_index = None;
            return None;
        }
        let idx = start_index.min(tracks.len() - 1);
        self.tracks = tracks;
        self.current_index = Some(idx);
        self.current_track().cloned()
    }

    pub fn append_up_next(&mut self, extra: Vec<Track>) {
        let mut seen: HashSet<String> = self.tracks.iter().map(|t| t.id.clone()).collect();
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
            self.current_index = (!self.tracks.is_empty()).then_some(0);
            return;
        };
        let insert_ids: HashSet<String> = filtered.iter().map(|t| t.id.clone()).collect();
        let mut idx = 0usize;
        while idx < self.tracks.len() {
            if idx > cur && insert_ids.contains(&self.tracks[idx].id) {
                self.tracks.remove(idx);
            } else {
                idx += 1;
            }
        }
        let insert_at = (cur + 1).min(self.tracks.len());
        self.tracks.splice(insert_at..insert_at, filtered);
    }

    pub fn move_track(&mut self, from: usize, to: usize) -> bool {
        if from >= self.tracks.len() || to >= self.tracks.len() || from == to {
            return false;
        }
        let item = self.tracks.remove(from);
        self.tracks.insert(to, item);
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

    pub fn next_with_mode(&mut self, shuffle: bool, repeat: RepeatMode) -> Option<Track> {
        let idx = self.current_index?;
        if repeat == RepeatMode::One {
            return self.current_track().cloned();
        }
        if shuffle && self.tracks.len() > 1 {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.subsec_nanos() as usize)
                .unwrap_or(1);
            let step = (nanos % (self.tracks.len() - 1)) + 1;
            let picked = (idx + step) % self.tracks.len();
            self.current_index = Some(picked);
            return self.current_track().cloned();
        }
        if idx + 1 < self.tracks.len() {
            self.current_index = Some(idx + 1);
            self.current_track().cloned()
        } else if repeat == RepeatMode::All && !self.tracks.is_empty() {
            self.current_index = Some(0);
            self.current_track().cloned()
        } else {
            None
        }
    }

    pub fn prev(&mut self) -> Option<Track> {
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
            self.current_index = Some(index);
            self.current_track().cloned()
        } else {
            None
        }
    }
}

pub const DEFAULT_UI_SCALE: f32 = 0.78;
pub const TOAST_DURATION_MS: u64 = 2600;

pub struct EchoState {
    pub services: Services,
    pub route: Route,
    pub previous_dashboard_route: Route,
    pub last_expanded_tab: ExpandedTab,
    pub search_open: bool,
    pub search_query: String,
    pub search_results: LoadState<SearchResults>,
    pub search_history: Vec<String>,
    pub live_search_query: String,
    pub live_search_results: LoadState<SearchResults>,
    pub ui_scale: f32,

    pub home_picks: LoadState<Vec<Track>>,
    pub home_playlists: LoadState<Vec<AlbumItem>>,
    pub discover_latest: LoadState<Vec<AlbumItem>>,
    pub discover_artists: LoadState<Vec<ArtistItem>>,
    pub collection_tracks: LoadState<Vec<Track>>,

    pub saved_tracks: Vec<Track>,
    pub saved_albums: Vec<AlbumItem>,
    pub saved_track_ids: HashSet<String>,
    pub saved_album_ids: HashSet<String>,

    pub queue: QueueState,
    pub is_playing: bool,
    pub is_buffering: bool,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub volume: f32,
    pub muted: bool,
    pub shuffle: bool,
    pub repeat_mode: RepeatMode,
    pub lyrics_settings: LyricsSettings,
    pub shader_settings: ShaderSettings,
    pub motion_settings: MotionSettings,
    pub crossfade_enabled: bool,
    pub crossfade_intensity: f32,
    pub expanded_fullscreen: bool,
    pub error_banner: Option<String>,
    pub toast_message: Option<String>,

    pub lyrics: LoadState<LyricsData>,
    pub ambient_palette: AmbientPalette,
    pub ambient_angle_deg: f32,
    pub active_cover_hi: Option<Arc<RenderImage>>,
    pub active_cover_blurred_frames: Option<Arc<RenderImage>>,
    pub prev_cover_blurred_frames: Option<Arc<RenderImage>>,
    pub active_cover_source: Option<Arc<image::DynamicImage>>,
    pub active_cover_luminance: f32,
    pub audio_level: f32,
    pub beat_pulse: f32,
    pub shader_transition_gen: u64,
    pub frosted_backdrop: Option<Arc<RenderImage>>,
    pub window_focused: bool,
    pub image_version: u64,

    last_progress_instant: Option<Instant>,
    active_playback_seq: u64,
    lyrics_seq: u64,
    live_search_seq: u64,
    toast_seq: u64,
    shader_rebuild_seq: u64,
    ambient_task: Option<Task<()>>,
    lyrics_tick_task: Option<Task<()>>,
    _live_search_task: Option<Task<()>>,
    _toast_task: Option<Task<()>>,
    _shader_rebuild_task: Option<Task<()>>,
    _prev_cover_clear_task: Option<Task<()>>,
    _audio_pump_task: Option<Task<()>>,
    _smtc_pump_task: Option<Task<()>>,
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
        let lyrics_settings = services
            .store
            .get_setting("lyrics_settings")
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_str::<LyricsSettings>(&v).ok())
            .unwrap_or_default();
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
        let mut search_history = services
            .store
            .get_setting("search_history")
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_str::<Vec<String>>(&v).ok())
            .unwrap_or_default();
        search_history.truncate(6);

        services.audio.send(AudioCommand::SetVolume(if muted { 0.0 } else { volume }));
        services.audio.send(AudioCommand::SetCrossfade {
            enabled: crossfade_enabled,
            intensity: crossfade_intensity,
        });

        let mut state = Self {
            services,
            route: Route::Home,
            previous_dashboard_route: Route::Home,
            last_expanded_tab,
            search_open: false,
            search_query: String::new(),
            search_results: LoadState::Idle,
            search_history,
            live_search_query: String::new(),
            live_search_results: LoadState::Idle,
            ui_scale,
            home_picks: LoadState::Idle,
            home_playlists: LoadState::Idle,
            discover_latest: LoadState::Idle,
            discover_artists: LoadState::Idle,
            collection_tracks: LoadState::Idle,
            saved_tracks,
            saved_albums,
            saved_track_ids,
            saved_album_ids,
            queue: QueueState::default(),
            is_playing: false,
            is_buffering: false,
            position_ms: 0,
            duration_ms: 0,
            volume,
            muted,
            shuffle,
            repeat_mode,
            lyrics_settings,
            shader_settings,
            motion_settings,
            crossfade_enabled,
            crossfade_intensity,
            expanded_fullscreen: false,
            error_banner: None,
            toast_message: None,
            lyrics: LoadState::Idle,
            ambient_palette: AmbientPalette::default(),
            ambient_angle_deg: 24.0,
            active_cover_hi: None,
            active_cover_blurred_frames: None,
            prev_cover_blurred_frames: None,
            active_cover_source: None,
            active_cover_luminance: 0.0,
            audio_level: 0.0,
            beat_pulse: 0.0,
            shader_transition_gen: 0,
            frosted_backdrop: None,
            window_focused: true,
            image_version: 0,
            last_progress_instant: None,
            active_playback_seq: 0,
            lyrics_seq: 0,
            live_search_seq: 0,
            toast_seq: 0,
            shader_rebuild_seq: 0,
            ambient_task: None,
            lyrics_tick_task: None,
            _live_search_task: None,
            _toast_task: None,
            _shader_rebuild_task: None,
            _prev_cover_clear_task: None,
            _audio_pump_task: None,
            _smtc_pump_task: None,
        };

        state.start_event_pumps(audio_rx, smtc_rx, cx);
        state.load_frosted_backdrop(cx);
        state.prefetch_saved_images(cx);
        state.load_home(cx);
        state.load_discover(cx);
        state
    }

    fn load_frosted_backdrop(&self, cx: &mut Context<Self>) {
        let rt = self.services.runtime.clone();
        self.spawn_tokio(
            rt,
            async move {
                tokio::task::spawn_blocking(|| {
                    build_frosted_backdrop(include_bytes!("../../assets/backdrop.png"))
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
                    self.sync_lyrics_timer(cx);
                    cx.notify();
                }
            }
            AudioEvent::Progress {
                position_ms,
                duration_ms,
            } => {
                self.position_ms = position_ms;
                if duration_ms > 0 {
                    self.duration_ms = duration_ms;
                }
                self.last_progress_instant = Some(Instant::now());
                cx.notify();
            }
            AudioEvent::CrossfadeNext { track_id } => {
                if self.current_track_id() == Some(track_id.as_str()) {
                    let shuffle = self.shuffle;
                    let repeat = self.repeat_mode;
                    if let Some(next_track) = self.queue.next_with_mode(shuffle, repeat) {
                        self.begin_track_playback_inner(next_track, false, true, cx);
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
                    if let Some(next_track) = self.queue.next_with_mode(shuffle, repeat) {
                        self.begin_track_playback(next_track, false, cx);
                    } else {
                        if let Some(smtc) = &mut self.services.smtc {
                            smtc.set_stopped();
                        }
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
                self.sync_lyrics_timer(cx);
                cx.notify();
            }
            SmtcAction::SeekTo(pos) => self.seek_to(pos, cx),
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

    pub fn set_route(&mut self, route: Route, cx: &mut Context<Self>) {
        if matches!(
            route,
            Route::Home | Route::Discover | Route::Saved | Route::Search
        ) {
            self.previous_dashboard_route = route.clone();
        }
        self.route = route;
        self.prefetch_images_for_route(cx);
        self.sync_ambient_timer(cx);
        self.sync_lyrics_timer(cx);
        cx.notify();
    }

    pub fn toggle_expanded(&mut self, cx: &mut Context<Self>) {
        if matches!(self.route, Route::Expanded(_)) {
            self.expanded_fullscreen = false;
            self.route = self.previous_dashboard_route.clone();
        } else {
            self.route = Route::Expanded(self.last_expanded_tab);
        }
        self.prefetch_images_for_route(cx);
        self.sync_ambient_timer(cx);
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

    pub fn open_expanded_tab(&mut self, tab: ExpandedTab, cx: &mut Context<Self>) {
        self.last_expanded_tab = tab;
        let val = match tab {
            ExpandedTab::UpNext => "up_next",
            ExpandedTab::Lyrics => "lyrics",
        };
        let _ = self.services.store.set_setting("last_expanded_tab", val);
        self.route = Route::Expanded(tab);
        self.sync_ambient_timer(cx);
        self.sync_lyrics_timer(cx);
        cx.notify();
    }

    pub fn set_search_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.search_open = open;
        if !open {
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
        let trimmed = query.trim().to_string();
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
        self._live_search_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(280))
                .await;

            let (tx, rx) = tokio::sync::oneshot::channel();
            rt.spawn(async move {
                let _ = tx.send(ytm.search(&trimmed).await);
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

    pub fn dismiss_error(&mut self, cx: &mut Context<Self>) {
        self.error_banner = None;
        cx.notify();
    }

    pub fn load_home(&mut self, cx: &mut Context<Self>) {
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
                let feeds = ytm.fetch_home_feeds().await;
                (history, feeds)
            },
            cx,
            |state, (history, res), cx| match res {
                Ok((ytm_tracks, playlists)) => {
                    let mut blended = history;
                    let mut seen: HashSet<String> =
                        blended.iter().map(|t| t.id.clone()).collect();
                    for t in ytm_tracks {
                        if seen.insert(t.id.clone()) {
                            blended.push(t);
                        }
                    }
                    state.home_picks = LoadState::Loaded(blended);
                    state.home_playlists = LoadState::Loaded(playlists);
                    state.prefetch_home_images(cx);
                    cx.notify();
                }
                Err(err) => {
                    if !history.is_empty() {
                        state.home_picks = LoadState::Loaded(history);
                    } else {
                        state.home_picks = LoadState::Error(err.to_string());
                    }
                    state.home_playlists = LoadState::Error(err.to_string());
                    cx.notify();
                }
            },
        );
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
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return;
        }
        self.search_history
            .retain(|q| !q.eq_ignore_ascii_case(trimmed));
        self.search_history.insert(0, trimmed.to_string());
        self.search_history.truncate(6);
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

    pub fn submit_search(&mut self, query: String, cx: &mut Context<Self>) {
        let trimmed = query.trim().to_string();
        self.search_query = trimmed.clone();
        if trimmed.is_empty() {
            return;
        }
        self.record_search_history(&trimmed);
        self.search_open = true;
        self.route = Route::Search;
        self.search_results = LoadState::Loading;
        self.sync_ambient_timer(cx);
        self.sync_lyrics_timer(cx);
        cx.notify();

        let ytm = self.services.ytm.clone();
        let rt = self.services.runtime.clone();
        self.spawn_tokio(
            rt,
            async move { ytm.search(&trimmed).await },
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
        let album = AlbumItem {
            id: artist.id.clone(),
            title: artist.name.clone(),
            subtitle: "Top Tracks".to_string(),
            thumbnail_url: artist.thumbnail_url.clone(),
            is_playlist: false,
        };
        self.route = Route::CollectionDetail(album);
        self.collection_tracks = LoadState::Loading;
        self.sync_ambient_timer(cx);
        cx.notify();

        let ytm = self.services.ytm.clone();
        let rt = self.services.runtime.clone();
        let artist_id = artist.id;
        self.spawn_tokio(
            rt,
            async move { ytm.fetch_artist_tracks(&artist_id).await },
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

    pub fn open_collection(&mut self, album: AlbumItem, cx: &mut Context<Self>) {
        self.expanded_fullscreen = false;
        let id = album.id.clone();
        let is_playlist = album.is_playlist;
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
        let ytm = self.services.ytm.clone();
        let rt = self.services.runtime.clone();
        let id = album.id;
        let is_playlist = album.is_playlist;
        self.error_banner = None;
        self.is_buffering = true;
        cx.notify();

        self.spawn_tokio(
            rt,
            async move { ytm.fetch_collection_tracks(&id, is_playlist).await },
            cx,
            |state, res, cx| match res {
                Ok(tracks) => {
                    let seed_id = tracks.last().map(|t| t.id.clone());
                    if let Some(first) = state.queue.play_list(tracks, 0) {
                        state.begin_track_playback(first, false, cx);
                        if let Some(seed) = seed_id {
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
            self.begin_track_playback(active, fetch_up_next, cx);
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
        self.show_toast(format!("Added \"{title}\" to Up Next"), cx);
    }

    pub fn enqueue_collection(&mut self, album: AlbumItem, cx: &mut Context<Self>) {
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
                self.active_cover_hi = None;
                self.active_cover_blurred_frames = None;
                self.active_cover_source = None;
                self.active_cover_luminance = 0.0;
                if let Some(smtc) = &mut self.services.smtc {
                    smtc.set_stopped();
                }
                cx.notify();
            }
        } else {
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
        if let Some(next) = self.queue.next_with_mode(self.shuffle, effective_repeat) {
            self.begin_track_playback(next, false, cx);
        }
    }

    pub fn toggle_shuffle(&mut self, cx: &mut Context<Self>) {
        self.shuffle = !self.shuffle;
        let _ = self
            .services
            .store
            .set_setting("shuffle", if self.shuffle { "1" } else { "0" });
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
            || prev.stylized_animations != self.lyrics_settings.stylized_animations;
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
                self.lyrics_settings.align = LyricsAlign::Center;
                self.lyrics_settings.glow = true;
                self.lyrics_settings.focus_fade = true;
                self.lyrics_settings.stylized_animations = true;
                self.lyrics_settings.letter_wave = false;
                self.lyrics_settings.font_size = 32.0;
                self.lyrics_settings.line_gap = 24.0;
            }
            LyricsTheme::Hdr => {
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
                self.lyrics_settings.align = LyricsAlign::Center;
                self.lyrics_settings.glow = true;
                self.lyrics_settings.focus_fade = true;
                self.lyrics_settings.stylized_animations = true;
                self.lyrics_settings.font_size = 36.0;
                self.lyrics_settings.line_gap = 28.0;
            }
            LyricsTheme::Minimal => {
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
        if rebuild_frames {
            self.schedule_shader_rebuild(cx);
        }
        self.sync_ambient_timer(cx);
        cx.notify();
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

    pub fn reset_shader_settings(&mut self, cx: &mut Context<Self>) {
        self.shader_settings = ShaderSettings::default();
        self.lyrics_settings = LyricsSettings::default();
        self.motion_settings = MotionSettings::default();
        self.crossfade_enabled = false;
        self.crossfade_intensity = 0.50;
        let _ = self.services.store.set_setting("crossfade_enabled", "0");
        let _ = self.services.store.set_setting("crossfade_intensity", "0.50");
        self.services.audio.send(AudioCommand::SetCrossfade {
            enabled: false,
            intensity: 0.50,
        });
        if let Ok(json) = serde_json::to_string(&self.shader_settings) {
            let _ = self.services.store.set_setting("shader_settings", &json);
        }
        if let Ok(json) = serde_json::to_string(&self.lyrics_settings) {
            let _ = self.services.store.set_setting("lyrics_settings", &json);
        }
        if let Ok(json) = serde_json::to_string(&self.motion_settings) {
            let _ = self.services.store.set_setting("motion_settings", &json);
        }
        self.shader_transition_gen = self.shader_transition_gen.wrapping_add(1);
        self.schedule_shader_rebuild(cx);
        self.sync_ambient_timer(cx);
        self.sync_lyrics_timer(cx);
        self.show_toast("Reset motion, shader, lyrics, and audio settings", cx);
    }

    pub fn export_preferences_json(&self) -> String {
        let payload = EchoPreferencesExport {
            ui_scale: self.ui_scale,
            lyrics_settings: self.lyrics_settings.clone(),
            shader_settings: self.shader_settings,
            motion_settings: self.motion_settings,
            crossfade_enabled: self.crossfade_enabled,
            crossfade_intensity: self.crossfade_intensity,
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
        self.shader_settings = parsed.shader_settings;
        self.motion_settings = parsed.motion_settings;
        self.motion_settings.fluidness = self.motion_settings.fluidness.clamp(0.0, 1.5);
        self.crossfade_enabled = parsed.crossfade_enabled;
        self.crossfade_intensity = parsed.crossfade_intensity.clamp(0.10, 1.00);
        let _ = self.services.store.set_setting("ui_scale", &format!("{scale:.2}"));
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
        if let Ok(json) = serde_json::to_string(&self.lyrics_settings) {
            let _ = self.services.store.set_setting("lyrics_settings", &json);
        }
        if let Ok(json) = serde_json::to_string(&self.shader_settings) {
            let _ = self.services.store.set_setting("shader_settings", &json);
        }
        if let Ok(json) = serde_json::to_string(&self.motion_settings) {
            let _ = self.services.store.set_setting("motion_settings", &json);
        }
        self.shader_transition_gen = self.shader_transition_gen.wrapping_add(1);
        self.schedule_shader_rebuild(cx);
        self.sync_ambient_timer(cx);
        self.sync_lyrics_timer(cx);
        self.show_toast("Imported Echo settings", cx);
        true
    }

    fn schedule_shader_rebuild(&mut self, cx: &mut Context<Self>) {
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
                    if state.shader_rebuild_seq == seq {
                        state.active_cover_blurred_frames = Some(frames);
                        state.image_version = state.image_version.wrapping_add(1);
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
            self.begin_track_playback(prev, false, cx);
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

    pub fn retry_lyrics(&mut self, cx: &mut Context<Self>) {
        if let Some(track) = self.current_track().cloned() {
            self.fetch_lyrics_for_track(&track, true, cx);
        }
    }

    pub fn get_image(&self, url: &str) -> Option<Arc<RenderImage>> {
        self.services.images.get_cached(url)
    }

    pub fn ensure_image(&self, url: &str, max_dim: u32, cx: &mut Context<Self>) {
        if self.services.images.get_cached(url).is_some()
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
        self.begin_track_playback_inner(track, fetch_up_next, false, cx);
    }

    fn begin_track_playback_inner(
        &mut self,
        track: Track,
        fetch_up_next: bool,
        crossfade_in: bool,
        cx: &mut Context<Self>,
    ) {
        self.active_playback_seq = self.active_playback_seq.wrapping_add(1);
        let seq = self.active_playback_seq;

        self.error_banner = None;
        self.is_buffering = !crossfade_in;
        self.is_playing = crossfade_in;
        self.position_ms = 0;
        self.duration_ms = u64::from(track.duration_secs) * 1000;
        self.last_progress_instant = crossfade_in.then(Instant::now);
        self.active_cover_hi = None;
        self.active_cover_source = None;
        self.active_cover_luminance = 0.0;

        let _ = self.services.store.record_play(&track);
        if let Some(smtc) = &mut self.services.smtc {
            smtc.update_metadata(&track);
            smtc.update_playback(crossfade_in, Some(0));
        }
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
            self.spawn_tokio(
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
                        if active.album.is_none() && meta.album.is_some() {
                            active.album = meta.album;
                            changed = true;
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
                            cx.notify();
                        }
                    }
                },
            );
        }

        self.spawn_tokio(
            rt,
            async move { ytm.resolve_audio_stream(&track_id).await },
            cx,
            move |state, res, cx| {
                if state.active_playback_seq != seq {
                    return;
                }
                match res {
                    Ok(resolved) => {
                        if let Some(year) = resolved.release_year
                            && let Some(idx) = state.queue.current_index
                            && let Some(active) = state.queue.tracks.get_mut(idx)
                            && active.id == track.id
                            && active.year.is_none()
                        {
                            active.year = Some(year);
                            cx.notify();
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

        if let Some(thumb) = thumb_url {
            self.load_active_cover_and_palette(&thumb, seq, cx);
        } else {
            self.ambient_palette = AmbientPalette::default();
        }

        if fetch_up_next {
            self.fetch_and_append_up_next(vid_for_next, seq, cx);
        }
    }

    fn fetch_and_append_up_next(&self, seed_video_id: String, seq: u64, cx: &mut Context<Self>) {
        let ytm = self.services.ytm.clone();
        let rt = self.services.runtime.clone();
        self.spawn_tokio(
            rt,
            async move { ytm.fetch_up_next(&seed_video_id).await },
            cx,
            move |state, res, cx| {
                if state.active_playback_seq == seq
                    && let Ok(related) = res
                {
                    state.queue.append_up_next(related);
                    state.prefetch_queue_images(cx);
                    cx.notify();
                }
            },
        );
    }

    fn load_active_cover_and_palette(&self, url: &str, seq: u64, cx: &mut Context<Self>) {
        let images = self.services.images.clone();
        let rt = self.services.runtime.clone();
        let url_owned = url.to_string();
        let shader = self.shader_settings;
        self.spawn_tokio(
            rt,
            async move { images.load_active_artwork(&url_owned, shader).await },
            cx,
            move |state, res, cx| {
                if let Some(artwork) = res
                    && state.active_playback_seq == seq
                {
                    state.active_cover_hi = Some(artwork.hi_res);
                    state.prev_cover_blurred_frames =
                        state.active_cover_blurred_frames.replace(artwork.blurred_frames);
                    state.active_cover_source = Some(artwork.source_img);
                    state.active_cover_luminance = artwork.cover_luminance;
                    state.ambient_palette = artwork.palette;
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
                            let _ = this.update(cx, |s, _| {
                                if s.shader_transition_gen == trans_gen {
                                    s.prev_cover_blurred_frames = None;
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
        self.lyrics_seq = self.lyrics_seq.wrapping_add(1);
        let seq = self.lyrics_seq;
        self.lyrics = LoadState::Loading;
        cx.notify();

        let lyrics = self.services.lyrics.clone();
        let rt = self.services.runtime.clone();
        let vid = track.id.clone();
        let title = track.title.clone();
        let artist = track.artist.clone();
        let duration_secs = track.duration_secs;
        let cfg = self.lyrics_settings.clone();

        self.spawn_tokio(
            rt,
            async move {
                let fetched = lyrics
                    .fetch_lyrics(&vid, &title, &artist, duration_secs, &cfg.source_order, force)
                    .await?;
                let result = match fetched {
                    Some(data) if cfg.translate_lyrics || cfg.romanize_lyrics => Some(
                        lyrics
                            .enhance_lyrics(
                                data,
                                &cfg.translation_lang,
                                cfg.translate_lyrics,
                                cfg.romanize_lyrics,
                            )
                            .await,
                    ),
                    other => other,
                };
                Ok::<Option<LyricsData>, crate::error::LyricsError>(result)
            },
            cx,
            move |state, res, cx| {
                if state.lyrics_seq != seq {
                    return;
                }
                state.lyrics = match res {
                    Ok(Some(data)) => LoadState::Loaded(data),
                    Ok(None) => LoadState::Idle,
                    Err(err) => LoadState::Error(err.to_string()),
                };
                cx.notify();
            },
        );
    }

    pub fn ambient_timer_active(&self) -> bool {
        self.ambient_task.is_some()
    }

    fn sync_lyrics_timer(&mut self, cx: &mut Context<Self>) {
        if !self.is_playing || self.ambient_task.is_some() {
            self.lyrics_tick_task = None;
            return;
        }
        let interval = if matches!(self.route, Route::Expanded(ExpandedTab::Lyrics)) {
            if self.lyrics_settings.stylized_animations || self.lyrics_settings.letter_wave {
                Duration::from_millis(25)
            } else {
                Duration::from_millis(50)
            }
        } else {
            Duration::from_millis(250)
        };
        self.lyrics_tick_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(interval).await;
                let keep_going = this
                    .update(cx, |state, cx| {
                        if !state.is_playing || state.ambient_task.is_some() {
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

    fn sync_ambient_timer(&mut self, cx: &mut Context<Self>) {
        let active_surface = matches!(self.route, Route::Expanded(_))
            || (self.shader_settings.enabled
                && self.shader_settings.show_on_browse_pages
                && self.active_cover_blurred_frames.is_some());
        let allow_focus = !self.shader_settings.pause_when_inactive || self.window_focused;
        let should_run = active_surface && allow_focus;
        if !should_run {
            let was_some = self.ambient_task.take().is_some();
            if was_some {
                self.sync_lyrics_timer(cx);
            }
            return;
        }
        if self.ambient_task.is_some() {
            return;
        }
        self.lyrics_tick_task = None;
        self.ambient_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(33))
                    .await;
                let keep_going = this
                    .update(cx, |state, cx| {
                        let active_surface = matches!(state.route, Route::Expanded(_))
                            || (state.shader_settings.enabled
                                && state.shader_settings.show_on_browse_pages
                                && state.active_cover_blurred_frames.is_some());
                        let allow_focus =
                            !state.shader_settings.pause_when_inactive || state.window_focused;
                        if !(active_surface && allow_focus) {
                            state.ambient_task = None;
                            return false;
                        }
                        let raw_level = if state.is_playing && state.shader_settings.audio_reactive
                        {
                            state.services.audio.level()
                        } else {
                            0.0
                        };
                        state.audio_level = state.audio_level * 0.65 + raw_level * 0.35;
                        let threshold = state.shader_settings.beat_threshold.clamp(0.05, 1.0);
                        let target_pulse = if raw_level >= threshold {
                            ((raw_level - threshold) / (1.0 - threshold).max(0.05)).clamp(0.25, 1.0)
                        } else {
                            0.0
                        };
                        state.beat_pulse = (state.beat_pulse * 0.80).max(target_pulse);

                        let base_step = 1.2 * state.shader_settings.animation_speed.max(0.0);
                        let boost = if state.shader_settings.audio_reactive {
                            1.0 + state.beat_pulse
                                * (state.shader_settings.speed_multiplier - 1.0).max(0.0)
                        } else {
                            1.0
                        };
                        state.ambient_angle_deg =
                            (state.ambient_angle_deg + base_step * boost) % 360.0;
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
            Route::Expanded(_) => self.prefetch_queue_images(cx),
        }
    }

    fn prefetch_home_images(&self, cx: &mut Context<Self>) {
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
        for t in res.songs.iter().take(2) {
            if let Some(url) = &t.thumbnail_url {
                self.ensure_image(url, 160, cx);
            }
            count += 1;
        }
        if let Some(alb) = res.albums.iter().find(|a| !a.is_playlist) {
            if let Some(url) = &alb.thumbnail_url {
                self.ensure_image(url, 160, cx);
            }
            count += 1;
        }
        if let Some(pl) = res.albums.iter().find(|a| a.is_playlist) {
            if let Some(url) = &pl.thumbnail_url {
                self.ensure_image(url, 160, cx);
            }
            count += 1;
        }
        if let Some(art) = res.artists.first() {
            if let Some(url) = &art.thumbnail_url {
                self.ensure_image(url, 160, cx);
            }
            count += 1;
        }
        for t in res.songs.iter().skip(2) {
            if count >= 6 {
                break;
            }
            if let Some(url) = &t.thumbnail_url {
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

    fn prefetch_queue_images(&self, cx: &mut Context<Self>) {
        for t in &self.queue.tracks {
            if let Some(url) = &t.thumbnail_url {
                self.ensure_image(url, 160, cx);
            }
        }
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
            q.next_with_mode(false, RepeatMode::One).map(|t| t.id),
            Some("a".to_string())
        );
        assert_eq!(
            q.next_with_mode(false, RepeatMode::Off).map(|t| t.id),
            Some("b".to_string())
        );
        assert!(q.next_with_mode(false, RepeatMode::Off).is_none());
        assert_eq!(
            q.next_with_mode(false, RepeatMode::All).map(|t| t.id),
            Some("a".to_string())
        );
        assert_eq!(
            q.next_with_mode(true, RepeatMode::Off).map(|t| t.id),
            Some("b".to_string())
        );
    }
}
