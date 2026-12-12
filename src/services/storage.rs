use std::collections::HashSet;
use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use directories::ProjectDirs;
use gpui::RenderImage;
use image::{DynamicImage, Frame, GenericImageView, RgbaImage};
use lru::LruCache;
use parking_lot::Mutex;
use reqwest::Client;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::error::StorageError;
use crate::models::{
    AlbumItem, AmbientPalette, CustomPlaylist, LyricsData, ShaderSettings, Track,
};

const MAX_MEMORY_IMAGE_BYTES: usize = 12 * 1024 * 1024;
const MAX_DISK_IMAGE_BYTES: u64 = 50 * 1024 * 1024;
const SHADER_FRAME_SIZE: u32 = 56;
static PRUNE_WRITE_COUNTER: AtomicUsize = AtomicUsize::new(0);

const HOME_FEEDS_CACHE_KEY: &str = "home_feeds_cache";

#[derive(Serialize, Deserialize)]
struct CachedHomeFeeds {
    cached_at: i64,
    tracks: Vec<Track>,
    playlists: Vec<AlbumItem>,
}

/// Escapes SQLite `LIKE` wildcards (`\`, `%`, `_`) for queries using `ESCAPE '\'`.
#[allow(dead_code)]
pub fn escape_like_pattern(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

pub struct LocalStore {
    conn: Mutex<Connection>,
}

impl LocalStore {
    pub fn open_default() -> Result<Self, StorageError> {
        let dir = app_data_dir();
        fs::create_dir_all(&dir)?;
        let db_path = dir.join("echo.db");
        let conn = Connection::open(db_path)?;
        let store = Self {
            conn: Mutex::new(conn),
        };
        store.init_schema(true)?;
        Ok(store)
    }

    pub fn open_in_memory() -> Result<Self, StorageError> {
        let conn = Connection::open_in_memory()?;
        let store = Self {
            conn: Mutex::new(conn),
        };
        store.init_schema(false)?;
        Ok(store)
    }

    fn init_schema(&self, enable_wal: bool) -> Result<(), StorageError> {
        let conn = self.conn.lock();
        if enable_wal {
            let _ = conn.pragma_update(None, "journal_mode", "WAL");
        }
        conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS saved_tracks (
                id TEXT PRIMARY KEY,
                json TEXT NOT NULL,
                saved_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS saved_albums (
                id TEXT PRIMARY KEY,
                json TEXT NOT NULL,
                saved_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS play_history (
                track_id TEXT PRIMARY KEY,
                json TEXT NOT NULL,
                play_count INTEGER NOT NULL,
                last_played INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS lyrics_cache (
                video_id TEXT PRIMARY KEY,
                json TEXT NOT NULL,
                cached_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS custom_playlists (
                id TEXT PRIMARY KEY,
                json TEXT NOT NULL,
                updated_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS dismissed_home_tracks (
                track_id TEXT PRIMARY KEY,
                dismissed_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS motion_art_cache (
                cache_key TEXT PRIMARY KEY,
                video_url TEXT,
                checked_at INTEGER NOT NULL
            );
            ",
        )?;
        Ok(())
    }

    pub fn save_track(&self, track: &Track) -> Result<(), StorageError> {
        let json = serde_json::to_string(track)?;
        let now = unix_now();
        self.conn.lock().execute(
            "INSERT OR REPLACE INTO saved_tracks (id, json, saved_at) VALUES (?1, ?2, ?3)",
            params![track.id, json, now],
        )?;
        Ok(())
    }

    pub fn remove_saved_track(&self, track_id: &str) -> Result<(), StorageError> {
        self.conn
            .lock()
            .execute("DELETE FROM saved_tracks WHERE id = ?1", params![track_id])?;
        Ok(())
    }

    pub fn list_saved_tracks(&self) -> Result<Vec<Track>, StorageError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("SELECT json FROM saved_tracks ORDER BY saved_at DESC")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut out = Vec::new();
        for json in rows.flatten() {
            if let Ok(track) = serde_json::from_str::<Track>(&json) {
                out.push(track);
            }
        }
        Ok(out)
    }

    pub fn save_album(&self, album: &AlbumItem) -> Result<(), StorageError> {
        let json = serde_json::to_string(album)?;
        let now = unix_now();
        self.conn.lock().execute(
            "INSERT OR REPLACE INTO saved_albums (id, json, saved_at) VALUES (?1, ?2, ?3)",
            params![album.id, json, now],
        )?;
        Ok(())
    }

    pub fn remove_saved_album(&self, album_id: &str) -> Result<(), StorageError> {
        self.conn
            .lock()
            .execute("DELETE FROM saved_albums WHERE id = ?1", params![album_id])?;
        Ok(())
    }

    pub fn list_saved_albums(&self) -> Result<Vec<AlbumItem>, StorageError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("SELECT json FROM saved_albums ORDER BY saved_at DESC")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut out = Vec::new();
        for json in rows.flatten() {
            if let Ok(album) = serde_json::from_str::<AlbumItem>(&json) {
                out.push(album);
            }
        }
        Ok(out)
    }

    pub fn save_custom_playlist(&self, playlist: &CustomPlaylist) -> Result<(), StorageError> {
        let json = serde_json::to_string(playlist)?;
        self.conn.lock().execute(
            "INSERT OR REPLACE INTO custom_playlists (id, json, updated_at) VALUES (?1, ?2, ?3)",
            params![playlist.id, json, playlist.updated_at],
        )?;
        Ok(())
    }

    pub fn delete_custom_playlist(&self, playlist_id: &str) -> Result<(), StorageError> {
        self.conn.lock().execute(
            "DELETE FROM custom_playlists WHERE id = ?1",
            params![playlist_id],
        )?;
        Ok(())
    }

    pub fn list_custom_playlists(&self) -> Result<Vec<CustomPlaylist>, StorageError> {
        let conn = self.conn.lock();
        let mut stmt =
            conn.prepare("SELECT json FROM custom_playlists ORDER BY updated_at DESC")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut out = Vec::new();
        for json in rows.flatten() {
            if let Ok(pl) = serde_json::from_str::<CustomPlaylist>(&json) {
                out.push(pl);
            }
        }
        Ok(out)
    }

    pub fn record_play(&self, track: &Track) -> Result<(), StorageError> {
        let json = serde_json::to_string(track)?;
        let now = unix_now();
        self.conn.lock().execute(
            "INSERT INTO play_history (track_id, json, play_count, last_played)
             VALUES (?1, ?2, 1, ?3)
             ON CONFLICT(track_id) DO UPDATE SET
               json = excluded.json,
               play_count = play_history.play_count + 1,
               last_played = excluded.last_played",
            params![track.id, json, now],
        )?;
        Ok(())
    }

    pub fn top_played_tracks(&self, limit: usize) -> Result<Vec<Track>, StorageError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT json FROM play_history ORDER BY play_count DESC, last_played DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |row| row.get::<_, String>(0))?;
        let mut out = Vec::new();
        for json in rows.flatten() {
            if let Ok(track) = serde_json::from_str::<Track>(&json) {
                out.push(track);
            }
        }
        Ok(out)
    }

    pub fn recently_played_tracks(&self, limit: usize) -> Result<Vec<Track>, StorageError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT json FROM play_history ORDER BY last_played DESC, play_count DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |row| row.get::<_, String>(0))?;
        let mut out = Vec::new();
        for json in rows.flatten() {
            if let Ok(track) = serde_json::from_str::<Track>(&json) {
                out.push(track);
            }
        }
        Ok(out)
    }

    pub fn get_cached_home_feeds(&self, max_age_secs: i64) -> Option<(Vec<Track>, Vec<AlbumItem>)> {
        let raw = self.get_setting(HOME_FEEDS_CACHE_KEY).ok().flatten()?;
        let cached: CachedHomeFeeds = serde_json::from_str(&raw).ok()?;
        let age = unix_now().saturating_sub(cached.cached_at);
        if age <= max_age_secs {
            Some((cached.tracks, cached.playlists))
        } else {
            None
        }
    }

    pub fn put_cached_home_feeds(
        &self,
        tracks: &[Track],
        playlists: &[AlbumItem],
    ) -> Result<(), StorageError> {
        let payload = CachedHomeFeeds {
            cached_at: unix_now(),
            tracks: tracks.to_vec(),
            playlists: playlists.to_vec(),
        };
        let json = serde_json::to_string(&payload)?;
        self.set_setting(HOME_FEEDS_CACHE_KEY, &json)
    }

    pub fn remove_play_history(&self, track_id: &str) -> Result<(), StorageError> {
        self.conn
            .lock()
            .execute("DELETE FROM play_history WHERE track_id = ?1", params![track_id])?;
        Ok(())
    }

    pub fn dismiss_home_track(&self, track_id: &str) -> Result<(), StorageError> {
        let now = unix_now();
        self.conn.lock().execute(
            "INSERT OR REPLACE INTO dismissed_home_tracks (track_id, dismissed_at) VALUES (?1, ?2)",
            params![track_id, now],
        )?;
        Ok(())
    }

    pub fn list_dismissed_home_tracks(&self) -> Result<HashSet<String>, StorageError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("SELECT track_id FROM dismissed_home_tracks")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut out = HashSet::new();
        for id in rows.flatten() {
            out.insert(id);
        }
        Ok(out)
    }

    pub fn get_cached_lyrics(&self, video_id: &str) -> Result<Option<LyricsData>, StorageError> {
        let conn = self.conn.lock();
        let raw: Option<String> = conn
            .query_row(
                "SELECT json FROM lyrics_cache WHERE video_id = ?1",
                params![video_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(raw.and_then(|s| serde_json::from_str::<LyricsData>(&s).ok()))
    }

    pub fn put_cached_lyrics(&self, video_id: &str, data: &LyricsData) -> Result<(), StorageError> {
        let json = serde_json::to_string(data)?;
        let now = unix_now();
        self.conn.lock().execute(
            "INSERT OR REPLACE INTO lyrics_cache (video_id, json, cached_at) VALUES (?1, ?2, ?3)",
            params![video_id, json, now],
        )?;
        Ok(())
    }

    pub fn get_setting(&self, key: &str) -> Result<Option<String>, StorageError> {
        let conn = self.conn.lock();
        let val = conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()?;
        Ok(val)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), StorageError> {
        self.conn.lock().execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn get_motion_art_cache(
        &self,
        key: &str,
    ) -> Result<Option<MotionArtCacheEntry>, StorageError> {
        let conn = self.conn.lock();
        let row: Option<(Option<String>, i64)> = conn
            .query_row(
                "SELECT video_url, checked_at FROM motion_art_cache WHERE cache_key = ?1",
                params![key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(row.map(|(video_url, checked_at)| match video_url {
            Some(url) => MotionArtCacheEntry::Hit(url),
            None => MotionArtCacheEntry::Miss { checked_at },
        }))
    }

    pub fn put_motion_art_cache(
        &self,
        key: &str,
        video_url: Option<&str>,
    ) -> Result<(), StorageError> {
        let now = unix_now();
        self.conn.lock().execute(
            "INSERT OR REPLACE INTO motion_art_cache (cache_key, video_url, checked_at) VALUES (?1, ?2, ?3)",
            params![key, video_url, now],
        )?;
        Ok(())
    }

    pub fn clear_motion_art_cache(&self) -> Result<(), StorageError> {
        self.conn.lock().execute("DELETE FROM motion_art_cache", [])?;
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MotionArtCacheEntry {
    Hit(String),
    Miss { checked_at: i64 },
}

pub fn render_image_bytes(img: &RenderImage) -> usize {
    (0..img.frame_count())
        .map(|i| {
            let sz = img.size(i);
            let w = sz.width.0.max(0) as usize;
            let h = sz.height.0.max(0) as usize;
            w.saturating_mul(h).saturating_mul(4)
        })
        .sum()
}

struct ImageMemoryStore {
    cache: LruCache<String, (Arc<RenderImage>, usize)>,
    current_bytes: usize,
    max_bytes: usize,
    evicted: Vec<Arc<RenderImage>>,
}

impl ImageMemoryStore {
    fn new(max_bytes: usize) -> Self {
        Self {
            cache: LruCache::unbounded(),
            current_bytes: 0,
            max_bytes,
            evicted: Vec::new(),
        }
    }

    fn get(&mut self, key: &str) -> Option<Arc<RenderImage>> {
        self.cache.get(key).map(|(img, _)| img.clone())
    }

    fn put(&mut self, key: String, img: Arc<RenderImage>) {
        let bytes = render_image_bytes(&img);
        if let Some((old_img, old_bytes)) = self.cache.put(key, (img.clone(), bytes)) {
            self.current_bytes = self.current_bytes.saturating_sub(old_bytes);
            if !Arc::ptr_eq(&old_img, &img) {
                self.evicted.push(old_img);
            }
        }
        self.current_bytes = self.current_bytes.saturating_add(bytes);
        while self.current_bytes > self.max_bytes && self.cache.len() > 1 {
            let Some((_, (evicted_img, evicted_bytes))) = self.cache.pop_lru() else {
                break;
            };
            self.current_bytes = self.current_bytes.saturating_sub(evicted_bytes);
            self.evicted.push(evicted_img);
        }
    }

    fn take_evicted(&mut self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.evicted)
    }

    fn clear(&mut self) -> Vec<Arc<RenderImage>> {
        while let Some((_, (img, _))) = self.cache.pop_lru() {
            self.evicted.push(img);
        }
        self.current_bytes = 0;
        std::mem::take(&mut self.evicted)
    }
}

pub struct ImageCache {
    memory: Mutex<ImageMemoryStore>,
    inflight: Mutex<std::collections::HashSet<String>>,
    disk_dir: PathBuf,
    client: Client,
}

pub struct ActiveArtwork {
    pub hi_res: Arc<RenderImage>,
    pub blurred_frames: Option<Arc<RenderImage>>,
    pub source_img: Arc<DynamicImage>,
    pub cover_luminance: f32,
    pub palette: AmbientPalette,
    pub local_cover_path: Option<PathBuf>,
}

impl ImageCache {
    pub fn new() -> Self {
        let disk_dir = app_cache_dir().join("images");
        let _ = fs::create_dir_all(&disk_dir);
        let client = Client::builder()
            .timeout(std::time::Duration::from_secs(12))
            .build()
            .unwrap_or_else(|_| Client::new());

        Self {
            memory: Mutex::new(ImageMemoryStore::new(MAX_MEMORY_IMAGE_BYTES)),
            inflight: Mutex::new(std::collections::HashSet::new()),
            disk_dir,
            client,
        }
    }

    pub fn get_cached(&self, url: &str) -> Option<Arc<RenderImage>> {
        self.memory.lock().get(url)
    }

    pub fn take_evicted(&self) -> Vec<Arc<RenderImage>> {
        self.memory.lock().take_evicted()
    }

    pub fn clear_memory(&self) -> Vec<Arc<RenderImage>> {
        let evicted = self.memory.lock().clear();
        self.inflight.lock().clear();
        evicted
    }

    pub fn mark_inflight(&self, url: &str) -> bool {
        let mut inflight = self.inflight.lock();
        if inflight.contains(url) {
            false
        } else {
            inflight.insert(url.to_string());
            true
        }
    }

    pub fn clear_inflight(&self, url: &str) {
        self.inflight.lock().remove(url);
    }

    async fn fetch_or_read_disk(&self, cache_key: &str, url: &str) -> Option<Vec<u8>> {
        if !url.starts_with("http://") && !url.starts_with("https://") {
            let local_path = url.strip_prefix("file:///").or_else(|| url.strip_prefix("file://")).unwrap_or(url);
            return tokio::fs::read(local_path).await.ok();
        }
        let disk_path = self.disk_dir.join(format!("{:016x}.img", hash_str(cache_key)));
        if let Ok(cached) = tokio::fs::read(&disk_path).await {
            return Some(cached);
        }
        let resp = self.client.get(url).send().await.ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let downloaded = resp.bytes().await.ok()?.to_vec();
        let _ = tokio::fs::write(&disk_path, &downloaded).await;
        if PRUNE_WRITE_COUNTER
            .fetch_add(1, Ordering::Relaxed)
            .is_multiple_of(24)
        {
            let dir = self.disk_dir.clone();
            tokio::task::spawn_blocking(move || {
                prune_disk_cache(&dir, MAX_DISK_IMAGE_BYTES);
            });
        }
        Some(downloaded)
    }

    pub async fn load_image(
        &self,
        url: &str,
        max_dim: u32,
        compute_palette: bool,
    ) -> Option<(Arc<RenderImage>, Option<AmbientPalette>)> {
        let bytes = self.fetch_or_read_disk(url, url).await?;

        let decoded = tokio::task::spawn_blocking(move || {
            let dyn_img = crop_video_letterbox(image::load_from_memory(&bytes).ok()?);
            let palette = if compute_palette {
                Some(extract_ambient_palette(&dyn_img))
            } else {
                None
            };
            let resized = if dyn_img.width() > max_dim || dyn_img.height() > max_dim {
                dyn_img.thumbnail(max_dim, max_dim)
            } else {
                dyn_img
            };
            let render_img = Arc::new(RenderImage::new(vec![rgba_image_to_frame(resized.into_rgba8())]));
            Some((render_img, palette))
        })
        .await
        .ok()??;

        self.memory.lock().put(url.to_string(), decoded.0.clone());
        Some(decoded)
    }

    pub async fn load_active_artwork(
        &self,
        url: &str,
        shader: ShaderSettings,
    ) -> Option<ActiveArtwork> {
        self.load_active_artwork_inner(url, shader, None).await
    }

    pub async fn load_active_artwork_cancellable(
        &self,
        url: &str,
        shader: ShaderSettings,
        active_seq: &Arc<AtomicU64>,
        expected_seq: u64,
    ) -> Option<ActiveArtwork> {
        self.load_active_artwork_inner(url, shader, Some((Arc::clone(active_seq), expected_seq)))
            .await
    }

    async fn load_active_artwork_inner(
        &self,
        url: &str,
        shader: ShaderSettings,
        cancel: Option<(Arc<AtomicU64>, u64)>,
    ) -> Option<ActiveArtwork> {
        let is_cancelled = |c: &Option<(Arc<AtomicU64>, u64)>| -> bool {
            c.as_ref()
                .is_some_and(|(active, expected)| active.load(Ordering::Relaxed) != *expected)
        };

        if is_cancelled(&cancel) {
            return None;
        }

        let is_remote = url.starts_with("http://") || url.starts_with("https://");
        let hi_url = if is_remote {
            crate::services::ytm::upgrade_artwork_url(url, 600)
        } else {
            url.to_string()
        };
        let cache_key = format!("hi:{hi_url}");
        let bytes = match self.fetch_or_read_disk(&cache_key, &hi_url).await {
            Some(b) => b,
            None => {
                if is_cancelled(&cancel) {
                    return None;
                }
                self.fetch_or_read_disk(url, url).await?
            }
        };

        if is_cancelled(&cancel) {
            return None;
        }

        let smtc_disk_dir = self.disk_dir.clone();
        let smtc_hash = hash_str(&hi_url);

        let decoded = tokio::task::spawn_blocking(move || {
            if is_cancelled(&cancel) {
                return None;
            }
            let raw_img = image::load_from_memory(&bytes).ok()?;
            let raw_dims = raw_img.dimensions();
            let dyn_img = crop_video_letterbox(raw_img);
            let smtc_bytes: &[u8] = if dyn_img.dimensions() != raw_dims {
                &[]
            } else {
                &bytes
            };
            let local_cover_path =
                write_smtc_cover_file(&smtc_disk_dir, smtc_hash, smtc_bytes, &dyn_img);
            let palette = extract_ambient_palette(&dyn_img);
            let cover_luminance = compute_cover_luminance(&dyn_img);
            let hi_img = if dyn_img.width() > 500 || dyn_img.height() > 500 {
                dyn_img.thumbnail(500, 500)
            } else {
                dyn_img.clone()
            };
            let hi_res = Arc::new(RenderImage::new(vec![rgba_image_to_frame(hi_img.into_rgba8())]));
            // Retain only the 72x72 source needed for shader rebuilds (~20 KB vs ~1.4 MB).
            let shader_source = Arc::new(dyn_img.resize_exact(
                SHADER_FRAME_SIZE,
                SHADER_FRAME_SIZE,
                image::imageops::FilterType::Triangle,
            ));
            let blurred_frames = if shader.enabled {
                if is_cancelled(&cancel) {
                    return None;
                }
                Some(build_shader_frames(&shader_source, shader))
            } else {
                None
            };
            Some(ActiveArtwork {
                hi_res,
                blurred_frames,
                source_img: shader_source,
                cover_luminance,
                palette,
                local_cover_path,
            })
        })
        .await
        .ok()??;

        self.memory.lock().put(cache_key, decoded.hi_res.clone());
        Some(decoded)
    }
}

/// Strips symmetric black letterbox bars from 4:3 YouTube video thumbnails (e.g. 480x360
/// `hqdefault.jpg`) while leaving square album covers, clean 16:9 art, and dark covers intact.
pub(crate) fn crop_video_letterbox(img: DynamicImage) -> DynamicImage {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 || w <= h {
        return img;
    }
    let ratio = w as f32 / h as f32;
    if !(1.25..=1.45).contains(&ratio) {
        return img;
    }

    let rgb = img.to_rgb8();
    let step_x = (w / 64).max(1) as usize;
    let is_black_row = |y: u32| -> bool {
        let mut total = 0usize;
        let mut black = 0usize;
        for x in (0..w).step_by(step_x) {
            let p = rgb.get_pixel(x, y).0;
            total += 1;
            if p[0] <= 14 && p[1] <= 14 && p[2] <= 14 {
                black += 1;
            }
        }
        total > 0 && black * 100 >= total * 98
    };

    let max_scan = h / 4;
    let mut top = 0u32;
    while top < max_scan && is_black_row(top) {
        top += 1;
    }

    let mut bottom = 0u32;
    while bottom < max_scan && is_black_row(h - 1 - bottom) {
        bottom += 1;
    }

    let min_bar = (h / 16).max(8);
    if top < min_bar || bottom < min_bar {
        return img;
    }
    if top.abs_diff(bottom) > (h / 20).max(4) {
        return img;
    }

    let new_h = h.saturating_sub(top + bottom);
    if new_h < h / 2 {
        return img;
    }

    let step_y = (new_h / 16).max(1) as usize;
    let mut has_non_black_center = false;
    'center: for y in (top..(h - bottom)).step_by(step_y) {
        for x in (0..w).step_by(step_x) {
            let p = rgb.get_pixel(x, y).0;
            if p[0] > 24 || p[1] > 24 || p[2] > 24 {
                has_non_black_center = true;
                break 'center;
            }
        }
    }
    if !has_non_black_center {
        return img;
    }

    img.crop_imm(0, top, w, new_h)
}

fn write_smtc_cover_file(
    disk_dir: &std::path::Path,
    url_hash: u64,
    raw_bytes: &[u8],
    dyn_img: &DynamicImage,
) -> Option<PathBuf> {
    if raw_bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        let p = disk_dir.join(format!("smtc_{url_hash:016x}.jpg"));
        if !p.exists() && fs::write(&p, raw_bytes).is_err() {
            return None;
        }
        return Some(p);
    }
    if raw_bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        let p = disk_dir.join(format!("smtc_{url_hash:016x}.png"));
        if !p.exists() && fs::write(&p, raw_bytes).is_err() {
            return None;
        }
        return Some(p);
    }
    let p = disk_dir.join(format!("smtc_{url_hash:016x}.png"));
    if !p.exists() {
        let thumb = if dyn_img.width() > 320 || dyn_img.height() > 320 {
            dyn_img.thumbnail(320, 320)
        } else {
            dyn_img.clone()
        };
        if thumb.save_with_format(&p, image::ImageFormat::Png).is_err() {
            return None;
        }
    }
    Some(p)
}

/// Decodes a pre-blurred backdrop image directly into a GPU `RenderImage` without runtime blur work.
pub fn decode_prebaked_backdrop(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    let dyn_img = image::load_from_memory(bytes).ok()?;
    Some(Arc::new(RenderImage::new(vec![rgba_image_to_frame(
        dyn_img.into_rgba8(),
    )])))
}

#[allow(dead_code)]
pub fn build_frosted_backdrop(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    let dyn_img = image::load_from_memory(bytes).ok()?;
    let small = dyn_img.thumbnail(240, 160).into_rgba8();
    let blurred = image::imageops::fast_blur(&small, 8.5);
    Some(Arc::new(RenderImage::new(vec![rgba_image_to_frame(blurred)])))
}

fn boost_saturation_pixel(px: &mut image::Rgba<u8>, factor: f32) {
    let r = f32::from(px[0]) / 255.0;
    let g = f32::from(px[1]) / 255.0;
    let b = f32::from(px[2]) / 255.0;
    let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    px[0] = ((luma + (r - luma) * factor).clamp(0.0, 1.0) * 255.0) as u8;
    px[1] = ((luma + (g - luma) * factor).clamp(0.0, 1.0) * 255.0) as u8;
    px[2] = ((luma + (b - luma) * factor).clamp(0.0, 1.0) * 255.0) as u8;
}

fn sample_bilinear(img: &RgbaImage, sx: f32, sy: f32) -> image::Rgba<u8> {
    let max_x = (img.width() - 1) as f32;
    let max_y = (img.height() - 1) as f32;
    let cx = sx.clamp(0.0, max_x);
    let cy = sy.clamp(0.0, max_y);
    let x0 = cx.floor() as u32;
    let y0 = cy.floor() as u32;
    let x1 = (x0 + 1).min(img.width() - 1);
    let y1 = (y0 + 1).min(img.height() - 1);
    let fx = cx - x0 as f32;
    let fy = cy - y0 as f32;

    let p00 = img.get_pixel(x0, y0);
    let p10 = img.get_pixel(x1, y0);
    let p01 = img.get_pixel(x0, y1);
    let p11 = img.get_pixel(x1, y1);

    let mut out = [0u8; 4];
    for c in 0..4 {
        let top = f32::from(p00[c]) * (1.0 - fx) + f32::from(p10[c]) * fx;
        let bot = f32::from(p01[c]) * (1.0 - fx) + f32::from(p11[c]) * fx;
        out[c] = (top * (1.0 - fy) + bot * fy).round().clamp(0.0, 255.0) as u8;
    }
    image::Rgba(out)
}

fn compute_cover_luminance(img: &DynamicImage) -> f32 {
    let thumb = img.thumbnail(16, 16);
    let mut sum = 0.0f32;
    let mut count = 0u32;
    for (_, _, px) in thumb.pixels() {
        let r = f32::from(px[0]) / 255.0;
        let g = f32::from(px[1]) / 255.0;
        let b = f32::from(px[2]) / 255.0;
        sum += 0.2126 * r + 0.7152 * g + 0.0722 * b;
        count += 1;
    }
    if count == 0 { 0.0 } else { sum / count as f32 }
}

pub fn build_shader_frames(img: &DynamicImage, shader: ShaderSettings) -> Arc<RenderImage> {
    const SIZE: u32 = SHADER_FRAME_SIZE;
    const FRAMES: usize = 108;
    let mut small = if img.width() == SIZE && img.height() == SIZE {
        img.to_rgba8()
    } else {
        img.resize_exact(SIZE, SIZE, image::imageops::FilterType::Triangle)
            .into_rgba8()
    };
    let sat = shader.saturation.clamp(0.5, 2.0);
    for px in small.pixels_mut() {
        boost_saturation_pixel(px, sat);
    }
    let sigma = (1.0 + (shader.blur_passes.clamp(1, 16) as f32) * 0.75).clamp(1.5, 14.0);
    let blurred = image::imageops::fast_blur(&small, sigma);
    let warp_amp = shader.warp_intensity.clamp(0.0, 1.0) * 6.5;
    let dither = shader.dithering.clamp(0.0, 0.03) * 255.0;

    let center = (SIZE as f32 - 1.0) * 0.5;
    // Zoom deep into interior pixels so rotated and warped samples never touch border clamping.
    let inv_zoom = 1.0 / 1.82;

    let mut frames = Vec::with_capacity(FRAMES);
    for idx in 0..FRAMES {
        let angle = (idx as f32) * std::f32::consts::TAU / (FRAMES as f32);
        let (sin_a, cos_a) = angle.sin_cos();
        let mut out = RgbaImage::new(SIZE, SIZE);
        for y in 0..SIZE {
            let dy = (y as f32 - center) * inv_zoom;
            for x in 0..SIZE {
                let dx = (x as f32 - center) * inv_zoom;
                let mut sx = dx * cos_a - dy * sin_a + center;
                let mut sy = dx * sin_a + dy * cos_a + center;
                if warp_amp > 0.01 {
                    let phase_x = (sx * 0.09) + angle;
                    let phase_y = (sy * 0.09) - angle;
                    sx += phase_y.sin() * warp_amp;
                    sy += phase_x.cos() * warp_amp;
                }
                let mut px = sample_bilinear(&blurred, sx, sy);
                if dither > 0.01 {
                    let hash = ((x.wrapping_mul(73856093)
                        ^ y.wrapping_mul(19349663)
                        ^ (idx as u32).wrapping_mul(83492791))
                        & 0xFF) as f32
                        / 255.0
                        - 0.5;
                    let delta = hash * dither * 2.0;
                    for c in 0..3 {
                        px[c] = (f32::from(px[c]) + delta).clamp(0.0, 255.0) as u8;
                    }
                }
                out.put_pixel(x, y, px);
            }
        }
        frames.push(rgba_image_to_frame(out));
    }
    Arc::new(RenderImage::new(frames))
}

fn rgba_image_to_frame(mut rgba: RgbaImage) -> Frame {
    // GPUI RenderImage expects premultiplied BGRA frames.
    for pixel in rgba.as_chunks_mut::<4>().0 {
        let a = u16::from(pixel[3]);
        let r = (u16::from(pixel[0]) * a / 255) as u8;
        let g = (u16::from(pixel[1]) * a / 255) as u8;
        let b = (u16::from(pixel[2]) * a / 255) as u8;
        pixel[0] = b;
        pixel[1] = g;
        pixel[2] = r;
    }
    Frame::new(rgba)
}

/// Sample a thumbnail at 32x32 and clamp HSL lightness to [0.12, 0.22] so foreground text passes WCAG AA.
pub fn extract_ambient_palette(img: &DynamicImage) -> AmbientPalette {
    let small = img.thumbnail(32, 32);
    let mut hue_bins = [0u32; 12];
    let mut total_sat = 0.0f32;
    let mut count = 0u32;

    for (_, _, px) in small.pixels() {
        let r = f32::from(px[0]) / 255.0;
        let g = f32::from(px[1]) / 255.0;
        let b = f32::from(px[2]) / 255.0;
        let (h, s, l) = rgb_to_hsl(r, g, b);
        if s > 0.12 && l > 0.08 && l < 0.92 {
            let bin = ((h * 12.0).floor() as usize).min(11);
            hue_bins[bin] += 1;
            total_sat += s;
            count += 1;
        }
    }

    if count == 0 {
        return AmbientPalette::default();
    }

    let (primary_bin, _) = hue_bins
        .iter()
        .enumerate()
        .max_by_key(|(_, c)| *c)
        .unwrap_or((8, &0));

    let secondary_bin = hue_bins
        .iter()
        .enumerate()
        .filter(|(idx, _)| {
            let dist = idx.abs_diff(primary_bin);
            dist.min(12 - dist) >= 2
        })
        .max_by_key(|(_, c)| *c)
        .map(|(idx, _)| idx)
        .unwrap_or((primary_bin + 3) % 12);

    let avg_sat = (total_sat / count as f32).clamp(0.35, 0.65);

    AmbientPalette {
        primary_hsl: [(primary_bin as f32 + 0.5) / 12.0, avg_sat, 0.18],
        secondary_hsl: [
            (secondary_bin as f32 + 0.5) / 12.0,
            (avg_sat * 0.9).clamp(0.35, 0.65),
            0.14,
        ],
    }
}

#[cfg(test)]
pub fn hsl_to_rgb(h: f32, s: f32, l: f32) -> [f32; 3] {
    if s <= 0.0 {
        return [l, l, l];
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    [
        hue_to_rgb(p, q, h + 1.0 / 3.0),
        hue_to_rgb(p, q, h),
        hue_to_rgb(p, q, h - 1.0 / 3.0),
    ]
}

#[cfg(test)]
fn hue_to_rgb(p: f32, q: f32, mut t: f32) -> f32 {
    if t < 0.0 {
        t += 1.0;
    }
    if t > 1.0 {
        t -= 1.0;
    }
    if t < 1.0 / 6.0 {
        return p + (q - p) * 6.0 * t;
    }
    if t < 0.5 {
        return q;
    }
    if t < 2.0 / 3.0 {
        return p + (q - p) * (2.0 / 3.0 - t) * 6.0;
    }
    p
}

fn rgb_to_hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    if (max - min).abs() < f32::EPSILON {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if (max - r).abs() < f32::EPSILON {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() < f32::EPSILON {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h / 6.0, s, l)
}

pub fn app_data_dir() -> PathBuf {
    ProjectDirs::from("app", "Echo", "Echo")
        .map(|d| d.data_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from(".echo-data"))
}

pub fn app_cache_dir() -> PathBuf {
    ProjectDirs::from("app", "Echo", "Echo")
        .map(|d| d.cache_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from(".echo-cache"))
}

fn hash_str(value: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn prune_disk_cache(dir: &Path, max_bytes: u64) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
    let mut total = 0u64;
    for entry in entries.flatten() {
        if let Ok(meta) = entry.metadata()
            && meta.is_file()
        {
            let size = meta.len();
            let modified = meta.modified().unwrap_or(UNIX_EPOCH);
            total = total.saturating_add(size);
            files.push((entry.path(), size, modified));
        }
    }
    if total <= max_bytes {
        return;
    }
    files.sort_by_key(|(_, _, time)| *time);
    for (path, size, _) in files {
        if total <= max_bytes {
            break;
        }
        if fs::remove_file(path).is_ok() {
            total = total.saturating_sub(size);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::LyricsSource;
    use crate::models::SyncKind;
    use image::{Rgba, RgbaImage};

    fn rel_luminance(rgb: [f32; 3]) -> f32 {
        let lin = |c: f32| {
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(rgb[0]) + 0.7152 * lin(rgb[1]) + 0.0722 * lin(rgb[2])
    }

    fn contrast_ratio(fg: [f32; 3], bg: [f32; 3]) -> f32 {
        let l1 = rel_luminance(fg);
        let l2 = rel_luminance(bg);
        let (hi, lo) = if l1 > l2 { (l1, l2) } else { (l2, l1) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn sqlite_crud_roundtrip() {
        let store = LocalStore::open_in_memory().expect("in-memory sqlite");
        let track = Track {
            id: "vid123".to_string(),
            title: "Test Song".to_string(),
            artist: "Test Artist".to_string(),
            artist_id: Some("art123".to_string()),
            album: Some("Test Album".to_string()),
            album_id: Some("alb123".to_string()),
            year: Some("2025".to_string()),
            duration_secs: 210,
            thumbnail_url: None,
            is_video: false,
        };
        store.save_track(&track).expect("save track");
        assert_eq!(store.list_saved_tracks().expect("list").len(), 1);
        store.remove_saved_track("vid123").expect("remove track");
        assert!(store.list_saved_tracks().expect("list").is_empty());

        let album = AlbumItem {
            id: "alb123".to_string(),
            title: "Test Album".to_string(),
            subtitle: "2025".to_string(),
            thumbnail_url: None,
            is_playlist: false,
        };
        store.save_album(&album).expect("save album");
        assert_eq!(store.list_saved_albums().expect("list albums").len(), 1);

        store.record_play(&track).expect("record play 1");
        store.record_play(&track).expect("record play 2");
        assert_eq!(store.top_played_tracks(5).expect("top played").len(), 1);

        let lyrics = LyricsData {
            source: LyricsSource::BetterLyricsUnison,
            sync_kind: SyncKind::Line,
            lines: Vec::new(),
        };
        store.put_cached_lyrics("vid123", &lyrics).expect("put lyrics");
        assert_eq!(
            store.get_cached_lyrics("vid123").expect("get lyrics"),
            Some(lyrics)
        );
    }

    #[test]
    fn ambient_palette_guarantees_wcag_aa_contrast() {
        let bright_samples = [
            Rgba([255, 255, 255, 255]),
            Rgba([255, 240, 0, 255]),
            Rgba([0, 255, 210, 255]),
            Rgba([10, 10, 10, 255]),
        ];
        let white = [1.0, 1.0, 1.0];
        let muted = [194.0 / 255.0, 194.0 / 255.0, 194.0 / 255.0];

        for color in bright_samples {
            let img = DynamicImage::ImageRgba8(RgbaImage::from_pixel(32, 32, color));
            let palette = extract_ambient_palette(&img);
            for hsl in [palette.primary_hsl, palette.secondary_hsl] {
                assert!(hsl[2] >= 0.12 && hsl[2] <= 0.22);
                let rgb = hsl_to_rgb(hsl[0], hsl[1], hsl[2]);
                assert!(contrast_ratio(white, rgb) >= 4.5);
                assert!(contrast_ratio(muted, rgb) >= 4.5);
            }
        }
    }

    #[test]
    fn escapes_sqlite_like_wildcards() {
        assert_eq!(escape_like_pattern(r"100%_a\b"), r"100\%\_a\\b");
    }

    #[test]
    fn dismiss_home_track_and_remove_history_roundtrip() {
        let store = LocalStore::open_in_memory().expect("in-memory sqlite");
        let track = Track {
            id: "vid_rm".to_string(),
            title: "Song To Remove".to_string(),
            artist: "Artist".to_string(),
            artist_id: None,
            album: None,
            album_id: None,
            year: None,
            duration_secs: 180,
            thumbnail_url: None,
            is_video: false,
        };
        store.record_play(&track).expect("record play");
        assert_eq!(store.top_played_tracks(5).expect("top played").len(), 1);

        store.remove_play_history("vid_rm").expect("remove play history");
        assert!(store.top_played_tracks(5).expect("top played").is_empty());

        store.dismiss_home_track("vid_rm").expect("dismiss home track");
        let dismissed = store
            .list_dismissed_home_tracks()
            .expect("list dismissed home tracks");
        assert!(dismissed.contains("vid_rm"));
    }

    #[test]
    fn recently_played_and_home_feed_cache_work() {
        let store = LocalStore::open_in_memory().expect("in-memory sqlite");
        let t1 = Track {
            id: "r1".to_string(),
            title: "First".to_string(),
            artist: "Artist".to_string(),
            artist_id: None,
            album: None,
            album_id: None,
            year: None,
            duration_secs: 120,
            thumbnail_url: None,
            is_video: false,
        };
        let t2 = Track {
            id: "r2".to_string(),
            title: "Second".to_string(),
            ..t1.clone()
        };
        store.record_play(&t1).expect("record t1");
        store.record_play(&t2).expect("record t2");
        let recent = store.recently_played_tracks(5).expect("recent");
        assert_eq!(recent.len(), 2);

        let pl = AlbumItem {
            id: "pl1".to_string(),
            title: "Top Mix".to_string(),
            subtitle: "Mix".to_string(),
            thumbnail_url: None,
            is_playlist: true,
        };
        store
            .put_cached_home_feeds(&[t1.clone(), t2], &[pl.clone()])
            .expect("put home cache");
        let (tracks, playlists) = store
            .get_cached_home_feeds(900)
            .expect("cached home feeds should hit");
        assert_eq!(tracks.len(), 2);
        assert_eq!(playlists, vec![pl]);
    }

    #[test]
    fn image_memory_store_enforces_byte_budget_and_records_evictions() {
        let mut store = ImageMemoryStore::new(1024); // 1 KB cap
        let mk_img = |w: u32, h: u32| -> Arc<RenderImage> {
            let rgba = RgbaImage::from_pixel(w, h, Rgba([10, 20, 30, 255]));
            Arc::new(RenderImage::new(vec![rgba_image_to_frame(rgba)]))
        };
        // Each 16x16 RGBA image is 1024 bytes.
        let img1 = mk_img(16, 16);
        let img2 = mk_img(16, 16);
        let img3 = mk_img(16, 16);

        store.put("k1".to_string(), img1.clone());
        assert_eq!(store.current_bytes, 1024);
        assert!(store.take_evicted().is_empty());

        store.put("k2".to_string(), img2.clone());
        assert_eq!(store.current_bytes, 1024);
        assert!(store.get("k1").is_none());
        assert!(store.get("k2").is_some());
        let evicted = store.take_evicted();
        assert_eq!(evicted.len(), 1);
        assert!(Arc::ptr_eq(&evicted[0], &img1));

        // Replacing same key queues the old image for drop and updates byte total.
        store.put("k2".to_string(), img3.clone());
        assert_eq!(store.current_bytes, 1024);
        let evicted2 = store.take_evicted();
        assert_eq!(evicted2.len(), 1);
        assert!(Arc::ptr_eq(&evicted2[0], &img2));
    }

    #[test]
    fn image_memory_store_clear_evicts_all_and_resets_bytes() {
        let mut store = ImageMemoryStore::new(4096);
        let mk_img = |w: u32, h: u32| -> Arc<RenderImage> {
            let rgba = RgbaImage::from_pixel(w, h, Rgba([40, 50, 60, 255]));
            Arc::new(RenderImage::new(vec![rgba_image_to_frame(rgba)]))
        };
        let img1 = mk_img(16, 16);
        let img2 = mk_img(16, 16);
        store.put("k1".to_string(), img1.clone());
        store.put("k2".to_string(), img2.clone());
        assert_eq!(store.current_bytes, 2048);

        let cleared = store.clear();
        assert_eq!(store.current_bytes, 0);
        assert!(store.get("k1").is_none());
        assert!(store.get("k2").is_none());
        assert!(store.take_evicted().is_empty());
        assert_eq!(cleared.len(), 2);
        assert!(cleared.iter().any(|img| Arc::ptr_eq(img, &img1)));
        assert!(cleared.iter().any(|img| Arc::ptr_eq(img, &img2)));
    }

    #[test]
    fn decode_prebaked_backdrop_loads_asset() {
        let img = decode_prebaked_backdrop(include_bytes!("../../assets/backdrop-frosted.png"))
            .expect("prebaked backdrop should decode");
        assert_eq!(img.frame_count(), 1);
        let sz = img.size(0);
        assert!(sz.width.0 <= 240 && sz.height.0 <= 160);
    }

    #[test]
    fn motion_art_cache_roundtrips_hits_misses_and_clear() {
        let store = LocalStore::open_in_memory().expect("in-memory sqlite");
        assert!(
            store
                .get_motion_art_cache("frank ocean|blonde")
                .expect("query")
                .is_none()
        );

        store
            .put_motion_art_cache("frank ocean|blonde", Some("https://mvod.itunes.apple.com/a.mp4"))
            .expect("put hit");
        assert_eq!(
            store.get_motion_art_cache("frank ocean|blonde").expect("get"),
            Some(MotionArtCacheEntry::Hit(
                "https://mvod.itunes.apple.com/a.mp4".to_string()
            ))
        );

        store
            .put_motion_art_cache("unknown|track", None)
            .expect("put miss");
        assert!(matches!(
            store.get_motion_art_cache("unknown|track").expect("get miss"),
            Some(MotionArtCacheEntry::Miss { .. })
        ));

        store.clear_motion_art_cache().expect("clear");
        assert!(
            store
                .get_motion_art_cache("frank ocean|blonde")
                .expect("after clear")
                .is_none()
        );
    }

    #[test]
    fn crops_symmetric_4_3_letterbox_bars() {
        let mut rgba = RgbaImage::from_pixel(480, 360, Rgba([0, 0, 0, 255]));
        for y in 45..315 {
            for x in 0..480 {
                rgba.put_pixel(x, y, Rgba([180, 90, 210, 255]));
            }
        }
        let cropped = crop_video_letterbox(DynamicImage::ImageRgba8(rgba));
        assert_eq!(cropped.dimensions(), (480, 270));
    }

    #[test]
    fn preserves_square_and_dark_album_art() {
        // Square 1:1 album cover with black top/bottom bands must NOT be cropped.
        let mut square = RgbaImage::from_pixel(300, 300, Rgba([0, 0, 0, 255]));
        for y in 45..255 {
            for x in 0..300 {
                square.put_pixel(x, y, Rgba([220, 40, 40, 255]));
            }
        }
        let square_out = crop_video_letterbox(DynamicImage::ImageRgba8(square));
        assert_eq!(square_out.dimensions(), (300, 300));

        // All-black 4:3 cover must NOT be cropped.
        let black = RgbaImage::from_pixel(480, 360, Rgba([4, 4, 4, 255]));
        let black_out = crop_video_letterbox(DynamicImage::ImageRgba8(black));
        assert_eq!(black_out.dimensions(), (480, 360));
    }

    #[test]
    fn deserializes_legacy_track_json_without_is_video() {
        let legacy_json = r#"{
            "id": "legacy1",
            "title": "Legacy Song",
            "artist": "Legacy Artist",
            "album": null,
            "year": "2022",
            "duration_secs": 200,
            "thumbnail_url": null
        }"#;
        let track: Track = serde_json::from_str(legacy_json).expect("legacy track json");
        assert_eq!(track.id, "legacy1");
        assert!(!track.is_video);
    }
}
