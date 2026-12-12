use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Track {
    pub id: String,
    pub title: String,
    pub artist: String,
    #[serde(default)]
    pub artist_id: Option<String>,
    pub album: Option<String>,
    #[serde(default)]
    pub album_id: Option<String>,
    pub year: Option<String>,
    pub duration_secs: u32,
    pub thumbnail_url: Option<String>,
    #[serde(default)]
    pub is_video: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlbumItem {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub thumbnail_url: Option<String>,
    pub is_playlist: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomPlaylist {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub cover_url: Option<String>,
    #[serde(default)]
    pub tracks: Vec<Track>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl CustomPlaylist {
    pub fn to_album_item(&self) -> AlbumItem {
        let count = self.tracks.len();
        let subtitle = format!(
            "Playlist • {count} {}",
            if count == 1 { "song" } else { "songs" }
        );
        let thumbnail_url = self
            .cover_url
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| self.tracks.first().and_then(|t| t.thumbnail_url.clone()));
        AlbumItem {
            id: self.id.clone(),
            title: self.name.clone(),
            subtitle,
            thumbnail_url,
            is_playlist: true,
        }
    }

    /// Returns up to 4 unique track thumbnail URLs for a 2x2 collage when no custom cover is set.
    pub fn collage_urls(&self) -> Vec<String> {
        if self
            .cover_url
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
        {
            return Vec::new();
        }
        let mut urls = Vec::with_capacity(4);
        for track in &self.tracks {
            let Some(url) = track.thumbnail_url.as_deref().map(str::trim) else {
                continue;
            };
            if url.is_empty() || urls.iter().any(|existing: &String| existing == url) {
                continue;
            }
            urls.push(url.to_string());
            if urls.len() == 4 {
                break;
            }
        }
        urls
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtistItem {
    pub id: String,
    pub name: String,
    pub thumbnail_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArtistDetail {
    pub id: String,
    pub name: String,
    pub thumbnail_url: Option<String>,
    pub description: Option<String>,
    pub subscriber_count: Option<u64>,
    pub tracks: Vec<Track>,
    pub albums: Vec<AlbumItem>,
    pub similar_artists: Vec<ArtistItem>,
}

#[derive(Clone, Debug, Default)]
pub struct SearchResults {
    pub songs: Vec<Track>,
    pub videos: Vec<Track>,
    pub albums: Vec<AlbumItem>,
    pub artists: Vec<ArtistItem>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SearchFilterTab {
    #[default]
    All,
    Songs,
    Videos,
    Albums,
    Playlists,
    Artists,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LyricsSource {
    BetterLyricsUnison,
    BetterLyricsApi,
    Lrclib,
    YouTubeMusic,
    NetEase,
}

impl LyricsSource {
    pub fn all() -> [Self; 5] {
        [
            Self::BetterLyricsUnison,
            Self::BetterLyricsApi,
            Self::Lrclib,
            Self::NetEase,
            Self::YouTubeMusic,
        ]
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::BetterLyricsUnison => "Better Lyrics Unison",
            Self::BetterLyricsApi => "Better Lyrics",
            Self::Lrclib => "LRCLIB",
            Self::YouTubeMusic => "YouTube Music",
            Self::NetEase => "NetEase",
        }
    }

    pub fn kind_badge(self) -> &'static str {
        match self {
            Self::BetterLyricsUnison => "Syllable / Word",
            Self::BetterLyricsApi => "Syllable / Line",
            Self::Lrclib => "Line / Plain",
            Self::YouTubeMusic => "Plain / YTM",
            Self::NetEase => "Line / Synced",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LyricsSourceAttemptStatus {
    Found,
    NotFound,
    Error(String),
    Skipped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricsSourcePref {
    pub source: LyricsSource,
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SyncKind {
    RichWord,
    Line,
    Plain,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricWord {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricLine {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    pub words: Vec<LyricWord>,
    #[serde(default)]
    pub background_text: Option<String>,
    #[serde(default)]
    pub translation_text: Option<String>,
    #[serde(default)]
    pub romanization_text: Option<String>,
    #[serde(default)]
    pub secondary_voice: bool,
    #[serde(default)]
    pub background_start_ms: Option<u64>,
    #[serde(default)]
    pub background_end_ms: Option<u64>,
    #[serde(default)]
    pub background_words: Vec<LyricWord>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum LyricsAlign {
    Left,
    #[default]
    Center,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum LyricsTheme {
    Default,
    Hdr,
    #[default]
    Spotlight,
    Minimal,
    AppleMusic,
    DynamicBackground,
    Lucid,
}

impl LyricsTheme {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Hdr => "HDR",
            Self::Spotlight => "Spotlight",
            Self::Minimal => "Minimal",
            Self::AppleMusic => "Apple Music",
            Self::DynamicBackground => "Dynamic Background",
            Self::Lucid => "Lucid",
        }
    }

    pub fn author(self) -> &'static str {
        match self {
            Self::Default | Self::Hdr | Self::Spotlight => "by BetterLyrics",
            Self::Minimal => "by Semicolonhope",
            Self::AppleMusic => "by tposejank",
            Self::DynamicBackground => "by chengggit",
            Self::Lucid => "by drago-oo",
        }
    }

    pub fn all() -> [Self; 7] {
        [
            Self::Default,
            Self::Hdr,
            Self::Spotlight,
            Self::Minimal,
            Self::AppleMusic,
            Self::DynamicBackground,
            Self::Lucid,
        ]
    }
}

fn default_true() -> bool {
    true
}

fn default_bounce_level() -> f32 {
    1.0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LyricsSettings {
    #[serde(default)]
    pub theme: LyricsTheme,
    #[serde(default = "default_true")]
    pub glow: bool,
    pub align: LyricsAlign,
    pub font_size: f32,
    pub line_gap: f32,
    pub word_sync: bool,
    pub focus_fade: bool,
    pub show_background_vocals: bool,
    pub offset_ms: i64,
    pub stylized_animations: bool,
    pub letter_wave: bool,
    #[serde(default = "default_bounce_level")]
    pub bounce_level: f32,
    pub auto_scroll_unsynced: bool,
    pub translate_lyrics: bool,
    pub translation_lang: String,
    pub romanize_lyrics: bool,
    pub source_order: Vec<LyricsSourcePref>,
}

impl Default for LyricsSettings {
    fn default() -> Self {
        Self {
            theme: LyricsTheme::Spotlight,
            glow: true,
            align: LyricsAlign::Center,
            font_size: 32.0,
            line_gap: 24.0,
            word_sync: true,
            focus_fade: true,
            show_background_vocals: true,
            offset_ms: 0,
            stylized_animations: true,
            letter_wave: false,
            bounce_level: 1.0,
            auto_scroll_unsynced: true,
            translate_lyrics: false,
            translation_lang: "en".to_string(),
            romanize_lyrics: false,
            source_order: vec![
                LyricsSourcePref {
                    source: LyricsSource::BetterLyricsUnison,
                    enabled: true,
                },
                LyricsSourcePref {
                    source: LyricsSource::BetterLyricsApi,
                    enabled: true,
                },
                LyricsSourcePref {
                    source: LyricsSource::Lrclib,
                    enabled: true,
                },
                LyricsSourcePref {
                    source: LyricsSource::NetEase,
                    enabled: true,
                },
                LyricsSourcePref {
                    source: LyricsSource::YouTubeMusic,
                    enabled: true,
                },
            ],
        }
    }
}

impl LyricsSettings {
    pub fn normalize_sources(&mut self) {
        for src in LyricsSource::all() {
            if !self.source_order.iter().any(|p| p.source == src) {
                self.source_order.push(LyricsSourcePref {
                    source: src,
                    enabled: true,
                });
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    General,
    Look,
    Motion,
    Audio,
    Equalizer,
    Karaoke,
    Lyrics,
    Display,
    About,
}

pub const EQ_BAND_FREQS: [f32; 10] = [
    32.0, 64.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];

pub const EQ_BAND_LABELS: [&str; 10] = [
    "32 Hz", "64 Hz", "125 Hz", "250 Hz", "500 Hz", "1 kHz", "2 kHz", "4 kHz", "8 kHz", "16 kHz",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum EqPreset {
    #[default]
    Flat,
    BassBoost,
    Vocal,
    TrebleBoost,
    Acoustic,
    Electronic,
    Custom,
}

impl EqPreset {
    pub fn all_presets() -> [Self; 6] {
        [
            Self::Flat,
            Self::BassBoost,
            Self::Vocal,
            Self::TrebleBoost,
            Self::Acoustic,
            Self::Electronic,
        ]
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Flat => "Flat",
            Self::BassBoost => "Bass Boost",
            Self::Vocal => "Vocal",
            Self::TrebleBoost => "Treble",
            Self::Acoustic => "Acoustic",
            Self::Electronic => "Electronic",
            Self::Custom => "Custom",
        }
    }

    pub fn gains_db(self) -> [f32; 10] {
        match self {
            Self::Flat | Self::Custom => [0.0; 10],
            Self::BassBoost => [6.0, 5.0, 3.5, 1.5, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0],
            Self::Vocal => [-2.0, -1.5, -0.5, 1.5, 3.5, 4.5, 4.0, 2.5, 1.0, 0.0],
            Self::TrebleBoost => [0.0, 0.0, 0.0, 0.0, 0.5, 1.5, 3.0, 4.5, 5.5, 6.0],
            Self::Acoustic => [2.5, 2.0, 1.0, 0.5, 1.5, 2.0, 2.5, 3.0, 2.5, 1.5],
            Self::Electronic => [4.5, 4.0, 1.5, 0.0, -1.5, 0.5, 2.0, 3.5, 4.5, 5.0],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EqSettings {
    pub enabled: bool,
    pub preset: EqPreset,
    pub bands_db: [f32; 10],
}

impl Default for EqSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            preset: EqPreset::Flat,
            bands_db: [0.0; 10],
        }
    }
}

impl EqSettings {
    pub fn clamped(mut self) -> Self {
        for g in &mut self.bands_db {
            *g = g.clamp(-12.0, 12.0);
        }
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum KaraokeMethod {
    #[default]
    HardPhaseCancel,
    SpectralCenter,
    YtmInstrumental,
    AiStemSeparation,
}

impl KaraokeMethod {
    pub fn all() -> [Self; 4] {
        [
            Self::HardPhaseCancel,
            Self::SpectralCenter,
            Self::YtmInstrumental,
            Self::AiStemSeparation,
        ]
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::HardPhaseCancel => "Hard Phase Cancel",
            Self::SpectralCenter => "Spectral STFT",
            Self::YtmInstrumental => "YTM Instrumental",
            Self::AiStemSeparation => "AI Stem Separation",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::HardPhaseCancel => "Hard L-R",
            Self::SpectralCenter => "Spectral",
            Self::YtmInstrumental => "YTM",
            Self::AiStemSeparation => "AI Stem",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::HardPhaseCancel => "Instant 24 dB/oct Linkwitz-Riley M/S with adaptive pan balance.",
            Self::SpectralCenter => "Real-time 2048-pt STFT coherence masking for vocals & reverb.",
            Self::YtmInstrumental => "Auto-swaps to a duration-matched YouTube Music instrumental.",
            Self::AiStemSeparation => "Local ONNX MDX-Net neural stem separation (DirectML / CPU).",
        }
    }

    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::SpectralCenter,
            2 => Self::YtmInstrumental,
            3 => Self::AiStemSeparation,
            _ => Self::HardPhaseCancel,
        }
    }

    pub fn to_u8(self) -> u8 {
        match self {
            Self::HardPhaseCancel => 0,
            Self::SpectralCenter => 1,
            Self::YtmInstrumental => 2,
            Self::AiStemSeparation => 3,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum KaraokeDspFallback {
    #[default]
    HardPhaseCancel,
    SpectralCenter,
}

impl KaraokeDspFallback {
    pub fn all() -> [Self; 2] {
        [Self::HardPhaseCancel, Self::SpectralCenter]
    }

    pub fn to_method(self) -> KaraokeMethod {
        match self {
            Self::HardPhaseCancel => KaraokeMethod::HardPhaseCancel,
            Self::SpectralCenter => KaraokeMethod::SpectralCenter,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::HardPhaseCancel => "Hard Phase Cancel",
            Self::SpectralCenter => "Spectral STFT",
        }
    }

    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::SpectralCenter,
            _ => Self::HardPhaseCancel,
        }
    }

    pub fn to_u8(self) -> u8 {
        match self {
            Self::HardPhaseCancel => 0,
            Self::SpectralCenter => 1,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum KaraokeRuntimeStatus {
    #[default]
    Off,
    DspActive(KaraokeMethod),
    SearchingYtm,
    YtmMatched {
        matched: Track,
        candidates: Vec<Track>,
    },
    YtmFallbackDsp {
        reason: String,
        candidates: Vec<Track>,
    },
    AiModelMissing,
    AiDownloadingModel {
        progress: f32,
    },
    AiSeparating {
        progress: f32,
        using_preview: bool,
        backend: String,
    },
    AiReady {
        track_id: String,
        backend: String,
    },
    Error(String),
}

impl KaraokeRuntimeStatus {
    pub fn badge_label(&self) -> Option<String> {
        match self {
            Self::Off => None,
            Self::DspActive(m) => Some(m.short_label().to_string()),
            Self::SearchingYtm => Some("Searching...".to_string()),
            Self::YtmMatched { .. } => Some("YTM".to_string()),
            Self::YtmFallbackDsp { .. } => Some("DSP Fallback".to_string()),
            Self::AiModelMissing => Some("AI Model Needed".to_string()),
            Self::AiDownloadingModel { progress } => {
                Some(format!("Model {}%", (progress.clamp(0.0, 1.0) * 100.0).round() as u32))
            }
            Self::AiSeparating { progress, .. } => {
                Some(format!("AI {}%", (progress.clamp(0.0, 1.0) * 100.0).round() as u32))
            }
            Self::AiReady { .. } => Some("AI Ready".to_string()),
            Self::Error(_) => Some("Karaoke Err".to_string()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KaraokeSettings {
    pub enabled: bool,
    pub method: KaraokeMethod,
    pub fallback_dsp: KaraokeDspFallback,
    pub vocal_reduction: f32,
    pub low_cut_hz: f32,
    pub high_cut_hz: f32,
    pub side_boost: f32,
    pub spectral_aggressiveness: f32,
    pub spectral_pan_tolerance: f32,
    pub ytm_max_duration_diff_secs: u32,
    pub ai_preview_dsp: bool,
}

impl Default for KaraokeSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            method: KaraokeMethod::HardPhaseCancel,
            fallback_dsp: KaraokeDspFallback::HardPhaseCancel,
            vocal_reduction: 1.0,
            low_cut_hz: 140.0,
            high_cut_hz: 10000.0,
            side_boost: 1.25,
            spectral_aggressiveness: 2.0,
            spectral_pan_tolerance: 0.15,
            ytm_max_duration_diff_secs: 5,
            ai_preview_dsp: true,
        }
    }
}

impl KaraokeSettings {
    pub fn clamped(self) -> Self {
        let low = self.low_cut_hz.clamp(80.0, 350.0);
        let high = self.high_cut_hz.clamp(3000.0, 16000.0).max(low + 500.0);
        Self {
            enabled: self.enabled,
            method: self.method,
            fallback_dsp: self.fallback_dsp,
            vocal_reduction: self.vocal_reduction.clamp(0.0, 1.0),
            low_cut_hz: low,
            high_cut_hz: high,
            side_boost: self.side_boost.clamp(1.0, 1.8),
            spectral_aggressiveness: self.spectral_aggressiveness.clamp(0.5, 4.0),
            spectral_pan_tolerance: self.spectral_pan_tolerance.clamp(0.0, 0.5),
            ytm_max_duration_diff_secs: self.ytm_max_duration_diff_secs.clamp(2, 15),
            ai_preview_dsp: self.ai_preview_dsp,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShaderSettings {
    pub enabled: bool,
    pub audio_reactive: bool,
    pub show_on_browse_pages: bool,
    pub pause_when_inactive: bool,
    pub opacity: f32,
    pub warp_intensity: f32,
    pub blur_passes: u32,
    pub saturation: f32,
    pub dithering: f32,
    pub dim_bright_artwork: bool,
    pub dim_strength: f32,
    pub animation_speed: f32,
    pub transition_duration_ms: u32,
    pub beat_threshold: f32,
    pub speed_multiplier: f32,
    pub scale_boost_pct: f32,
    pub seekbar_match_album_art: bool,
    pub seekbar_custom_color: u32,
    #[serde(default)]
    pub animated_cover_art: bool,
}

impl Default for ShaderSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            audio_reactive: true,
            show_on_browse_pages: false,
            pause_when_inactive: true,
            opacity: 0.90,
            warp_intensity: 0.70,
            blur_passes: 8,
            saturation: 1.50,
            dithering: 0.0,
            dim_bright_artwork: false,
            dim_strength: 0.30,
            animation_speed: 1.00,
            transition_duration_ms: 1000,
            beat_threshold: 0.75,
            speed_multiplier: 4.0,
            scale_boost_pct: 2.0,
            seekbar_match_album_art: true,
            seekbar_custom_color: 0x7B5CFAFF,
            animated_cover_art: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MotionSettings {
    /// UI transition fluidness from 0.0 (instant/off) to 1.5 (ultra silky).
    /// Presets: Off (0.0), Snappy (0.50), Balanced (0.80), Fluid (1.00), Silky (1.40).
    pub fluidness: f32,
    /// Enable spring-like sleek curves and tactile press feedback across controls.
    pub sleek_curves: bool,
}

impl Default for MotionSettings {
    fn default() -> Self {
        Self {
            fluidness: 0.20,
            sleek_curves: true,
        }
    }
}

impl MotionSettings {
    pub const PRESETS: &'static [(&'static str, f32)] = &[
        ("Off", 0.0),
        ("Snappy", 0.50),
        ("Balanced", 0.80),
        ("Fluid", 1.00),
        ("Silky", 1.40),
    ];

    pub fn preset_label(self) -> &'static str {
        let f = self.fluidness;
        if f <= 0.05 {
            "Off"
        } else if f < 0.65 {
            "Snappy"
        } else if f < 0.90 {
            "Balanced"
        } else if f < 1.20 {
            "Fluid"
        } else {
            "Silky"
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EchoPreferencesExport {
    pub ui_scale: f32,
    pub lyrics_settings: LyricsSettings,
    pub shader_settings: ShaderSettings,
    pub motion_settings: MotionSettings,
    pub karaoke_settings: KaraokeSettings,
    pub eq_settings: EqSettings,
    pub crossfade_enabled: bool,
    pub crossfade_intensity: f32,
    #[serde(default)]
    pub game_mode: bool,
    #[serde(default = "default_true")]
    pub include_youtube_videos: bool,
}

impl Default for EchoPreferencesExport {
    fn default() -> Self {
        Self {
            ui_scale: 1.00,
            lyrics_settings: LyricsSettings::default(),
            shader_settings: ShaderSettings::default(),
            motion_settings: MotionSettings::default(),
            karaoke_settings: KaraokeSettings::default(),
            eq_settings: EqSettings::default(),
            crossfade_enabled: false,
            crossfade_intensity: 0.50,
            game_mode: false,
            include_youtube_videos: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricsData {
    pub source: LyricsSource,
    pub sync_kind: SyncKind,
    pub lines: Vec<LyricLine>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AmbientPalette {
    /// Hue in [0.0, 1.0], saturation in [0.35, 0.65], lightness in [0.12, 0.22].
    pub primary_hsl: [f32; 3],
    pub secondary_hsl: [f32; 3],
}

impl Default for AmbientPalette {
    fn default() -> Self {
        Self {
            primary_hsl: [0.68, 0.48, 0.16],
            secondary_hsl: [0.80, 0.45, 0.14],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExpandedTab {
    UpNext,
    Lyrics,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    Home,
    Discover,
    Saved,
    Search,
    CollectionDetail(AlbumItem),
    ArtistDetail(ArtistItem),
    Expanded(ExpandedTab),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseUpdateInfo {
    pub version: String,
    pub tag: String,
    pub name: String,
    pub notes: String,
    pub release_url: String,
    pub download_url: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum UpdateCheckState {
    #[default]
    Idle,
    Checking,
    UpToDate {
        current: String,
    },
    Available(ReleaseUpdateInfo),
    Error(String),
}

fn parse_semver_triplet(raw: &str) -> Option<(u64, u64, u64)> {
    let core = raw
        .trim()
        .trim_start_matches(['v', 'V'])
        .split(['-', '+'])
        .next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

/// Returns true when `latest_tag` represents a strictly newer `major.minor.patch` version.
pub fn is_newer_semver(latest_tag: &str, current_version: &str) -> bool {
    match (
        parse_semver_triplet(latest_tag),
        parse_semver_triplet(current_version),
    ) {
        (Some(latest), Some(current)) => latest > current,
        _ => false,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlaylistModalRequest {
    Create {
        initial_track: Option<Track>,
    },
    Edit {
        playlist_id: String,
        name: String,
        cover_url: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadState<T> {
    Idle,
    Loading,
    Loaded(T),
    Error(String),
}

impl<T> LoadState<T> {
    pub fn as_loaded(&self) -> Option<&T> {
        match self {
            Self::Loaded(val) => Some(val),
            _ => None,
        }
    }
}

pub fn format_duration(secs: u32) -> String {
    let mins = secs / 60;
    let rem = secs % 60;
    format!("{mins:02}:{rem:02}")
}

pub fn format_millis(ms: u64) -> String {
    format_duration((ms / 1000) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lyrics_theme_roundtrips() {
        for theme in LyricsTheme::all() {
            let settings = LyricsSettings {
                theme,
                ..Default::default()
            };
            let json = serde_json::to_string(&settings).expect("serialize settings");
            let back: LyricsSettings = serde_json::from_str(&json).expect("deserialize settings");
            assert_eq!(back.theme, theme);
        }
    }

    #[test]
    fn legacy_lyrics_settings_migrates_new_sources() {
        let legacy_json = r#"{
            "source_order": [
                {"source": "BetterLyricsUnison", "enabled": true},
                {"source": "BetterLyricsApi", "enabled": false},
                {"source": "Lrclib", "enabled": true}
            ]
        }"#;
        let mut parsed: LyricsSettings =
            serde_json::from_str(legacy_json).expect("deserialize legacy settings");
        parsed.normalize_sources();
        assert_eq!(parsed.source_order.len(), 5);
        assert!(!parsed.source_order[1].enabled);
        assert!(
            parsed
                .source_order
                .iter()
                .any(|p| p.source == LyricsSource::YouTubeMusic && p.enabled)
        );
        assert!(
            parsed
                .source_order
                .iter()
                .any(|p| p.source == LyricsSource::NetEase && p.enabled)
        );
    }

    #[test]
    fn custom_playlist_collage_urls_dedupes_and_respects_custom_cover() {
        let mk_track = |id: &str, url: Option<&str>| Track {
            id: id.to_string(),
            title: id.to_string(),
            artist: "Artist".to_string(),
            artist_id: None,
            album: None,
            album_id: None,
            year: None,
            duration_secs: 180,
            thumbnail_url: url.map(str::to_string),
            is_video: false,
        };
        let mut pl = CustomPlaylist {
            id: "local-pl-1".to_string(),
            name: "Mix".to_string(),
            cover_url: None,
            tracks: vec![
                mk_track("t1", Some("https://img/1.jpg")),
                mk_track("t2", Some("https://img/1.jpg")),
                mk_track("t3", None),
                mk_track("t4", Some("https://img/2.jpg")),
                mk_track("t5", Some("https://img/3.jpg")),
                mk_track("t6", Some("https://img/4.jpg")),
                mk_track("t7", Some("https://img/5.jpg")),
            ],
            created_at: 0,
            updated_at: 0,
        };
        assert_eq!(
            pl.collage_urls(),
            vec![
                "https://img/1.jpg",
                "https://img/2.jpg",
                "https://img/3.jpg",
                "https://img/4.jpg",
            ]
        );
        pl.cover_url = Some("https://img/custom.jpg".to_string());
        assert!(pl.collage_urls().is_empty());
    }

    #[test]
    fn semver_update_comparison_handles_tags_and_prereleases() {
        assert!(is_newer_semver("v0.2.0", "0.1.0"));
        assert!(is_newer_semver("0.1.1", "0.1.0"));
        assert!(is_newer_semver("v1.0.0", "0.9.9"));
        assert!(!is_newer_semver("v0.1.0", "0.1.0"));
        assert!(!is_newer_semver("v0.0.9", "0.1.0"));
        assert!(!is_newer_semver("invalid-tag", "0.1.0"));
    }
}
