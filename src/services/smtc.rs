use std::time::Duration;

use souvlaki::{
    MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig,
};
use tokio::sync::mpsc::UnboundedSender;

use crate::models::Track;

#[derive(Clone, Debug)]
pub enum SmtcAction {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
    Stop,
    SeekTo(Duration),
}

pub struct WindowsSmtc {
    controls: MediaControls,
    #[cfg(windows)]
    _hidden_hwnd: isize,
}

impl WindowsSmtc {
    pub fn new(action_tx: UnboundedSender<SmtcAction>) -> Option<Self> {
        #[cfg(windows)]
        let (hwnd_opt, hidden_hwnd) = {
            let hwnd = create_message_window()?;
            (Some(hwnd as *mut std::ffi::c_void), hwnd)
        };
        #[cfg(not(windows))]
        let hwnd_opt: Option<*mut std::ffi::c_void> = None;

        let config = PlatformConfig {
            dbus_name: "echo_player",
            display_name: "Echo",
            hwnd: hwnd_opt,
        };

        let mut controls = MediaControls::new(config).ok()?;
        controls
            .attach(move |event| {
                let action = match event {
                    MediaControlEvent::Play => Some(SmtcAction::Play),
                    MediaControlEvent::Pause => Some(SmtcAction::Pause),
                    MediaControlEvent::Toggle => Some(SmtcAction::Toggle),
                    MediaControlEvent::Next => Some(SmtcAction::Next),
                    MediaControlEvent::Previous => Some(SmtcAction::Previous),
                    MediaControlEvent::Stop => Some(SmtcAction::Stop),
                    MediaControlEvent::SetPosition(pos) => Some(SmtcAction::SeekTo(pos.0)),
                    _ => None,
                };
                if let Some(act) = action {
                    let _ = action_tx.send(act);
                }
            })
            .ok()?;

        Some(Self {
            controls,
            #[cfg(windows)]
            _hidden_hwnd: hidden_hwnd,
        })
    }

    pub fn update_metadata(&mut self, track: &Track) {
        let duration = (track.duration_secs > 0).then(|| Duration::from_secs(u64::from(track.duration_secs)));
        let _ = self.controls.set_metadata(MediaMetadata {
            title: Some(&track.title),
            artist: Some(&track.artist),
            album: track.album.as_deref(),
            cover_url: track.thumbnail_url.as_deref(),
            duration,
        });
    }

    pub fn update_playback(&mut self, is_playing: bool, position_ms: Option<u64>) {
        let progress = position_ms.map(|ms| MediaPosition(Duration::from_millis(ms)));
        let playback = if is_playing {
            MediaPlayback::Playing { progress }
        } else {
            MediaPlayback::Paused { progress }
        };
        let _ = self.controls.set_playback(playback);
    }

    pub fn set_stopped(&mut self) {
        let _ = self.controls.set_playback(MediaPlayback::Stopped);
    }
}

#[cfg(windows)]
impl Drop for WindowsSmtc {
    fn drop(&mut self) {
        if self._hidden_hwnd != 0 {
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(
                    self._hidden_hwnd as windows_sys::Win32::Foundation::HWND,
                );
            }
        }
    }
}

#[cfg(windows)]
fn create_message_window() -> Option<isize> {
    use std::ptr;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, HWND_MESSAGE};

    // Use the standard STATIC class on a message-only window so SMTC has a valid HWND without GPUI coupling.
    let class_name: Vec<u16> = "STATIC\0".encode_utf16().collect();
    let window_name: Vec<u16> = "EchoSmtc\0".encode_utf16().collect();
    unsafe {
        let hinstance = GetModuleHandleW(ptr::null());
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            window_name.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            ptr::null_mut(),
            hinstance,
            ptr::null(),
        );
        if hwnd.is_null() {
            None
        } else {
            Some(hwnd as isize)
        }
    }
}
