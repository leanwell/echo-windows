#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TaskbarGlyph {
    Previous,
    Play,
    Pause,
    Next,
}

const ICON_SIZE: usize = 24;

/// Rasterizes a centered monochrome 24x24 BGRA glyph with soft anti-aliasing and subtle dark halo
/// so taskbar thumbnail buttons stay crisp on both light and dark Windows 11 themes.
pub(crate) fn rasterize_glyph_bgra(glyph: TaskbarGlyph) -> Vec<u8> {
    let mut bgra = vec![0u8; ICON_SIZE * ICON_SIZE * 4];
    for y in 0..ICON_SIZE {
        for x in 0..ICON_SIZE {
            let fx = (x as f32 + 0.5) / ICON_SIZE as f32;
            let fy = (y as f32 + 0.5) / ICON_SIZE as f32;
            let cov = glyph_coverage(glyph, fx, fy);
            let halo_cov = halo_coverage(glyph, fx, fy);

            let fg_a = cov;
            let bg_a = (halo_cov * 0.42) * (1.0 - fg_a);
            let out_a = (fg_a + bg_a).clamp(0.0, 1.0);
            let idx = (y * ICON_SIZE + x) * 4;
            if out_a > 0.002 {
                // Pre-multiplied BGRA: pure white foreground (#F5F5F7) + dark halo (#101018).
                let r = fg_a * 245.0 + bg_a * 16.0;
                let g = fg_a * 245.0 + bg_a * 16.0;
                let b = fg_a * 247.0 + bg_a * 24.0;
                bgra[idx] = b.round().clamp(0.0, 255.0) as u8;
                bgra[idx + 1] = g.round().clamp(0.0, 255.0) as u8;
                bgra[idx + 2] = r.round().clamp(0.0, 255.0) as u8;
                bgra[idx + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    bgra
}

fn halo_coverage(glyph: TaskbarGlyph, x: f32, y: f32) -> f32 {
    let d = 1.15 / ICON_SIZE as f32;
    let offsets = [(-d, 0.0), (d, 0.0), (0.0, -d), (0.0, d)];
    let mut max_cov = 0.0f32;
    for (ox, oy) in offsets {
        max_cov = max_cov.max(glyph_coverage(glyph, x + ox, y + oy));
    }
    max_cov
}

fn glyph_coverage(glyph: TaskbarGlyph, x: f32, y: f32) -> f32 {
    const AA: f32 = 1.25 / ICON_SIZE as f32;
    let dist = match glyph {
        TaskbarGlyph::Play => sd_triangle(x, y, (0.31, 0.22), (0.76, 0.50), (0.31, 0.78)),
        TaskbarGlyph::Pause => {
            let left_bar = sd_box(x - 0.36, y - 0.50, 0.085, 0.27);
            let right_bar = sd_box(x - 0.64, y - 0.50, 0.085, 0.27);
            left_bar.min(right_bar)
        }
        TaskbarGlyph::Previous => {
            let bar = sd_box(x - 0.25, y - 0.50, 0.055, 0.26);
            let tri = sd_triangle(x, y, (0.73, 0.24), (0.73, 0.76), (0.33, 0.50));
            bar.min(tri)
        }
        TaskbarGlyph::Next => {
            let tri = sd_triangle(x, y, (0.27, 0.24), (0.67, 0.50), (0.27, 0.76));
            let bar = sd_box(x - 0.75, y - 0.50, 0.055, 0.26);
            tri.min(bar)
        }
    };
    (0.5 - dist / AA).clamp(0.0, 1.0)
}

fn sd_box(px: f32, py: f32, bx: f32, by: f32) -> f32 {
    let dx = px.abs() - bx;
    let dy = py.abs() - by;
    let out = (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt();
    out + dx.max(dy).min(0.0)
}

fn sd_triangle(px: f32, py: f32, p0: (f32, f32), p1: (f32, f32), p2: (f32, f32)) -> f32 {
    let e0 = (p1.0 - p0.0, p1.1 - p0.1);
    let e1 = (p2.0 - p1.0, p2.1 - p1.1);
    let e2 = (p0.0 - p2.0, p0.1 - p2.1);

    let v0 = (px - p0.0, py - p0.1);
    let v1 = (px - p1.0, py - p1.1);
    let v2 = (px - p2.0, py - p2.1);

    let pq0 = sub2(v0, mul2(e0, (dot2(v0, e0) / dot2(e0, e0)).clamp(0.0, 1.0)));
    let pq1 = sub2(v1, mul2(e1, (dot2(v1, e1) / dot2(e1, e1)).clamp(0.0, 1.0)));
    let pq2 = sub2(v2, mul2(e2, (dot2(v2, e2) / dot2(e2, e2)).clamp(0.0, 1.0)));

    let s = (e0.0 * e2.1 - e0.1 * e2.0).signum();
    let d0 = (dot2(pq0, pq0), s * (v0.0 * e0.1 - v0.1 * e0.0));
    let d1 = (dot2(pq1, pq1), s * (v1.0 * e1.1 - v1.1 * e1.0));
    let d2 = (dot2(pq2, pq2), s * (v2.0 * e2.1 - v2.1 * e2.0));
    let d_min = d0.0.min(d1.0).min(d2.0);
    let s_min = d0.1.min(d1.1).min(d2.1);
    -d_min.sqrt() * s_min.signum()
}

fn dot2(a: (f32, f32), b: (f32, f32)) -> f32 {
    a.0 * b.0 + a.1 * b.1
}

fn sub2(a: (f32, f32), b: (f32, f32)) -> (f32, f32) {
    (a.0 - b.0, a.1 - b.1)
}

fn mul2(a: (f32, f32), s: f32) -> (f32, f32) {
    (a.0 * s, a.1 * s)
}

pub(crate) fn format_taskbar_tooltip(title: Option<&str>, artist: Option<&str>) -> String {
    match (
        title.map(str::trim).filter(|s| !s.is_empty()),
        artist.map(str::trim).filter(|s| !s.is_empty()),
    ) {
        (Some(t), Some(a)) => format!("{t} — {a} • Echo"),
        (Some(t), None) => format!("{t} • Echo"),
        _ => "Echo".to_string(),
    }
}

#[cfg(windows)]
mod platform {
    use std::ffi::c_void;
    use std::mem::{size_of, zeroed};
    use std::ptr;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use tokio::sync::mpsc::UnboundedSender;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, TRUE, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
        DeleteObject,
    };
    use windows_sys::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    use windows_sys::Win32::UI::Shell::{
        DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass, THB_FLAGS, THB_ICON, THB_TOOLTIP,
        THBF_DISABLED, THBF_ENABLED, THBN_CLICKED, THUMBBUTTON, THUMBBUTTONFLAGS, THUMBBUTTONMASK,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateIconIndirect, DestroyIcon, HICON, ICONINFO, RegisterWindowMessageW, WM_COMMAND,
        WM_NCDESTROY,
    };
    use windows_sys::core::{GUID, HRESULT, PCWSTR};

    use super::{ICON_SIZE, TaskbarGlyph, format_taskbar_tooltip, rasterize_glyph_bgra};
    use crate::services::smtc::SmtcAction;

    const SUBCLASS_ID: usize = 0x4543_484F; // "ECHO"
    const BTN_PREV: u32 = 1001;
    const BTN_PLAY_PAUSE: u32 = 1002;
    const BTN_NEXT: u32 = 1003;

    const CLSID_TASKBAR_LIST: GUID = GUID {
        data1: 0x56fd_f344,
        data2: 0xfd6d,
        data3: 0x11d0,
        data4: [0x95, 0x8a, 0x00, 0x60, 0x97, 0xc9, 0xa0, 0x90],
    };

    const IID_ITASKBAR_LIST3: GUID = GUID {
        data1: 0xea1a_fb91,
        data2: 0x9e28,
        data3: 0x4b86,
        data4: [0x90, 0xe9, 0x9e, 0x9f, 0x8a, 0x5e, 0xef, 0xaf],
    };

    #[repr(C)]
    #[allow(non_snake_case)]
    struct ITaskbarList3Vtbl {
        // IUnknown (0..2)
        QueryInterface:
            unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
        AddRef: unsafe extern "system" fn(*mut c_void) -> u32,
        Release: unsafe extern "system" fn(*mut c_void) -> u32,
        // ITaskbarList (3..7)
        HrInit: unsafe extern "system" fn(*mut c_void) -> HRESULT,
        AddTab: unsafe extern "system" fn(*mut c_void, HWND) -> HRESULT,
        DeleteTab: unsafe extern "system" fn(*mut c_void, HWND) -> HRESULT,
        ActivateTab: unsafe extern "system" fn(*mut c_void, HWND) -> HRESULT,
        SetActiveAlt: unsafe extern "system" fn(*mut c_void, HWND) -> HRESULT,
        // ITaskbarList2 (8)
        MarkFullscreenWindow: unsafe extern "system" fn(*mut c_void, HWND, i32) -> HRESULT,
        // ITaskbarList3 (9..20)
        SetProgressValue: unsafe extern "system" fn(*mut c_void, HWND, u64, u64) -> HRESULT,
        SetProgressState: unsafe extern "system" fn(*mut c_void, HWND, i32) -> HRESULT,
        RegisterTab: unsafe extern "system" fn(*mut c_void, HWND, HWND) -> HRESULT,
        UnregisterTab: unsafe extern "system" fn(*mut c_void, HWND) -> HRESULT,
        SetTabOrder: unsafe extern "system" fn(*mut c_void, HWND, HWND) -> HRESULT,
        SetTabActive: unsafe extern "system" fn(*mut c_void, HWND, HWND, u32) -> HRESULT,
        ThumbBarAddButtons:
            unsafe extern "system" fn(*mut c_void, HWND, u32, *const THUMBBUTTON) -> HRESULT,
        ThumbBarUpdateButtons:
            unsafe extern "system" fn(*mut c_void, HWND, u32, *const THUMBBUTTON) -> HRESULT,
        ThumbBarSetImageList: unsafe extern "system" fn(*mut c_void, HWND, *mut c_void) -> HRESULT,
        SetOverlayIcon: unsafe extern "system" fn(*mut c_void, HWND, HICON, PCWSTR) -> HRESULT,
        SetThumbnailTooltip: unsafe extern "system" fn(*mut c_void, HWND, PCWSTR) -> HRESULT,
        SetThumbnailClip: unsafe extern "system" fn(*mut c_void, HWND, *const RECT) -> HRESULT,
    }

    struct TaskbarList3 {
        ptr: *mut *const ITaskbarList3Vtbl,
    }

    impl TaskbarList3 {
        fn create() -> Result<Self, HRESULT> {
            let mut raw: *mut c_void = ptr::null_mut();
            let hr = unsafe {
                CoCreateInstance(
                    &CLSID_TASKBAR_LIST,
                    ptr::null_mut(),
                    CLSCTX_INPROC_SERVER,
                    &IID_ITASKBAR_LIST3,
                    &mut raw,
                )
            };
            if hr < 0 || raw.is_null() {
                Err(hr)
            } else {
                Ok(Self {
                    ptr: raw as *mut *const ITaskbarList3Vtbl,
                })
            }
        }

        fn vtbl(&self) -> &ITaskbarList3Vtbl {
            unsafe { &*(*self.ptr) }
        }

        fn hr_init(&self) -> Result<(), HRESULT> {
            let hr = unsafe { (self.vtbl().HrInit)(self.ptr as *mut c_void) };
            if hr < 0 { Err(hr) } else { Ok(()) }
        }

        fn thumb_bar_add_buttons(&self, hwnd: HWND, buttons: &[THUMBBUTTON]) -> Result<(), HRESULT> {
            let hr = unsafe {
                (self.vtbl().ThumbBarAddButtons)(
                    self.ptr as *mut c_void,
                    hwnd,
                    buttons.len() as u32,
                    buttons.as_ptr(),
                )
            };
            if hr < 0 { Err(hr) } else { Ok(()) }
        }

        fn thumb_bar_update_buttons(
            &self,
            hwnd: HWND,
            buttons: &[THUMBBUTTON],
        ) -> Result<(), HRESULT> {
            let hr = unsafe {
                (self.vtbl().ThumbBarUpdateButtons)(
                    self.ptr as *mut c_void,
                    hwnd,
                    buttons.len() as u32,
                    buttons.as_ptr(),
                )
            };
            if hr < 0 { Err(hr) } else { Ok(()) }
        }

        fn set_thumbnail_tooltip(&self, hwnd: HWND, tip_w: *const u16) -> Result<(), HRESULT> {
            let hr = unsafe { (self.vtbl().SetThumbnailTooltip)(self.ptr as *mut c_void, hwnd, tip_w) };
            if hr < 0 { Err(hr) } else { Ok(()) }
        }
    }

    impl Drop for TaskbarList3 {
        fn drop(&mut self) {
            if !self.ptr.is_null() {
                unsafe {
                    (self.vtbl().Release)(self.ptr as *mut c_void);
                }
                self.ptr = ptr::null_mut();
            }
        }
    }

    struct SubclassContext {
        action_tx: UnboundedSender<SmtcAction>,
        taskbar_created_msg: u32,
        removed: Arc<AtomicBool>,
    }

    pub struct WindowsTaskbar {
        hwnd: HWND,
        taskbar_list: TaskbarList3,
        buttons_added: bool,
        icon_prev: HICON,
        icon_play: HICON,
        icon_pause: HICON,
        icon_next: HICON,
        ctx_ptr: *mut SubclassContext,
        subclass_removed: Arc<AtomicBool>,
        last_has_track: Option<bool>,
        last_is_playing: Option<bool>,
        last_tooltip: Option<String>,
    }

    impl WindowsTaskbar {
        pub fn new(hwnd_raw: isize, action_tx: UnboundedSender<SmtcAction>) -> Option<Self> {
            if hwnd_raw == 0 {
                return None;
            }
            let hwnd = hwnd_raw as HWND;

            let taskbar_list = match TaskbarList3::create() {
                Ok(tbl) => tbl,
                Err(hr) => {
                    tracing::warn!("ITaskbarList3 CoCreateInstance failed: 0x{hr:08x}");
                    return None;
                }
            };
            if let Err(hr) = taskbar_list.hr_init() {
                tracing::warn!("ITaskbarList3 HrInit failed: 0x{hr:08x}");
                return None;
            }

            let icon_prev = create_rgba_icon(TaskbarGlyph::Previous)?;
            let icon_play = match create_rgba_icon(TaskbarGlyph::Play) {
                Some(i) => i,
                None => {
                    unsafe {
                        DestroyIcon(icon_prev);
                    }
                    return None;
                }
            };
            let icon_pause = match create_rgba_icon(TaskbarGlyph::Pause) {
                Some(i) => i,
                None => {
                    unsafe {
                        DestroyIcon(icon_prev);
                        DestroyIcon(icon_play);
                    }
                    return None;
                }
            };
            let icon_next = match create_rgba_icon(TaskbarGlyph::Next) {
                Some(i) => i,
                None => {
                    unsafe {
                        DestroyIcon(icon_prev);
                        DestroyIcon(icon_play);
                        DestroyIcon(icon_pause);
                    }
                    return None;
                }
            };

            let msg_name: Vec<u16> = "TaskbarButtonCreated\0".encode_utf16().collect();
            let taskbar_created_msg = unsafe { RegisterWindowMessageW(msg_name.as_ptr()) };
            let subclass_removed = Arc::new(AtomicBool::new(false));
            let ctx = Box::new(SubclassContext {
                action_tx,
                taskbar_created_msg,
                removed: subclass_removed.clone(),
            });
            let ctx_ptr = Box::into_raw(ctx);

            let subclass_ok = unsafe {
                SetWindowSubclass(
                    hwnd,
                    Some(taskbar_subclass_proc),
                    SUBCLASS_ID,
                    ctx_ptr as usize,
                )
            };
            if subclass_ok == 0 {
                tracing::warn!("SetWindowSubclass failed for taskbar controls");
                unsafe {
                    drop(Box::from_raw(ctx_ptr));
                    DestroyIcon(icon_prev);
                    DestroyIcon(icon_play);
                    DestroyIcon(icon_pause);
                    DestroyIcon(icon_next);
                }
                return None;
            }

            let mut this = Self {
                hwnd,
                taskbar_list,
                buttons_added: false,
                icon_prev,
                icon_play,
                icon_pause,
                icon_next,
                ctx_ptr,
                subclass_removed,
                last_has_track: None,
                last_is_playing: None,
                last_tooltip: None,
            };
            this.ensure_buttons_added(false, false);
            Some(this)
        }

        pub fn recreate_buttons(&mut self, has_track: bool, is_playing: bool) {
            self.buttons_added = false;
            self.last_has_track = None;
            self.last_is_playing = None;
            self.ensure_buttons_added(has_track, is_playing);
        }

        pub fn update(
            &mut self,
            has_track: bool,
            is_playing: bool,
            title: Option<&str>,
            artist: Option<&str>,
        ) {
            self.ensure_buttons_added(has_track, is_playing);
            if self.buttons_added
                && (self.last_has_track != Some(has_track)
                    || self.last_is_playing != Some(is_playing))
            {
                let buttons = self.build_buttons(has_track, is_playing);
                if let Err(hr) = self.taskbar_list.thumb_bar_update_buttons(self.hwnd, &buttons) {
                    tracing::debug!("ThumbBarUpdateButtons skipped: 0x{hr:08x}");
                } else {
                    self.last_has_track = Some(has_track);
                    self.last_is_playing = Some(is_playing);
                }
            }

            let tooltip = format_taskbar_tooltip(title, artist);
            if self.last_tooltip.as_deref() != Some(tooltip.as_str()) {
                let mut wide: Vec<u16> = tooltip.encode_utf16().collect();
                wide.push(0);
                if self
                    .taskbar_list
                    .set_thumbnail_tooltip(self.hwnd, wide.as_ptr())
                    .is_ok()
                {
                    self.last_tooltip = Some(tooltip);
                }
            }
        }

        fn ensure_buttons_added(&mut self, has_track: bool, is_playing: bool) {
            if self.buttons_added {
                return;
            }
            let buttons = self.build_buttons(has_track, is_playing);
            if self
                .taskbar_list
                .thumb_bar_add_buttons(self.hwnd, &buttons)
                .is_ok()
            {
                self.buttons_added = true;
                self.last_has_track = Some(has_track);
                self.last_is_playing = Some(is_playing);
            }
        }

        fn build_buttons(&self, has_track: bool, is_playing: bool) -> [THUMBBUTTON; 3] {
            let flags = if has_track {
                THBF_ENABLED
            } else {
                THBF_DISABLED
            };
            let mask = THB_ICON | THB_TOOLTIP | THB_FLAGS;
            let (play_icon, play_tip) = if is_playing {
                (self.icon_pause, "Pause")
            } else {
                (self.icon_play, "Play")
            };

            [
                make_thumb_button(BTN_PREV, self.icon_prev, "Previous", mask, flags),
                make_thumb_button(BTN_PLAY_PAUSE, play_icon, play_tip, mask, flags),
                make_thumb_button(BTN_NEXT, self.icon_next, "Next", mask, flags),
            ]
        }
    }

    impl Drop for WindowsTaskbar {
        fn drop(&mut self) {
            if !self.subclass_removed.swap(true, Ordering::Relaxed) {
                unsafe {
                    RemoveWindowSubclass(self.hwnd, Some(taskbar_subclass_proc), SUBCLASS_ID);
                }
            }
            if !self.ctx_ptr.is_null() {
                unsafe {
                    drop(Box::from_raw(self.ctx_ptr));
                }
                self.ctx_ptr = ptr::null_mut();
            }
            unsafe {
                DestroyIcon(self.icon_prev);
                DestroyIcon(self.icon_play);
                DestroyIcon(self.icon_pause);
                DestroyIcon(self.icon_next);
            }
        }
    }

    fn make_thumb_button(
        id: u32,
        icon: HICON,
        tooltip: &str,
        mask: THUMBBUTTONMASK,
        flags: THUMBBUTTONFLAGS,
    ) -> THUMBBUTTON {
        let mut sz_tip = [0u16; 260];
        for (i, unit) in tooltip.encode_utf16().take(sz_tip.len() - 1).enumerate() {
            sz_tip[i] = unit;
        }
        THUMBBUTTON {
            dwMask: mask,
            iId: id,
            iBitmap: 0,
            hIcon: icon,
            szTip: sz_tip,
            dwFlags: flags,
        }
    }

    unsafe extern "system" fn taskbar_subclass_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _uid_subclass: usize,
        dw_ref_data: usize,
    ) -> LRESULT {
        let ctx_ptr = dw_ref_data as *const SubclassContext;
        if !ctx_ptr.is_null() {
            let ctx = unsafe { &*ctx_ptr };
            if msg == WM_COMMAND {
                let hiword = ((wparam >> 16) & 0xFFFF) as u32;
                let loword = (wparam & 0xFFFF) as u32;
                if hiword == THBN_CLICKED {
                    let action = match loword {
                        BTN_PREV => Some(SmtcAction::Previous),
                        BTN_PLAY_PAUSE => Some(SmtcAction::Toggle),
                        BTN_NEXT => Some(SmtcAction::Next),
                        _ => None,
                    };
                    if let Some(act) = action {
                        let _ = ctx.action_tx.send(act);
                        return 0;
                    }
                }
            } else if ctx.taskbar_created_msg != 0 && msg == ctx.taskbar_created_msg {
                let _ = ctx.action_tx.send(SmtcAction::TaskbarCreated);
            } else if msg == WM_NCDESTROY && !ctx.removed.swap(true, Ordering::Relaxed) {
                unsafe {
                    RemoveWindowSubclass(hwnd, Some(taskbar_subclass_proc), SUBCLASS_ID);
                }
            }
        }
        unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
    }

    fn create_rgba_icon(glyph: TaskbarGlyph) -> Option<HICON> {
        let pixels = rasterize_glyph_bgra(glyph);
        let mut bmi: BITMAPINFO = unsafe { zeroed() };
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: ICON_SIZE as i32,
            biHeight: -(ICON_SIZE as i32), // top-down DIB
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..unsafe { zeroed() }
        };

        let mut bits_ptr: *mut c_void = ptr::null_mut();
        let hbm_color = unsafe {
            CreateDIBSection(
                ptr::null_mut(),
                &bmi,
                DIB_RGB_COLORS,
                &mut bits_ptr,
                ptr::null_mut(),
                0,
            )
        };
        if hbm_color.is_null() || bits_ptr.is_null() {
            if !hbm_color.is_null() {
                unsafe {
                    DeleteObject(hbm_color);
                }
            }
            return None;
        }

        unsafe {
            ptr::copy_nonoverlapping(pixels.as_ptr(), bits_ptr as *mut u8, pixels.len());
        }

        let hbm_mask =
            unsafe { CreateBitmap(ICON_SIZE as i32, ICON_SIZE as i32, 1, 1, ptr::null()) };
        let icon_info = ICONINFO {
            fIcon: TRUE,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let hicon = unsafe { CreateIconIndirect(&icon_info) };
        unsafe {
            DeleteObject(hbm_color);
            if !hbm_mask.is_null() {
                DeleteObject(hbm_mask);
            }
        }
        (!hicon.is_null()).then_some(hicon)
    }
}

#[cfg(not(windows))]
mod platform {
    use tokio::sync::mpsc::UnboundedSender;

    use crate::services::smtc::SmtcAction;

    pub struct WindowsTaskbar;

    impl WindowsTaskbar {
        pub fn new(_hwnd_raw: isize, _action_tx: UnboundedSender<SmtcAction>) -> Option<Self> {
            None
        }

        pub fn recreate_buttons(&mut self, _has_track: bool, _is_playing: bool) {}

        pub fn update(
            &mut self,
            _has_track: bool,
            _is_playing: bool,
            _title: Option<&str>,
            _artist: Option<&str>,
        ) {
        }
    }
}

pub use platform::WindowsTaskbar;

#[cfg(test)]
mod tests {
    use super::{ICON_SIZE, TaskbarGlyph, format_taskbar_tooltip, rasterize_glyph_bgra};

    #[test]
    fn taskbar_glyph_rasterizer_produces_visible_centered_pixels() {
        for glyph in [
            TaskbarGlyph::Previous,
            TaskbarGlyph::Play,
            TaskbarGlyph::Pause,
            TaskbarGlyph::Next,
        ] {
            let buf = rasterize_glyph_bgra(glyph);
            assert_eq!(buf.len(), ICON_SIZE * ICON_SIZE * 4);
            let opaque_count = buf.chunks_exact(4).filter(|px| px[3] > 200).count();
            assert!(
                opaque_count >= 25,
                "expected crisp opaque glyph pixels for {glyph:?}, got {opaque_count}"
            );
            // Outer corners should remain transparent.
            assert_eq!(buf[3], 0);
        }
    }

    #[test]
    fn taskbar_tooltip_formats_cleanly() {
        assert_eq!(format_taskbar_tooltip(None, None), "Echo");
        assert_eq!(
            format_taskbar_tooltip(Some("Midnight City"), Some("M83")),
            "Midnight City — M83 • Echo"
        );
        assert_eq!(
            format_taskbar_tooltip(Some("Intro"), Some("  ")),
            "Intro • Echo"
        );
    }
}
