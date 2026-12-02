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
pub struct ArtistItem {
    pub id: String,
    pub name: String,
    pub thumbnail_url: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct SearchResults {
    pub songs: Vec<Track>,
    pub albums: Vec<AlbumItem>,
    pub artists: Vec<ArtistItem>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LyricsSource {
    BetterLyricsUnison,
    BetterLyricsApi,
    Lrclib,
}

impl LyricsSource {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::BetterLyricsUnison => "Better Lyrics Unison",
            Self::BetterLyricsApi => "Better Lyrics",
            Self::Lrclib => "LRCLIB",
        }
    }

    pub fn kind_badge(self) -> &'static str {
        match self {
            Self::BetterLyricsUnison => "Syllable / Word",
            Self::BetterLyricsApi => "Syllable / Line",
            Self::Lrclib => "Line / Plain",
        }
    }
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
    #[default]
    Default,
    Hdr,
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
    pub auto_scroll_unsynced: bool,
    pub translate_lyrics: bool,
    pub translation_lang: String,
    pub romanize_lyrics: bool,
    pub source_order: Vec<LyricsSourcePref>,
}

impl Default for LyricsSettings {
    fn default() -> Self {
        Self {
            theme: LyricsTheme::Default,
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
            ],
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
    Lyrics,
    Display,
    About,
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
            fluidness: 1.0,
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
    pub crossfade_enabled: bool,
    pub crossfade_intensity: f32,
}

impl Default for EchoPreferencesExport {
    fn default() -> Self {
        Self {
            ui_scale: 0.78,
            lyrics_settings: LyricsSettings::default(),
            shader_settings: ShaderSettings::default(),
            motion_settings: MotionSettings::default(),
            crossfade_enabled: false,
            crossfade_intensity: 0.50,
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
    Expanded(ExpandedTab),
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
}
