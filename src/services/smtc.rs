use std::path::Path;
use std::time::Duration;

use souvlaki::{
    MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig,
};
use tokio::sync::mpsc::UnboundedSender;

use crate::models::Track;

#[cfg(windows)]
const APP_USER_MODEL_ID: &str = "Echo.MusicPlayer";

/// Registers an explicit Windows AppUserModelID (`Echo.MusicPlayer`) with display name & icon under HKCU
/// so Windows 11 Quick Settings / SMTC displays "Echo" instead of "Unknown app".
pub fn register_windows_app_identity(cache_dir: &Path) {
    #[cfg(windows)]
    {
        use std::ptr;
        use windows_sys::Win32::System::Registry::{
            HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_SZ, RegCloseKey, RegCreateKeyExW,
            RegSetValueExW,
        };
        use windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;

        fn to_wide_z(s: &str) -> Vec<u16> {
            let mut v: Vec<u16> = s.encode_utf16().collect();
            v.push(0);
            v
        }

        fn set_reg_sz(hkey: HKEY, name: &str, value: &str) {
            let name_w = to_wide_z(name);
            let val_w = to_wide_z(value);
            let byte_len = (val_w.len() * std::mem::size_of::<u16>()) as u32;
            unsafe {
                RegSetValueExW(
                    hkey,
                    name_w.as_ptr(),
                    0,
                    REG_SZ,
                    val_w.as_ptr() as *const u8,
                    byte_len,
                );
            }
        }

        let icon_path = cache_dir.join("echo-app-icon.png");
        if !icon_path.exists() {
            let _ = std::fs::write(&icon_path, include_bytes!("../../assets/app-icon.png"));
        }

        let subkey = to_wide_z(&format!("Software\\Classes\\AppUserModelId\\{APP_USER_MODEL_ID}"));
        let mut hkey: HKEY = ptr::null_mut();
        let err = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                0,
                ptr::null(),
                0,
                KEY_WRITE,
                ptr::null(),
                &mut hkey,
                ptr::null_mut(),
            )
        };
        if err == 0 && !hkey.is_null() {
            set_reg_sz(hkey, "DisplayName", "Echo");
            if icon_path.exists() {
                set_reg_sz(hkey, "IconUri", &icon_path.to_string_lossy());
            }
            set_reg_sz(hkey, "IconBackgroundColor", "0");
            unsafe {
                RegCloseKey(hkey);
            }
        }

        let aumid_w = to_wide_z(APP_USER_MODEL_ID);
        let hr = unsafe { SetCurrentProcessExplicitAppUserModelID(aumid_w.as_ptr()) };
        if hr < 0 {
            tracing::warn!("SetCurrentProcessExplicitAppUserModelID failed: 0x{hr:08x}");
        }
    }
    #[cfg(not(windows))]
    {
        let _ = cache_dir;
    }
}

#[derive(Clone, Debug)]
pub enum SmtcAction {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
    Stop,
    SeekTo(Duration),
    TaskbarCreated,
}

pub struct WindowsSmtc {
    controls: MediaControls,
    #[cfg(windows)]
    _hidden_hwnd: isize,
}

impl WindowsSmtc {
    pub fn attach_to_hwnd(hwnd: isize, action_tx: UnboundedSender<SmtcAction>) -> Option<Self> {
        if hwnd == 0 {
            return Self::new(action_tx);
        }
        Self::init_with_hwnd(Some(hwnd as *mut std::ffi::c_void), 0, action_tx)
    }

    pub fn new(action_tx: UnboundedSender<SmtcAction>) -> Option<Self> {
        #[cfg(windows)]
        let (hwnd_opt, hidden_hwnd) = {
            let hwnd = create_message_window()?;
            (Some(hwnd as *mut std::ffi::c_void), hwnd)
        };
        #[cfg(not(windows))]
        let (hwnd_opt, hidden_hwnd): (Option<*mut std::ffi::c_void>, isize) = (None, 0);

        let _ = hidden_hwnd;
        Self::init_with_hwnd(hwnd_opt, hidden_hwnd, action_tx)
    }

    fn init_with_hwnd(
        hwnd_opt: Option<*mut std::ffi::c_void>,
        hidden_hwnd: isize,
        action_tx: UnboundedSender<SmtcAction>,
    ) -> Option<Self> {
        let config = PlatformConfig {
            dbus_name: "echo_player",
            display_name: "Echo",
            hwnd: hwnd_opt,
        };

        let mut controls = match MediaControls::new(config) {
            Ok(c) => c,
            Err(err) => {
                tracing::warn!("failed to initialize Windows SMTC controls: {err}");
                #[cfg(windows)]
                if hidden_hwnd != 0 {
                    unsafe {
                        windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(
                            hidden_hwnd as windows_sys::Win32::Foundation::HWND,
                        );
                    }
                }
                return None;
            }
        };

        if let Err(err) = controls.attach(move |event| {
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
        }) {
            tracing::warn!("failed to attach Windows SMTC event handler: {err}");
            #[cfg(windows)]
            if hidden_hwnd != 0 {
                unsafe {
                    windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(
                        hidden_hwnd as windows_sys::Win32::Foundation::HWND,
                    );
                }
            }
            return None;
        }

        Some(Self {
            controls,
            #[cfg(windows)]
            _hidden_hwnd: hidden_hwnd,
        })
    }

    pub fn update_metadata(&mut self, track: &Track, local_cover_path: Option<&Path>) {
        let duration =
            (track.duration_secs > 0).then(|| Duration::from_secs(u64::from(track.duration_secs)));
        let local_cover_uri = local_cover_path
            .filter(|p| p.exists())
            .map(|p| format!("file://{}", p.display()));
        let cover_url = local_cover_uri
            .as_deref()
            .or(track.thumbnail_url.as_deref());
        let _ = self.controls.set_metadata(MediaMetadata {
            title: Some(&track.title),
            artist: Some(&track.artist),
            album: track.album.as_deref(),
            cover_url,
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
