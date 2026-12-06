use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use quick_xml::escape::unescape;
use quick_xml::events::Event;
use quick_xml::{Reader, XmlVersion};
use reqwest::Client;
use serde::Deserialize;

use crate::error::LyricsError;
use crate::models::{
    LyricLine, LyricWord, LyricsData, LyricsSource, LyricsSourceAttemptStatus, LyricsSourcePref,
    SyncKind,
};
use crate::services::storage::LocalStore;
use crate::services::ytm::YouTubeMusicService;

const LYRICS_CACHE_VERSION: &str = "v3";

/// Selects the first synced (`RichWord` or `Line`) candidate if available, otherwise falls
/// back to the first `Plain` candidate.
#[cfg(test)]
pub(crate) fn select_best_lyrics(candidates: impl IntoIterator<Item = LyricsData>) -> Option<LyricsData> {
    let mut plain_fallback: Option<LyricsData> = None;
    for data in candidates {
        if data.sync_kind != SyncKind::Plain {
            return Some(data);
        }
        if plain_fallback.is_none() {
            plain_fallback = Some(data);
        }
    }
    plain_fallback
}

fn cache_key(video_id: &str) -> String {
    format!("{LYRICS_CACHE_VERSION}:{video_id}")
}

#[derive(Clone, Debug, Default)]
pub struct LyricsFetchOptions {
    pub force_refresh: bool,
    pub target_source: Option<LyricsSource>,
    pub custom_title: Option<String>,
    pub custom_artist: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct LyricsFetchOutcome {
    pub data: Option<LyricsData>,
    pub attempts: Vec<(LyricsSource, LyricsSourceAttemptStatus)>,
}

pub struct LyricsService {
    client: Client,
    store: Arc<LocalStore>,
    ytm: Arc<YouTubeMusicService>,
    negative_cache: Mutex<HashSet<String>>,
}

#[derive(Debug, Deserialize)]
struct UnisonResponse {
    success: bool,
    data: Option<UnisonData>,
}

#[derive(Debug, Deserialize)]
struct UnisonData {
    lyrics: Option<String>,
    format: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BetterLyricsApiResponse {
    ttml: Option<String>,
    lyrics: Option<String>,
    lrc: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LrclibResponse {
    synced_lyrics: Option<String>,
    plain_lyrics: Option<String>,
}

#[derive(Debug, Deserialize)]
struct NeteaseSearchResp {
    result: Option<NeteaseSearchResult>,
}

#[derive(Debug, Deserialize)]
struct NeteaseSearchResult {
    #[serde(default)]
    songs: Vec<NeteaseSong>,
}

#[derive(Debug, Deserialize)]
struct NeteaseSong {
    id: u64,
    #[serde(default)]
    duration: u64,
}

#[derive(Debug, Deserialize)]
struct NeteaseLyricResp {
    lrc: Option<NeteaseLrcBody>,
}

#[derive(Debug, Deserialize)]
struct NeteaseLrcBody {
    lyric: Option<String>,
}

impl LyricsService {
    pub fn new(store: Arc<LocalStore>, ytm: Arc<YouTubeMusicService>) -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(10))
            .user_agent("Echo/0.1 (Windows)")
            .build()
            .unwrap_or_else(|_| Client::new());

        Self {
            client,
            store,
            ytm,
            negative_cache: Mutex::new(HashSet::new()),
        }
    }

    pub async fn fetch_lyrics_with_options(
        &self,
        video_id: &str,
        title: &str,
        artist: &str,
        duration_secs: u32,
        source_order: &[LyricsSourcePref],
        options: LyricsFetchOptions,
    ) -> Result<LyricsFetchOutcome, LyricsError> {
        let is_enabled = |src: LyricsSource| -> bool {
            source_order
                .iter()
                .find(|p| p.source == src)
                .is_none_or(|p| p.enabled)
        };

        let search_title = options
            .custom_title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(title);
        let search_artist = options
            .custom_artist
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(artist);

        if let Some(target_src) = options.target_source {
            self.negative_cache.lock().remove(video_id);
            let mut attempts = Vec::new();
            match self
                .fetch_from_source(target_src, video_id, search_title, search_artist, duration_secs)
                .await
            {
                Ok(Some(data)) => {
                    let _ = self.store.put_cached_lyrics(&cache_key(video_id), &data);
                    attempts.push((target_src, LyricsSourceAttemptStatus::Found));
                    return Ok(LyricsFetchOutcome {
                        data: Some(data),
                        attempts,
                    });
                }
                Ok(None) => {
                    attempts.push((target_src, LyricsSourceAttemptStatus::NotFound));
                    return Ok(LyricsFetchOutcome {
                        data: None,
                        attempts,
                    });
                }
                Err(err) => {
                    attempts.push((target_src, LyricsSourceAttemptStatus::Error(err.to_string())));
                    return Ok(LyricsFetchOutcome {
                        data: None,
                        attempts,
                    });
                }
            }
        }

        if !options.force_refresh {
            if let Ok(Some(cached)) = self.store.get_cached_lyrics(&cache_key(video_id))
                && is_enabled(cached.source)
            {
                return Ok(LyricsFetchOutcome {
                    attempts: vec![(cached.source, LyricsSourceAttemptStatus::Found)],
                    data: Some(cached),
                });
            }
            if self.negative_cache.lock().contains(video_id) {
                return Ok(LyricsFetchOutcome::default());
            }
        } else {
            self.negative_cache.lock().remove(video_id);
        }

        let default_order: Vec<LyricsSourcePref> = LyricsSource::all()
            .into_iter()
            .map(|source| LyricsSourcePref {
                source,
                enabled: true,
            })
            .collect();
        let order = if source_order.is_empty() {
            &default_order[..]
        } else {
            source_order
        };

        let mut attempts = Vec::with_capacity(order.len());
        let mut last_err: Option<LyricsError> = None;
        let mut plain_fallback: Option<LyricsData> = None;

        for pref in order {
            if !pref.enabled {
                attempts.push((pref.source, LyricsSourceAttemptStatus::Skipped));
                continue;
            }
            match self
                .fetch_from_source(pref.source, video_id, search_title, search_artist, duration_secs)
                .await
            {
                Ok(Some(data)) => {
                    attempts.push((pref.source, LyricsSourceAttemptStatus::Found));
                    if data.sync_kind != SyncKind::Plain {
                        let _ = self.store.put_cached_lyrics(&cache_key(video_id), &data);
                        return Ok(LyricsFetchOutcome {
                            data: Some(data),
                            attempts,
                        });
                    }
                    if plain_fallback.is_none() {
                        plain_fallback = Some(data);
                    }
                }
                Ok(None) => {
                    attempts.push((pref.source, LyricsSourceAttemptStatus::NotFound));
                }
                Err(err) => {
                    let msg = err.to_string();
                    attempts.push((pref.source, LyricsSourceAttemptStatus::Error(msg)));
                    last_err = Some(err);
                }
            }
        }

        if let Some(plain) = plain_fallback {
            let _ = self.store.put_cached_lyrics(&cache_key(video_id), &plain);
            return Ok(LyricsFetchOutcome {
                data: Some(plain),
                attempts,
            });
        }

        if attempts
            .iter()
            .all(|(_, st)| matches!(st, LyricsSourceAttemptStatus::Error(_) | LyricsSourceAttemptStatus::Skipped))
            && let Some(err) = last_err
        {
            return Err(err);
        }

        self.negative_cache.lock().insert(video_id.to_string());
        Ok(LyricsFetchOutcome {
            data: None,
            attempts,
        })
    }

    async fn fetch_from_source(
        &self,
        source: LyricsSource,
        video_id: &str,
        title: &str,
        artist: &str,
        duration_secs: u32,
    ) -> Result<Option<LyricsData>, LyricsError> {
        match source {
            LyricsSource::BetterLyricsUnison => self.fetch_unison(video_id).await,
            LyricsSource::BetterLyricsApi => self.fetch_better_lyrics_main(title, artist).await,
            LyricsSource::Lrclib => self.fetch_lrclib(title, artist, duration_secs).await,
            LyricsSource::YouTubeMusic => self.fetch_ytm_native(video_id).await,
            LyricsSource::NetEase => self.fetch_netease(title, artist, duration_secs).await,
        }
    }

    async fn fetch_ytm_native(&self, video_id: &str) -> Result<Option<LyricsData>, LyricsError> {
        let body = self
            .ytm
            .fetch_ytm_lyrics(video_id)
            .await
            .map_err(|e| LyricsError::Request(e.to_string()))?;
        Ok(body.and_then(|raw| parse_plain(&raw, LyricsSource::YouTubeMusic)))
    }

    async fn fetch_netease(
        &self,
        title: &str,
        artist: &str,
        duration_secs: u32,
    ) -> Result<Option<LyricsData>, LyricsError> {
        let clean_title = clean_search_term(title);
        let clean_artist = primary_artist(artist);
        let query = format!("{clean_title} {clean_artist}").trim().to_string();
        if query.is_empty() {
            return Ok(None);
        }

        let resp = self
            .client
            .get("https://music.163.com/api/search/get/web")
            .header(reqwest::header::REFERER, "https://music.163.com/")
            .query(&[("s", query.as_str()), ("type", "1"), ("limit", "5")])
            .send()
            .await
            .map_err(|e| LyricsError::Request(e.to_string()))?;
        if !resp.status().is_success() {
            return Ok(None);
        }

        let Ok(parsed) = resp.json::<NeteaseSearchResp>().await else {
            return Ok(None);
        };
        let songs = parsed.result.map(|r| r.songs).unwrap_or_default();
        if songs.is_empty() {
            return Ok(None);
        }

        let target_ms = u64::from(duration_secs) * 1000;
        let best_song = if target_ms > 0 {
            songs
                .iter()
                .min_by_key(|s| s.duration.abs_diff(target_ms))
                .unwrap_or(&songs[0])
        } else {
            &songs[0]
        };
        if target_ms > 0 && best_song.duration > 0 && best_song.duration.abs_diff(target_ms) > 25_000
        {
            return Ok(None);
        }

        let lyric_resp = self
            .client
            .get("https://music.163.com/api/song/lyric")
            .header(reqwest::header::REFERER, "https://music.163.com/")
            .query(&[
                ("id", best_song.id.to_string()),
                ("lv", "1".to_string()),
                ("tv", "1".to_string()),
            ])
            .send()
            .await
            .map_err(|e| LyricsError::Request(e.to_string()))?;
        if !lyric_resp.status().is_success() {
            return Ok(None);
        }

        let body = lyric_resp
            .text()
            .await
            .map_err(|e| LyricsError::Request(e.to_string()))?;
        Ok(parse_netease_lyric_json(&body))
    }

    pub async fn enhance_lyrics(
        &self,
        mut data: LyricsData,
        target_lang: &str,
        need_translate: bool,
        need_romanize: bool,
    ) -> LyricsData {
        if !need_translate && !need_romanize {
            return data;
        }
        if data.lines.is_empty() {
            return data;
        }

        for chunk in data.lines.chunks_mut(16) {
            let joined = chunk
                .iter()
                .map(|l| l.text.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            if let Some((translated, romanized)) =
                self.google_translate_batch(&joined, target_lang).await
            {
                if need_translate {
                    let t_lines: Vec<&str> = translated.split('\n').collect();
                    if t_lines.len() == chunk.len() {
                        for (line, t) in chunk.iter_mut().zip(t_lines) {
                            let clean = t.trim();
                            if !clean.is_empty()
                                && !clean.eq_ignore_ascii_case(line.text.trim())
                            {
                                line.translation_text = Some(clean.to_string());
                            }
                        }
                    }
                }
                if need_romanize && let Some(rom) = romanized {
                    let r_lines: Vec<&str> = rom.split('\n').collect();
                    if r_lines.len() == chunk.len() {
                        for (line, r) in chunk.iter_mut().zip(r_lines) {
                            let clean = r.trim();
                            if line.romanization_text.is_none()
                                && !clean.is_empty()
                                && !clean.eq_ignore_ascii_case(line.text.trim())
                            {
                                line.romanization_text = Some(clean.to_string());
                            }
                        }
                    }
                }
            }
        }
        data
    }

    async fn google_translate_batch(
        &self,
        text: &str,
        target_lang: &str,
    ) -> Option<(String, Option<String>)> {
        let resp = self
            .client
            .get("https://translate.googleapis.com/translate_a/single")
            .query(&[
                ("client", "gtx"),
                ("sl", "auto"),
                ("tl", target_lang),
                ("dt", "t"),
                ("dt", "rm"),
                ("q", text),
            ])
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let val: serde_json::Value = resp.json().await.ok()?;
        let sentences = val.get(0)?.as_array()?;
        let mut out_trans = String::new();
        let mut out_roman = String::new();
        for seg in sentences {
            if let Some(t) = seg.get(0).and_then(|v| v.as_str()) {
                out_trans.push_str(t);
            }
            if let Some(r) = seg.get(3).and_then(|v| v.as_str()) {
                out_roman.push_str(r);
            }
        }
        let roman = (!out_roman.trim().is_empty()).then_some(out_roman);
        Some((out_trans, roman))
    }

    async fn fetch_unison(&self, video_id: &str) -> Result<Option<LyricsData>, LyricsError> {
        let resp = self
            .client
            .get("https://unison.betterlyrics.org/lyrics")
            .query(&[("v", video_id)])
            .send()
            .await;

        let Ok(resp) = resp else {
            return Ok(None);
        };
        if !resp.status().is_success() {
            return Ok(None);
        }

        let Ok(parsed) = resp.json::<UnisonResponse>().await else {
            return Ok(None);
        };

        if !parsed.success {
            return Ok(None);
        }
        let Some(data) = parsed.data else {
            return Ok(None);
        };
        let Some(raw) = data.lyrics else {
            return Ok(None);
        };

        let is_ttml = data
            .format
            .as_deref()
            .is_some_and(|f| f.eq_ignore_ascii_case("ttml"))
            || raw.trim_start().starts_with('<');

        if is_ttml {
            Ok(parse_ttml(&raw, LyricsSource::BetterLyricsUnison))
        } else {
            Ok(parse_lrc(&raw, LyricsSource::BetterLyricsUnison))
        }
    }

    async fn fetch_better_lyrics_main(
        &self,
        title: &str,
        artist: &str,
    ) -> Result<Option<LyricsData>, LyricsError> {
        let clean_title = clean_search_term(title);
        let clean_artist = primary_artist(artist);
        let resp = self
            .client
            .get("https://lyrics-api.boidu.dev/getLyrics")
            .query(&[("s", clean_title.as_str()), ("a", clean_artist.as_str())])
            .send()
            .await;

        let Ok(resp) = resp else {
            return Ok(None);
        };
        if !resp.status().is_success() {
            return Ok(None);
        }

        let body = resp.text().await.map_err(|e| LyricsError::Request(e.to_string()))?;
        if body.trim().is_empty() {
            return Ok(None);
        }

        if body.trim_start().starts_with('<') {
            return Ok(parse_ttml(&body, LyricsSource::BetterLyricsApi));
        }

        if let Ok(json) = serde_json::from_str::<BetterLyricsApiResponse>(&body) {
            if let Some(ttml) = json.ttml
                && let Some(parsed) = parse_ttml(&ttml, LyricsSource::BetterLyricsApi)
            {
                return Ok(Some(parsed));
            }
            if let Some(lrc) = json.lrc
                && let Some(parsed) = parse_lrc(&lrc, LyricsSource::BetterLyricsApi)
            {
                return Ok(Some(parsed));
            }
            if let Some(raw) = json.lyrics {
                if raw.trim_start().starts_with('<') {
                    return Ok(parse_ttml(&raw, LyricsSource::BetterLyricsApi));
                }
                return Ok(parse_lrc(&raw, LyricsSource::BetterLyricsApi));
            }
        }

        Ok(parse_lrc(&body, LyricsSource::BetterLyricsApi))
    }

    async fn fetch_lrclib(
        &self,
        title: &str,
        artist: &str,
        duration_secs: u32,
    ) -> Result<Option<LyricsData>, LyricsError> {
        let clean_title = clean_search_term(title);
        let clean_artist = primary_artist(artist);
        let mut req = self.client.get("https://lrclib.net/api/get").query(&[
            ("track_name", clean_title.as_str()),
            ("artist_name", clean_artist.as_str()),
        ]);
        let dur_str = duration_secs.to_string();
        if duration_secs > 0 {
            req = req.query(&[("duration", dur_str.as_str())]);
        }

        if let Ok(resp) = req.send().await
            && resp.status().is_success()
            && let Ok(parsed) = resp.json::<LrclibResponse>().await
        {
            if let Some(synced) = parsed.synced_lyrics
                && let Some(data) = parse_lrc(&synced, LyricsSource::Lrclib)
            {
                return Ok(Some(data));
            }
            if let Some(plain) = parsed.plain_lyrics {
                return Ok(parse_plain(&plain, LyricsSource::Lrclib));
            }
        }

        let Ok(search_resp) = self
            .client
            .get("https://lrclib.net/api/search")
            .query(&[
                ("track_name", clean_title.as_str()),
                ("artist_name", clean_artist.as_str()),
            ])
            .send()
            .await
        else {
            return Ok(None);
        };
        if !search_resp.status().is_success() {
            return Ok(None);
        }
        let Ok(candidates) = search_resp.json::<Vec<LrclibResponse>>().await else {
            return Ok(None);
        };
        if let Some(synced) = candidates
            .iter()
            .find_map(|c| c.synced_lyrics.as_deref())
            .and_then(|s| parse_lrc(s, LyricsSource::Lrclib))
        {
            return Ok(Some(synced));
        }
        if let Some(plain) = candidates
            .iter()
            .find_map(|c| c.plain_lyrics.as_deref())
            .and_then(|p| parse_plain(p, LyricsSource::Lrclib))
        {
            return Ok(Some(plain));
        }

        Ok(None)
    }
}

pub fn parse_netease_lyric_json(raw: &str) -> Option<LyricsData> {
    let parsed: NeteaseLyricResp = serde_json::from_str(raw).ok()?;
    let lrc_text = parsed.lrc?.lyric?;
    let trimmed = lrc_text.trim();
    if trimmed.is_empty() {
        return None;
    }
    parse_lrc(trimmed, LyricsSource::NetEase)
        .or_else(|| parse_plain(trimmed, LyricsSource::NetEase))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TtmlSpanRole {
    Normal,
    TimedWord,
    Background,
    BgTimedWord,
    Translation,
    Romanization,
    Skip,
}

fn push_text_with_spacing(dst: &mut String, piece: &str) {
    let is_ws = piece.trim().is_empty();
    if is_ws {
        if !dst.is_empty() && !dst.ends_with(' ') {
            dst.push(' ');
        }
        return;
    }
    let normalized = piece.split_whitespace().collect::<Vec<_>>().join(" ");
    if piece.starts_with(char::is_whitespace) && !dst.is_empty() && !dst.ends_with(' ') {
        dst.push(' ');
    }
    dst.push_str(&normalized);
    if piece.ends_with(char::is_whitespace) && !dst.ends_with(' ') {
        dst.push(' ');
    }
}

pub fn parse_ttml(xml: &str, source: LyricsSource) -> Option<LyricsData> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut lines: Vec<LyricLine> = Vec::new();
    let mut explicit_end: Vec<bool> = Vec::new();
    let mut div_agent_stack: Vec<Option<String>> = Vec::new();
    let mut primary_agent: Option<String> = None;

    let mut current_line: Option<LyricLine> = None;
    let mut current_has_explicit_end = false;
    let mut current_bg = String::new();
    let mut current_bg_start: Option<u64> = None;
    let mut current_bg_end: Option<u64> = None;
    let mut current_bg_words: Vec<LyricWord> = Vec::new();
    let mut current_trans = String::new();
    let mut current_roman = String::new();
    let mut span_stack: Vec<TtmlSpanRole> = Vec::new();
    let mut word_stack: Vec<LyricWord> = Vec::new();
    let mut bg_word_stack: Vec<LyricWord> = Vec::new();
    let mut has_word_sync = false;
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let qname = e.name();
                let name = local_name(qname.as_ref());
                if name == "div" {
                    let inherited = div_agent_stack.last().cloned().flatten();
                    div_agent_stack.push(attr_value(e, "agent").or(inherited));
                } else if name == "p" {
                    let begin = attr_value(e, "begin").and_then(|v| parse_ttml_time(&v));
                    let end = attr_value(e, "end").and_then(|v| parse_ttml_time(&v));
                    if let Some(start_ms) = begin {
                        let agent = attr_value(e, "agent")
                            .or_else(|| div_agent_stack.last().cloned().flatten());
                        if let Some(ref ag) = agent
                            && primary_agent.is_none()
                        {
                            primary_agent = Some(ag.clone());
                        }
                        let secondary_voice = agent
                            .as_ref()
                            .is_some_and(|ag| primary_agent.as_ref().is_some_and(|p| ag != p));
                        current_has_explicit_end = end.is_some();
                        current_line = Some(LyricLine {
                            start_ms,
                            end_ms: end.unwrap_or(start_ms.saturating_add(4000)),
                            text: String::new(),
                            words: Vec::new(),
                            background_text: None,
                            translation_text: None,
                            romanization_text: None,
                            secondary_voice,
                            background_start_ms: None,
                            background_end_ms: None,
                            background_words: Vec::new(),
                        });
                        current_bg.clear();
                        current_bg_start = None;
                        current_bg_end = None;
                        current_bg_words.clear();
                        current_trans.clear();
                        current_roman.clear();
                        span_stack.clear();
                        word_stack.clear();
                        bg_word_stack.clear();
                    }
                } else if name == "span" && current_line.is_some() {
                    let role_attr = attr_value(e, "role");
                    let role = match role_attr.as_deref() {
                        Some("x-bg") => {
                            if let Some(b) = attr_value(e, "begin").and_then(|v| parse_ttml_time(&v))
                            {
                                current_bg_start = Some(
                                    current_bg_start.map_or(b, |prev| prev.min(b)),
                                );
                            }
                            if let Some(en) = attr_value(e, "end").and_then(|v| parse_ttml_time(&v))
                            {
                                current_bg_end = Some(
                                    current_bg_end.map_or(en, |prev| prev.max(en)),
                                );
                            }
                            TtmlSpanRole::Background
                        }
                        Some("x-translation") | Some("x-trans") => TtmlSpanRole::Translation,
                        Some("x-roman") => TtmlSpanRole::Romanization,
                        _ => {
                            let in_non_vocal = span_stack.iter().any(|r| {
                                matches!(
                                    r,
                                    TtmlSpanRole::Translation
                                        | TtmlSpanRole::Romanization
                                        | TtmlSpanRole::Skip
                                )
                            });
                            let in_bg = span_stack.contains(&TtmlSpanRole::Background);
                            if in_non_vocal {
                                TtmlSpanRole::Normal
                            } else if let Some(start_ms) =
                                attr_value(e, "begin").and_then(|v| parse_ttml_time(&v))
                            {
                                let end_ms = attr_value(e, "end")
                                    .and_then(|v| parse_ttml_time(&v))
                                    .unwrap_or(start_ms.saturating_add(500));
                                if in_bg {
                                    bg_word_stack.push(LyricWord {
                                        start_ms,
                                        end_ms,
                                        text: String::new(),
                                    });
                                    TtmlSpanRole::BgTimedWord
                                } else {
                                    has_word_sync = true;
                                    word_stack.push(LyricWord {
                                        start_ms,
                                        end_ms,
                                        text: String::new(),
                                    });
                                    TtmlSpanRole::TimedWord
                                }
                            } else {
                                TtmlSpanRole::Normal
                            }
                        }
                    };
                    span_stack.push(role);
                }
            }
            Ok(Event::Text(e)) => {
                let content = e.xml_content(XmlVersion::default());
                let text = unescape(&content)
                    .map(|s| s.into_owned())
                    .unwrap_or_else(|_| content.into_owned());
                if current_line.is_some() {
                    if span_stack.contains(&TtmlSpanRole::Skip) {
                        // Ignore unrequested auxiliary spans.
                    } else if span_stack.contains(&TtmlSpanRole::Translation) {
                        push_text_with_spacing(&mut current_trans, &text);
                    } else if span_stack.contains(&TtmlSpanRole::Romanization) {
                        push_text_with_spacing(&mut current_roman, &text);
                    } else if let Some(bg_word) = bg_word_stack.last_mut() {
                        bg_word.text.push_str(&text);
                    } else if span_stack.contains(&TtmlSpanRole::Background) {
                        push_text_with_spacing(&mut current_bg, &text);
                    } else if let Some(word) = word_stack.last_mut() {
                        word.text.push_str(&text);
                    } else if let Some(line) = current_line.as_mut() {
                        push_text_with_spacing(&mut line.text, &text);
                    }
                }
            }
            Ok(Event::End(ref e)) => {
                let qname = e.name();
                let name = local_name(qname.as_ref());
                if name == "div" {
                    div_agent_stack.pop();
                } else if name == "span"
                    && let Some(role) = span_stack.pop()
                {
                    if role == TtmlSpanRole::TimedWord
                        && let (Some(mut word), Some(line)) =
                            (word_stack.pop(), current_line.as_mut())
                    {
                        let trimmed_word =
                            word.text.split_whitespace().collect::<Vec<_>>().join(" ");
                        if !trimmed_word.is_empty() {
                            push_text_with_spacing(&mut line.text, &word.text);
                            word.text = trimmed_word;
                            line.words.push(word);
                        }
                    } else if role == TtmlSpanRole::BgTimedWord
                        && let Some(mut word) = bg_word_stack.pop()
                    {
                        let trimmed_word =
                            word.text.split_whitespace().collect::<Vec<_>>().join(" ");
                        if !trimmed_word.is_empty() {
                            push_text_with_spacing(&mut current_bg, &word.text);
                            word.text = trimmed_word;
                            current_bg_words.push(word);
                        }
                    }
                } else if name == "p"
                    && let Some(mut line) = current_line.take()
                {
                    let normalized = line.text.split_whitespace().collect::<Vec<_>>().join(" ");
                    let bg_norm = current_bg.split_whitespace().collect::<Vec<_>>().join(" ");
                    let trans_norm = current_trans
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ");
                    let roman_norm = current_roman
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ");
                    if !normalized.is_empty() {
                        line.text = normalized;
                        if !bg_norm.is_empty() {
                            let derived_start = current_bg_start
                                .or_else(|| current_bg_words.iter().map(|w| w.start_ms).min());
                            let derived_end = current_bg_end
                                .or_else(|| current_bg_words.iter().map(|w| w.end_ms).max())
                                .or_else(|| derived_start.map(|s| line.end_ms.max(s)));
                            line.background_text = Some(bg_norm);
                            line.background_start_ms = derived_start;
                            line.background_end_ms = derived_end;
                            line.background_words = std::mem::take(&mut current_bg_words);
                        }
                        line.translation_text = (!trans_norm.is_empty()).then_some(trans_norm);
                        line.romanization_text = (!roman_norm.is_empty()).then_some(roman_norm);
                        lines.push(line);
                        explicit_end.push(current_has_explicit_end);
                    }
                    current_bg.clear();
                    current_bg_start = None;
                    current_bg_end = None;
                    current_bg_words.clear();
                    current_trans.clear();
                    current_roman.clear();
                    span_stack.clear();
                    word_stack.clear();
                    bg_word_stack.clear();
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => return None,
            _ => {}
        }
        buf.clear();
    }

    if lines.is_empty() {
        return None;
    }

    let mut order: Vec<usize> = (0..lines.len()).collect();
    order.sort_by_key(|&i| lines[i].start_ms);
    let mut slots: Vec<Option<LyricLine>> = lines.into_iter().map(Some).collect();
    let old_explicit = explicit_end;
    let mut sorted_lines = Vec::with_capacity(order.len());
    let mut sorted_explicit = Vec::with_capacity(order.len());
    for idx in order {
        sorted_lines.push(slots[idx].take().expect("valid index"));
        sorted_explicit.push(old_explicit[idx]);
    }
    lines = sorted_lines;

    normalize_line_end_times(&mut lines, &sorted_explicit);
    Some(LyricsData {
        source,
        sync_kind: if has_word_sync {
            SyncKind::RichWord
        } else {
            SyncKind::Line
        },
        lines,
    })
}

pub fn parse_lrc(raw: &str, source: LyricsSource) -> Option<LyricsData> {
    let mut lines: Vec<LyricLine> = Vec::new();
    let mut has_word_sync = false;

    for raw_line in raw.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let mut rest = trimmed;
        let mut line_timestamps = Vec::new();
        while rest.starts_with('[') {
            let Some(close_idx) = rest.find(']') else {
                break;
            };
            let tag = &rest[1..close_idx];
            if let Some(ms) = parse_lrc_timestamp(tag) {
                line_timestamps.push(ms);
            }
            rest = &rest[close_idx + 1..];
        }

        if line_timestamps.is_empty() {
            continue;
        }

        let (plain_text, words) = parse_enhanced_lrc_words(rest.trim());
        if !words.is_empty() {
            has_word_sync = true;
        }
        if plain_text.is_empty() {
            continue;
        }

        for start_ms in line_timestamps {
            lines.push(LyricLine {
                start_ms,
                end_ms: start_ms.saturating_add(4000),
                text: plain_text.clone(),
                words: words.clone(),
                background_text: None,
                translation_text: None,
                romanization_text: None,
                secondary_voice: false,
                background_start_ms: None,
                background_end_ms: None,
                background_words: Vec::new(),
            });
        }
    }

    if lines.is_empty() {
        return parse_plain(raw, source);
    }

    lines.sort_by_key(|l| l.start_ms);
    let non_explicit = vec![false; lines.len()];
    normalize_line_end_times(&mut lines, &non_explicit);

    Some(LyricsData {
        source,
        sync_kind: if has_word_sync {
            SyncKind::RichWord
        } else {
            SyncKind::Line
        },
        lines,
    })
}

pub fn parse_plain(raw: &str, source: LyricsSource) -> Option<LyricsData> {
    let lines: Vec<LyricLine> = raw
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|text| LyricLine {
            start_ms: 0,
            end_ms: 0,
            text: text.to_string(),
            words: Vec::new(),
            background_text: None,
            translation_text: None,
            romanization_text: None,
            secondary_voice: false,
            background_start_ms: None,
            background_end_ms: None,
            background_words: Vec::new(),
        })
        .collect();

    if lines.is_empty() {
        None
    } else {
        Some(LyricsData {
            source,
            sync_kind: SyncKind::Plain,
            lines,
        })
    }
}

fn parse_enhanced_lrc_words(input: &str) -> (String, Vec<LyricWord>) {
    if !input.contains('<') {
        return (input.to_string(), Vec::new());
    }

    let mut plain = String::new();
    let mut words: Vec<LyricWord> = Vec::new();
    let mut cursor = input;

    while let Some(open) = cursor.find('<') {
        let before = &cursor[..open];
        if !before.is_empty() {
            plain.push_str(before);
        }
        let after_open = &cursor[open + 1..];
        let Some(close) = after_open.find('>') else {
            plain.push_str(&cursor[open..]);
            break;
        };
        let tag = &after_open[..close];
        let remaining = &after_open[close + 1..];

        if let Some(start_ms) = parse_lrc_timestamp(tag) {
            let next_tag = remaining.find('<').unwrap_or(remaining.len());
            let word_text = &remaining[..next_tag];
            plain.push_str(word_text);
            if !word_text.is_empty() {
                if let Some(prev) = words.last_mut() {
                    prev.end_ms = start_ms.max(prev.start_ms);
                }
                words.push(LyricWord {
                    start_ms,
                    end_ms: start_ms.saturating_add(450),
                    text: word_text.to_string(),
                });
            }
            cursor = &remaining[next_tag..];
        } else {
            plain.push('<');
            plain.push_str(tag);
            plain.push('>');
            cursor = remaining;
        }
    }

    (plain.trim().to_string(), words)
}

fn normalize_line_end_times(lines: &mut [LyricLine], explicit_end: &[bool]) {
    for idx in 0..lines.len().saturating_sub(1) {
        if explicit_end.get(idx).copied().unwrap_or(false) {
            continue;
        }
        let next_start = lines[idx + 1].start_ms;
        if next_start > lines[idx].start_ms {
            lines[idx].end_ms = lines[idx].end_ms.min(next_start).max(lines[idx].start_ms);
            if lines[idx].end_ms == lines[idx].start_ms {
                lines[idx].end_ms = next_start;
            }
        }
    }
}

fn local_name(raw: &str) -> &str {
    match raw.rfind(':') {
        Some(pos) => &raw[pos + 1..],
        None => raw,
    }
}

fn attr_value(el: &quick_xml::events::BytesStart<'_>, target: &str) -> Option<String> {
    el.attributes().flatten().find_map(|attr| {
        if local_name(attr.key.as_ref()) == target {
            attr.normalized_value(XmlVersion::default())
                .ok()
                .map(|v| v.into_owned())
        } else {
            None
        }
    })
}

fn parse_ttml_time(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if let Some(stripped) = trimmed.strip_suffix("ms") {
        return stripped.trim().parse::<f64>().ok().map(|v| v.max(0.0) as u64);
    }
    if let Some(stripped) = trimmed.strip_suffix('s') {
        return stripped
            .trim()
            .parse::<f64>()
            .ok()
            .map(|v| (v.max(0.0) * 1000.0).round() as u64);
    }

    let parts: Vec<&str> = trimmed.split(':').collect();
    match parts.len() {
        1 => parts[0]
            .parse::<f64>()
            .ok()
            .map(|s| (s.max(0.0) * 1000.0).round() as u64),
        2 => {
            let mins: u64 = parts[0].parse().ok()?;
            let secs: f64 = parts[1].parse().ok()?;
            Some(mins * 60_000 + (secs.max(0.0) * 1000.0).round() as u64)
        }
        3 => {
            let hrs: u64 = parts[0].parse().ok()?;
            let mins: u64 = parts[1].parse().ok()?;
            let secs: f64 = parts[2].parse().ok()?;
            Some(hrs * 3_600_000 + mins * 60_000 + (secs.max(0.0) * 1000.0).round() as u64)
        }
        _ => None,
    }
}

fn parse_lrc_timestamp(tag: &str) -> Option<u64> {
    let (mins_str, secs_str) = tag.trim().split_once(':')?;
    let mins: u64 = mins_str.trim().parse().ok()?;
    let secs: f64 = secs_str.trim().parse().ok()?;
    Some(mins * 60_000 + (secs.max(0.0) * 1000.0).round() as u64)
}

fn clean_search_term(raw: &str) -> String {
    let without_parens = raw
        .split('(')
        .next()
        .unwrap_or(raw)
        .split('[')
        .next()
        .unwrap_or(raw);
    without_parens.trim().to_string()
}

fn primary_artist(raw: &str) -> String {
    raw.split(',').next().unwrap_or(raw).trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ttml_rich_word_sync() {
        let sample = r#"
        <tt xmlns="http://www.w3.org/ns/ttml">
          <body><div>
            <p begin="00:12.500" end="00:15.800">
              <span begin="00:12.500" end="00:13.200">Look </span>
              <span begin="00:13.200" end="00:14.100">at the </span>
              <span begin="00:14.100" end="00:15.800">stars</span>
            </p>
            <p begin="00:16.000" end="00:19.000">
              <span begin="00:16.000" end="00:19.000">Shine for you</span>
            </p>
          </div></body>
        </tt>
        "#;

        let parsed = parse_ttml(sample, LyricsSource::BetterLyricsUnison).expect("parsed TTML");
        assert_eq!(parsed.sync_kind, SyncKind::RichWord);
        assert_eq!(parsed.lines.len(), 2);
        assert_eq!(parsed.lines[0].start_ms, 12_500);
        assert_eq!(parsed.lines[0].text, "Look at the stars");
        assert_eq!(parsed.lines[0].words.len(), 3);
        assert_eq!(parsed.lines[0].words[2].text, "stars");
        assert_eq!(parsed.lines[1].start_ms, 16_000);
    }

    #[test]
    fn parses_ttml_line_sync_and_hms() {
        let sample = r#"
        <tt xmlns="http://www.w3.org/ns/ttml">
          <body><div>
            <p begin="0:01:02.250" end="0:01:05.000">First line</p>
            <p begin="66.5s" end="70.0s">Second line</p>
          </div></body>
        </tt>
        "#;

        let parsed = parse_ttml(sample, LyricsSource::BetterLyricsApi).expect("parsed line TTML");
        assert_eq!(parsed.sync_kind, SyncKind::Line);
        assert_eq!(parsed.lines[0].start_ms, 62_250);
        assert_eq!(parsed.lines[1].start_ms, 66_500);
    }

    #[test]
    fn parses_ttml_background_vocals_and_skips_translations() {
        let sample = r#"
        <tt xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata">
          <body><div>
            <p begin="00:05.000" end="00:09.000">
              <span begin="00:05.000" end="00:06.000">Hold</span>
              <span begin="00:06.000" end="00:07.500">on</span>
              <span ttm:role="x-bg"><span begin="00:07.500" end="00:08.500">(yeah yeah)</span></span>
              <span ttm:role="x-translation">Sostener</span>
            </p>
          </div></body>
        </tt>
        "#;

        let parsed = parse_ttml(sample, LyricsSource::BetterLyricsUnison).expect("parsed bg TTML");
        assert_eq!(parsed.lines.len(), 1);
        assert_eq!(parsed.lines[0].text, "Hold on");
        assert_eq!(parsed.lines[0].background_text.as_deref(), Some("(yeah yeah)"));
        assert_eq!(parsed.lines[0].translation_text.as_deref(), Some("Sostener"));
        assert_eq!(parsed.lines[0].words.len(), 2);
    }

    #[test]
    fn parses_standard_and_enhanced_lrc() {
        let standard = "[00:10.50]Hello world\n[00:15.00][00:30.00]Chorus line";
        let parsed = parse_lrc(standard, LyricsSource::Lrclib).expect("standard LRC");
        assert_eq!(parsed.sync_kind, SyncKind::Line);
        assert_eq!(parsed.lines.len(), 3);
        assert_eq!(parsed.lines[0].start_ms, 10_500);
        assert_eq!(parsed.lines[2].start_ms, 30_000);

        let enhanced = "[00:05.00]<00:05.00>Word <00:05.50>by <00:06.00>word";
        let parsed_enh = parse_lrc(enhanced, LyricsSource::BetterLyricsApi).expect("enhanced LRC");
        assert_eq!(parsed_enh.sync_kind, SyncKind::RichWord);
        assert_eq!(parsed_enh.lines[0].text, "Word by word");
        assert_eq!(parsed_enh.lines[0].words.len(), 3);
        assert_eq!(parsed_enh.lines[0].words[1].start_ms, 5_500);
    }

    #[test]
    fn ttml_overlapping_lines_keep_explicit_end() {
        let sample = r#"
        <tt xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata">
          <body><div>
            <p begin="00:00.000" end="00:05.000" ttm:agent="v1">Lead line</p>
            <p begin="00:03.000" end="00:07.000" ttm:agent="v2">Harmony line</p>
          </div></body>
        </tt>
        "#;

        let parsed = parse_ttml(sample, LyricsSource::BetterLyricsUnison).expect("overlap TTML");
        assert_eq!(parsed.lines.len(), 2);
        assert_eq!(parsed.lines[0].end_ms, 5_000);
        assert!(!parsed.lines[0].secondary_voice);
        assert!(parsed.lines[1].secondary_voice);
        assert_eq!(parsed.lines[1].end_ms, 7_000);
    }

    #[test]
    fn ttml_background_span_timing() {
        let sample = r#"
        <tt xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata">
          <body><div>
            <p begin="00:05.000" end="00:10.000">
              <span begin="00:05.000" end="00:07.000">Lead</span>
              <span ttm:role="x-bg" begin="00:07.200" end="00:09.600">
                <span begin="00:07.200" end="00:08.300">(oh </span>
                <span begin="00:08.300" end="00:09.600">yeah)</span>
              </span>
            </p>
          </div></body>
        </tt>
        "#;

        let parsed = parse_ttml(sample, LyricsSource::BetterLyricsUnison).expect("bg timing TTML");
        assert_eq!(parsed.lines.len(), 1);
        assert_eq!(parsed.lines[0].background_start_ms, Some(7_200));
        assert_eq!(parsed.lines[0].background_end_ms, Some(9_600));
        assert_eq!(parsed.lines[0].background_words.len(), 2);
    }

    #[test]
    fn lrc_same_timestamp_lines_overlap() {
        let sample = "[00:10.00]Lead vocal\n[00:10.00]Second vocal\n[00:14.00]Next line";
        let parsed = parse_lrc(sample, LyricsSource::Lrclib).expect("same timestamp LRC");
        assert_eq!(parsed.lines.len(), 3);
        assert!(parsed.lines[0].end_ms > parsed.lines[0].start_ms);
        assert!(parsed.lines[1].end_ms > parsed.lines[1].start_ms);
    }

    #[test]
    fn parses_netease_lyric_json_response() {
        let json = r#"{
            "sgc": false,
            "sfy": false,
            "qfy": false,
            "lrc": {
                "version": 12,
                "lyric": "[00:12.34]First NetEase line\n[00:16.78]Second NetEase line\n"
            },
            "code": 200
        }"#;
        let parsed = parse_netease_lyric_json(json).expect("netease lyric parsed");
        assert_eq!(parsed.source, LyricsSource::NetEase);
        assert_eq!(parsed.sync_kind, SyncKind::Line);
        assert_eq!(parsed.lines.len(), 2);
        assert_eq!(parsed.lines[0].start_ms, 12_340);
        assert_eq!(parsed.lines[0].text, "First NetEase line");
        assert_eq!(parsed.lines[1].start_ms, 16_780);
    }

    #[test]
    fn synced_lyrics_preferred_over_earlier_plain_fallback() {
        let plain_first = LyricsData {
            source: LyricsSource::BetterLyricsUnison,
            sync_kind: SyncKind::Plain,
            lines: Vec::new(),
        };
        let synced_later = LyricsData {
            source: LyricsSource::Lrclib,
            sync_kind: SyncKind::Line,
            lines: Vec::new(),
        };
        let chosen = select_best_lyrics([plain_first.clone(), synced_later.clone()])
            .expect("should pick synced");
        assert_eq!(chosen.source, LyricsSource::Lrclib);
        assert_eq!(chosen.sync_kind, SyncKind::Line);

        let plain_second = LyricsData {
            source: LyricsSource::YouTubeMusic,
            sync_kind: SyncKind::Plain,
            lines: Vec::new(),
        };
        let fallback = select_best_lyrics([plain_first, plain_second]).expect("plain fallback");
        assert_eq!(fallback.source, LyricsSource::BetterLyricsUnison);
        assert_eq!(fallback.sync_kind, SyncKind::Plain);
    }
}
