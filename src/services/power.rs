/// Trims the current process working set on Windows to release unused physical pages.
pub fn trim_working_set() {
    #[cfg(windows)]
    unsafe {
        let process = windows_sys::Win32::System::Threading::GetCurrentProcess();
        windows_sys::Win32::System::ProcessStatus::K32EmptyWorkingSet(process);
    }
}

/// Keeps Windows audio playback alive during Modern Standby / sleep without forcing the display on.
pub struct PlaybackPowerGuard {
    active: bool,
    #[cfg(windows)]
    inner: WindowsPowerState,
}

#[cfg(windows)]
struct WindowsPowerState {
    request_handle: Option<windows_sys::Win32::Foundation::HANDLE>,
    held_execution: bool,
    held_system: bool,
    held_away_mode: bool,
}

#[cfg(windows)]
// `HANDLE` is only used by `PowerSetRequest` / `PowerClearRequest` / `CloseHandle` on the audio thread
// and is thread-safe per Windows Power Management API.
unsafe impl Send for WindowsPowerState {}

#[cfg(windows)]
impl WindowsPowerState {
    fn new() -> Self {
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::System::Power::PowerCreateRequest;
        use windows_sys::Win32::System::Threading::{
            POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT, REASON_CONTEXT_0,
        };

        const POWER_REQUEST_CONTEXT_VERSION: u32 = 0;

        let mut reason_utf16: Vec<u16> = "Echo background audio playback\0".encode_utf16().collect();
        let ctx = REASON_CONTEXT {
            Version: POWER_REQUEST_CONTEXT_VERSION,
            Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
            Reason: REASON_CONTEXT_0 {
                SimpleReasonString: reason_utf16.as_mut_ptr(),
            },
        };
        let raw_handle = unsafe { PowerCreateRequest(&ctx) };
        let request_handle =
            (!raw_handle.is_null() && raw_handle != INVALID_HANDLE_VALUE).then_some(raw_handle);
        if request_handle.is_none() {
            tracing::debug!("PowerCreateRequest unavailable; relying on SetThreadExecutionState");
        }
        Self {
            request_handle,
            held_execution: false,
            held_system: false,
            held_away_mode: false,
        }
    }

    fn acquire(&mut self) {
        use windows_sys::Win32::System::Power::{
            ES_AWAYMODE_REQUIRED, ES_CONTINUOUS, ES_SYSTEM_REQUIRED, PowerRequestAwayModeRequired,
            PowerRequestExecutionRequired, PowerRequestSystemRequired, PowerSetRequest,
            SetThreadExecutionState,
        };

        if let Some(handle) = self.request_handle {
            if !self.held_execution
                && unsafe { PowerSetRequest(handle, PowerRequestExecutionRequired) } != 0
            {
                self.held_execution = true;
            }
            if !self.held_system
                && unsafe { PowerSetRequest(handle, PowerRequestSystemRequired) } != 0
            {
                self.held_system = true;
            }
            // Away mode fails with ERROR_NOT_SUPPORTED on Modern Standby (S0ix) systems, which is expected.
            if !self.held_away_mode
                && unsafe { PowerSetRequest(handle, PowerRequestAwayModeRequired) } != 0
            {
                self.held_away_mode = true;
            }
        }

        let prev = unsafe {
            SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_AWAYMODE_REQUIRED)
        };
        if prev == 0 {
            unsafe {
                SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED);
            }
        }
    }

    fn release(&mut self) {
        use windows_sys::Win32::System::Power::{
            ES_CONTINUOUS, PowerClearRequest, PowerRequestAwayModeRequired,
            PowerRequestExecutionRequired, PowerRequestSystemRequired, SetThreadExecutionState,
        };

        if let Some(handle) = self.request_handle {
            if self.held_away_mode {
                unsafe { PowerClearRequest(handle, PowerRequestAwayModeRequired) };
                self.held_away_mode = false;
            }
            if self.held_system {
                unsafe { PowerClearRequest(handle, PowerRequestSystemRequired) };
                self.held_system = false;
            }
            if self.held_execution {
                unsafe { PowerClearRequest(handle, PowerRequestExecutionRequired) };
                self.held_execution = false;
            }
        }

        unsafe {
            SetThreadExecutionState(ES_CONTINUOUS);
        }
    }
}

#[cfg(windows)]
impl Drop for WindowsPowerState {
    fn drop(&mut self) {
        self.release();
        if let Some(handle) = self.request_handle.take() {
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(handle);
            }
        }
    }
}

impl PlaybackPowerGuard {
    pub fn new() -> Self {
        Self {
            active: false,
            #[cfg(windows)]
            inner: WindowsPowerState::new(),
        }
    }

    #[cfg(test)]
    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn set_playing(&mut self, playing: bool) {
        if self.active == playing {
            return;
        }
        self.active = playing;
        #[cfg(windows)]
        {
            if playing {
                self.inner.acquire();
            } else {
                self.inner.release();
            }
        }
        tracing::debug!("background playback power guard active={playing}");
    }
}

impl Default for PlaybackPowerGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for PlaybackPowerGuard {
    fn drop(&mut self) {
        self.set_playing(false);
    }
}

#[cfg(test)]
mod tests {
    use super::PlaybackPowerGuard;

    #[test]
    fn power_guard_transitions_cleanly() {
        let mut guard = PlaybackPowerGuard::new();
        assert!(!guard.is_active());
        guard.set_playing(false);
        assert!(!guard.is_active());
        guard.set_playing(true);
        assert!(guard.is_active());
        guard.set_playing(true);
        assert!(guard.is_active());
        guard.set_playing(false);
        assert!(!guard.is_active());
    }
}
