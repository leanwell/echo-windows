use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const AUDIO_CACHE_DIR_NAME: &str = "echo-audio-cache";
pub const KARAOKE_STEMS_DIR_NAME: &str = "echo-karaoke-stems";
pub const MOTION_ART_DIR_NAME: &str = "echo-motion";

pub const MAX_KARAOKE_STEMS_BYTES: u64 = 1024 * 1024 * 1024; // 1 GB
pub const MAX_MOTION_ART_BYTES: u64 = 200 * 1024 * 1024; // 200 MB

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TempStorageStats {
    pub audio_bytes: u64,
    pub stems_bytes: u64,
    pub motion_bytes: u64,
}

impl TempStorageStats {
    pub fn total_bytes(self) -> u64 {
        self.audio_bytes
            .saturating_add(self.stems_bytes)
            .saturating_add(self.motion_bytes)
    }
}

pub fn audio_cache_dir() -> PathBuf {
    std::env::temp_dir().join(AUDIO_CACHE_DIR_NAME)
}

pub fn karaoke_stems_dir() -> PathBuf {
    std::env::temp_dir().join(KARAOKE_STEMS_DIR_NAME)
}

pub fn motion_art_dir() -> PathBuf {
    std::env::temp_dir().join(MOTION_ART_DIR_NAME)
}

pub fn dir_size_bytes(dir: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter_map(|e| e.metadata().ok())
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .sum()
}

pub fn measure_temp_storage() -> TempStorageStats {
    TempStorageStats {
        audio_bytes: dir_size_bytes(&audio_cache_dir()),
        stems_bytes: dir_size_bytes(&karaoke_stems_dir()),
        motion_bytes: dir_size_bytes(&motion_art_dir()),
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

/// Removes orphaned `.part` files first, then evicts oldest-mtime regular files until total <= `max_bytes`.
pub fn enforce_dir_size_cap(dir: &Path, max_bytes: u64) -> u64 {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut removed_bytes = 0u64;
    let mut total_bytes = 0u64;
    let mut files: Vec<(PathBuf, u64, SystemTime)> = Vec::new();

    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let len = meta.len();
        if path.extension().and_then(|e| e.to_str()) == Some("part") {
            if fs::remove_file(&path).is_ok() {
                removed_bytes = removed_bytes.saturating_add(len);
            }
            continue;
        }
        let mtime = meta.modified().unwrap_or(UNIX_EPOCH);
        total_bytes = total_bytes.saturating_add(len);
        files.push((path, len, mtime));
    }

    if total_bytes <= max_bytes {
        return removed_bytes;
    }

    files.sort_by_key(|(_, _, t)| *t);
    for (path, len, _) in files {
        if total_bytes <= max_bytes {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total_bytes = total_bytes.saturating_sub(len);
            removed_bytes = removed_bytes.saturating_add(len);
        }
    }
    removed_bytes
}

fn parse_stream_tmp_pid(file_name: &str) -> Option<u32> {
    let rest = file_name.strip_prefix("echo-stream-")?;
    if !rest.ends_with(".tmp") {
        return None;
    }
    let pid_part = rest.split('-').next()?;
    pid_part.parse::<u32>().ok()
}

fn is_process_alive(pid: u32) -> bool {
    if pid == std::process::id() {
        return true;
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, GetLastError};
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        const STILL_ACTIVE_CODE: u32 = 259;

        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            return unsafe { GetLastError() } == ERROR_ACCESS_DENIED;
        }
        let mut exit_code: u32 = 0;
        let ok = unsafe { GetExitCodeProcess(handle, &mut exit_code) };
        unsafe { CloseHandle(handle) };
        ok != 0 && exit_code == STILL_ACTIVE_CODE
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        false
    }
}

/// Deletes `echo-stream-<pid>-*.tmp` files whose owning PID is no longer alive.
pub fn sweep_stale_stream_files(temp_dir: &Path) -> u64 {
    sweep_stale_stream_files_with(temp_dir, is_process_alive)
}

fn sweep_stale_stream_files_with(temp_dir: &Path, alive_fn: fn(u32) -> bool) -> u64 {
    let Ok(entries) = fs::read_dir(temp_dir) else {
        return 0;
    };
    let mut removed = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let Some(pid) = parse_stream_tmp_pid(name) else {
            continue;
        };
        if alive_fn(pid) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_file() && fs::remove_file(&path).is_ok() {
            removed = removed.saturating_add(meta.len());
        }
    }
    removed
}

pub fn clear_dir_files(dir: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        if let Ok(meta) = entry.metadata()
            && meta.is_file()
            && fs::remove_file(&path).is_ok()
        {
            removed = removed.saturating_add(meta.len());
        }
    }
    removed
}

pub fn sweep_on_startup() {
    let tmp = std::env::temp_dir();
    let stale = sweep_stale_stream_files(&tmp);
    let stems = enforce_dir_size_cap(&karaoke_stems_dir(), MAX_KARAOKE_STEMS_BYTES);
    let motion = enforce_dir_size_cap(&motion_art_dir(), MAX_MOTION_ART_BYTES);
    let total = stale + stems + motion;
    if total > 0 {
        tracing::info!(
            "Startup temp sweep reclaimed {} (stream={}, stems={}, motion={})",
            format_bytes(total),
            format_bytes(stale),
            format_bytes(stems),
            format_bytes(motion)
        );
    }
}

pub fn clear_all_temp_files() -> u64 {
    let mut removed = 0u64;
    removed = removed.saturating_add(clear_dir_files(&audio_cache_dir()));
    removed = removed.saturating_add(clear_dir_files(&karaoke_stems_dir()));
    removed = removed.saturating_add(clear_dir_files(&motion_art_dir()));
    removed = removed.saturating_add(sweep_stale_stream_files(&std::env::temp_dir()));
    removed
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;
    use std::time::Duration;

    fn temp_test_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "echo-temp-unit-{tag}-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&dir).expect("mkdir");
        dir
    }

    #[test]
    fn enforce_dir_size_cap_removes_parts_and_oldest_files() {
        let dir = temp_test_dir("cap");
        let part = dir.join("incomplete.part");
        let old_f = dir.join("old.wav");
        let new_f = dir.join("new.wav");

        fs::write(&part, vec![1u8; 64]).expect("write part");
        fs::write(&old_f, vec![2u8; 100]).expect("write old");
        thread::sleep(Duration::from_millis(25));
        fs::write(&new_f, vec![3u8; 100]).expect("write new");

        let removed = enforce_dir_size_cap(&dir, 120);
        assert_eq!(removed, 164);
        assert!(!part.exists());
        assert!(!old_f.exists());
        assert!(new_f.exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sweep_stale_stream_files_keeps_live_pid_and_deletes_dead_pid() {
        let dir = temp_test_dir("stream");
        let live_pid = std::process::id();
        let dead_pid = 999_999_991u32;
        let live_file = dir.join(format!("echo-stream-{live_pid}-1.tmp"));
        let dead_file = dir.join(format!("echo-stream-{dead_pid}-2.tmp"));
        let unrelated = dir.join("other-file.tmp");

        fs::write(&live_file, b"live").expect("write live");
        fs::write(&dead_file, b"deadbytes").expect("write dead");
        fs::write(&unrelated, b"keep").expect("write unrelated");

        let removed = sweep_stale_stream_files_with(&dir, |pid| pid == std::process::id());
        assert_eq!(removed, 9);
        assert!(live_file.exists());
        assert!(!dead_file.exists());
        assert!(unrelated.exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
