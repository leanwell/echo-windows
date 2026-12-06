#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod actions;
mod assets;
mod error;
mod models;
mod services;
mod state;
mod ui;

use std::sync::Arc;

use gpui::{
    App, AppContext, Application, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size,
};
use tokio::runtime::Builder as RuntimeBuilder;
use tokio::sync::mpsc;
use tracing_subscriber::EnvFilter;

use crate::actions::register_keybindings;
use crate::assets::EchoAssets;
use crate::services::audio::AudioHandle;
use crate::services::lyrics::LyricsService;
use crate::services::motion_art::MotionArtService;
use crate::services::stem_separator::StemSeparatorService;
use crate::services::storage::{ImageCache, LocalStore, app_cache_dir};
use crate::services::ytm::YouTubeMusicService;
use crate::state::{EchoState, Services};
use crate::ui::root::EchoApp;

fn main() {
    let _instance_mutex = create_instance_mutex();

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("echo=info,warn")),
        )
        .init();

    let runtime = Arc::new(
        RuntimeBuilder::new_multi_thread()
            .worker_threads(4)
            .thread_name("echo-async")
            .enable_all()
            .build()
            .expect("create tokio runtime"),
    );
    // Isolate audio chunk streaming from search/thumbnail I/O so playback never stutters.
    let audio_runtime = Arc::new(
        RuntimeBuilder::new_multi_thread()
            .worker_threads(2)
            .thread_name("echo-audio-io")
            .enable_all()
            .build()
            .expect("create audio tokio runtime"),
    );

    let store = Arc::new(
        LocalStore::open_default()
            .or_else(|_| LocalStore::open_in_memory())
            .expect("initialize sqlite storage"),
    );

    let cache_dir = app_cache_dir();
    let _ = std::fs::create_dir_all(&cache_dir);
    crate::services::smtc::register_windows_app_identity(&cache_dir);

    std::thread::Builder::new()
        .name("echo-temp-sweep".to_string())
        .spawn(crate::services::temp::sweep_on_startup)
        .ok();

    let ytm = Arc::new(
        YouTubeMusicService::new(Some(&cache_dir))
            .expect("initialize YouTube Music InnerTube client"),
    );
    let lyrics = Arc::new(LyricsService::new(store.clone(), ytm.clone()));
    let motion_art = Arc::new(MotionArtService::new(store.clone()));
    let stem_separator = Arc::new(StemSeparatorService::new());
    let images = Arc::new(ImageCache::new());

    let (audio_tx, audio_rx) = mpsc::unbounded_channel();
    let audio = AudioHandle::spawn(audio_runtime, audio_tx);

    let (smtc_tx, smtc_rx) = mpsc::unbounded_channel();

    let services = Services {
        runtime,
        ytm,
        lyrics,
        motion_art,
        stem_separator,
        store,
        images,
        audio,
        smtc_tx,
        smtc: None,
        taskbar: None,
    };

    Application::new()
        .with_assets(EchoAssets)
        .run(move |cx: &mut App| {
            register_keybindings(cx);

            cx.on_window_closed(|cx| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            let state_entity = cx.new(|cx| EchoState::new(services, audio_rx, smtc_rx, cx));

            let bounds = Bounds::centered(None, size(px(1440.0), px(900.0)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(460.0), px(540.0))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Echo".into()),
                    appears_transparent: false,
                    ..Default::default()
                }),
                is_resizable: true,
                is_minimizable: true,
                focus: true,
                show: true,
                ..Default::default()
            };

            if let Err(err) = cx.open_window(options, |window, cx| {
                cx.new(|cx| EchoApp::new(state_entity, window, cx))
            }) {
                tracing::error!("failed to open Echo window: {err}");
            }
            cx.activate(true);
        });
}

#[cfg(windows)]
struct InstanceMutexGuard(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for InstanceMutexGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(self.0);
            }
        }
    }
}

#[cfg(windows)]
fn create_instance_mutex() -> Option<InstanceMutexGuard> {
    let name: Vec<u16> = "EchoMusicPlayerMutex\0".encode_utf16().collect();
    let handle = unsafe {
        windows_sys::Win32::System::Threading::CreateMutexW(
            std::ptr::null(),
            0,
            name.as_ptr(),
        )
    };
    if handle.is_null() {
        None
    } else {
        Some(InstanceMutexGuard(handle))
    }
}

#[cfg(not(windows))]
fn create_instance_mutex() -> Option<()> {
    None
}
