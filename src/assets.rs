use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};

pub struct EchoAssets;

const ASSETS: &[(&str, &[u8])] = &[
    ("backdrop.png", include_bytes!("../assets/backdrop.png")),
    ("logo.png", include_bytes!("../assets/logo.png")),
    ("icons/home.svg", include_bytes!("../assets/icons/home.svg")),
    (
        "icons/discover.svg",
        include_bytes!("../assets/icons/discover.svg"),
    ),
    (
        "icons/saved.svg",
        include_bytes!("../assets/icons/saved.svg"),
    ),
    (
        "icons/search.svg",
        include_bytes!("../assets/icons/search.svg"),
    ),
    ("icons/play.svg", include_bytes!("../assets/icons/play.svg")),
    (
        "icons/pause.svg",
        include_bytes!("../assets/icons/pause.svg"),
    ),
    (
        "icons/skip-next.svg",
        include_bytes!("../assets/icons/skip-next.svg"),
    ),
    (
        "icons/skip-prev.svg",
        include_bytes!("../assets/icons/skip-prev.svg"),
    ),
    (
        "icons/chevron-left.svg",
        include_bytes!("../assets/icons/chevron-left.svg"),
    ),
    (
        "icons/chevron-right.svg",
        include_bytes!("../assets/icons/chevron-right.svg"),
    ),
    (
        "icons/volume.svg",
        include_bytes!("../assets/icons/volume.svg"),
    ),
    (
        "icons/settings.svg",
        include_bytes!("../assets/icons/settings.svg"),
    ),
    ("icons/more.svg", include_bytes!("../assets/icons/more.svg")),
    ("icons/save.svg", include_bytes!("../assets/icons/save.svg")),
    (
        "icons/save-filled.svg",
        include_bytes!("../assets/icons/save-filled.svg"),
    ),
    (
        "icons/shuffle.svg",
        include_bytes!("../assets/icons/shuffle.svg"),
    ),
    (
        "icons/repeat.svg",
        include_bytes!("../assets/icons/repeat.svg"),
    ),
    (
        "icons/repeat-one.svg",
        include_bytes!("../assets/icons/repeat-one.svg"),
    ),
    (
        "icons/fullscreen.svg",
        include_bytes!("../assets/icons/fullscreen.svg"),
    ),
    (
        "icons/fullscreen-exit.svg",
        include_bytes!("../assets/icons/fullscreen-exit.svg"),
    ),
    (
        "icons/check.svg",
        include_bytes!("../assets/icons/check.svg"),
    ),
    (
        "icons/lyrics.svg",
        include_bytes!("../assets/icons/lyrics.svg"),
    ),
    (
        "icons/music-note.svg",
        include_bytes!("../assets/icons/music-note.svg"),
    ),
    (
        "icons/mic.svg",
        include_bytes!("../assets/icons/mic.svg"),
    ),
    (
        "icons/queue-add.svg",
        include_bytes!("../assets/icons/queue-add.svg"),
    ),
    (
        "icons/chevron-up.svg",
        include_bytes!("../assets/icons/chevron-up.svg"),
    ),
    (
        "icons/copyright.svg",
        include_bytes!("../assets/icons/copyright.svg"),
    ),
    (
        "icons/trash.svg",
        include_bytes!("../assets/icons/trash.svg"),
    ),
];

impl AssetSource for EchoAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(ASSETS
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(ASSETS
            .iter()
            .filter(|(name, _)| name.starts_with(path))
            .map(|(name, _)| SharedString::from(*name))
            .collect())
    }
}
