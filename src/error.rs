use thiserror::Error;

#[derive(Debug, Error)]
pub enum YtmError {
    #[error("failed to initialize YouTube Music client: {0}")]
    Init(String),
    #[error("YouTube Music request failed: {0}")]
    Request(String),
    #[error("no playable audio stream found for video {0}")]
    NoAudioStream(String),
    #[error("stream fallback error: {0}")]
    Fallback(String),
}

#[derive(Debug, Error)]
pub enum AudioError {
    #[error("audio device error: {0}")]
    Device(String),
    #[error("stream open error: {0}")]
    Stream(String),
    #[error("audio decode error: {0}")]
    Decode(String),
    #[error("seek failed: {0}")]
    Seek(String),
}

#[derive(Debug, Error)]
pub enum LyricsError {
    #[error("lyrics request failed: {0}")]
    Request(String),
}

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),
    #[error("filesystem error: {0}")]
    Io(#[from] std::io::Error),
}
