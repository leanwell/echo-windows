use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Animation, AnimationExt as _, AnyElement, App, Bounds, ContentMask, Corners, Entity,
    FontWeight, InteractiveElement, IntoElement, MouseButton, ObjectFit, ParentElement, Pixels,
    RenderImage, Rgba, ScrollHandle, SharedString, StatefulInteractiveElement, Styled,
    StyledImage as _, TextRun, Window, canvas, div, font, hsla, img, point, px, relative, rgba,
    size, svg,
};

use crate::models::{
    ExpandedTab, KaraokeMethod, KaraokeRuntimeStatus, LoadState, LyricLine,
    LyricWord, LyricsAlign, LyricsData, LyricsSettings, LyricsSource, LyricsSourceAttemptStatus,
    LyricsTheme, RepeatMode, SyncKind, Track, format_duration, format_millis,
};
use crate::state::EchoState;
use crate::ui::carousel::{
    ContextMenuItem, ContextMenuRequest, OpenContextMenuFn, append_playlist_menu_items,
};
use crate::ui::lyrics_motion::{self, CubicBezier, Depth, ThemeMotion};
use crate::ui::motion::{self, MotionProfile};
use crate::ui::text_input::SearchInput;
use crate::ui::theme::{self, s, sf, so};

pub type OpenSettingsFn = Rc<dyn Fn(&mut App)>;

#[derive(Clone)]
pub struct LockedRow {
    pub start_byte: usize,
    pub end_byte: usize,
    pub text: String,
}

#[derive(Clone, Default)]
pub struct LockedLayout {
    pub rows: Vec<LockedRow>,
    pub bg_rows: Vec<LockedRow>,
    pub bg_display: Option<String>,
}

#[derive(Clone, Copy)]
pub struct ScrollTween {
    pub from_y: f32,
    pub to_y: f32,
    pub started: Instant,
    pub duration_ms: f32,
    pub curve: CubicBezier,
}

pub struct ExpandedScrollHandles {
    pub up_next: ScrollHandle,
    pub lyrics: ScrollHandle,
    pub mobile_scroll: ScrollHandle,
    pub mobile_lyrics_open: Rc<Cell<bool>>,
    pub last_auto_scrolled_line: Option<usize>,
    pub up_next_list_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub up_next_bar_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub up_next_bar_dragging: Rc<Cell<bool>>,
    pub up_next_hovered: Rc<Cell<bool>>,
    pub lyrics_bar_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub lyrics_bar_dragging: Rc<Cell<bool>>,
    pub lyrics_hovered: Rc<Cell<bool>>,
    pub lyrics_manual_scroll: Rc<Cell<bool>>,
    pub lyrics_track_id: Option<String>,
    pub lyrics_viewport_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub lyric_layouts: HashMap<usize, LockedLayout>,
    pub lyric_layout_key: Option<(u32, u32, usize, usize)>,
    pub lyric_line_content: Rc<RefCell<HashMap<usize, (f32, f32)>>>,
    pub scroll_tween: Option<ScrollTween>,
    pub scroll_focus_idx: Option<usize>,
    pub line_activated_at: HashMap<usize, Instant>,
    pub smooth_pos_ms: f64,
    pub smooth_pos_at: Instant,
    pub drag_source_idx: Rc<Cell<Option<usize>>>,
    pub drag_target_idx: Rc<Cell<Option<usize>>>,
    pub drag_start_y: Rc<Cell<f32>>,
    pub drag_active: Rc<Cell<bool>>,
    pub cover_hovered: Rc<Cell<bool>>,
    pub lyrics_btn_hovered: Rc<Cell<bool>>,
    pub fs_btn_hovered: Rc<Cell<bool>>,
    pub back_to_top_hovered: Rc<Cell<bool>>,
    pub resume_btn_hovered: Rc<Cell<bool>>,
    pub fs_tabs_hovered: Rc<Cell<bool>>,
    pub fs_seeker_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub fs_seeker_hovered: Rc<Cell<bool>>,
    pub fs_seeker_hover_frac: Rc<Cell<Option<f32>>>,
    pub fs_seeker_dragging: Rc<Cell<bool>>,
    pub fs_marquee_start: Rc<Cell<Instant>>,
    pub fs_marquee_track_id: Rc<RefCell<Option<String>>>,
    pub fs_marquee_meta: Rc<RefCell<String>>,
    pub fs_marquee_needed: Rc<Cell<bool>>,
    pub fs_title_content_w: Rc<Cell<f32>>,
    pub fs_meta_content_w: Rc<Cell<f32>>,
    pub last_transition_seq: u64,
    pub last_cover_image: Option<Arc<RenderImage>>,
    pub outgoing_cover_image: Option<Arc<RenderImage>>,
    pub transition_dir: i8,
    pub wave_start: Instant,
    pub line_transition_idx: Option<usize>,
    pub prev_active_idx: Option<usize>,
    pub line_transition_at: Instant,
    pub lyrics_picker_open: Rc<Cell<bool>>,
    pub karaoke_popover_open: Rc<Cell<bool>>,
    pub suppress_next_picker_click: Rc<Cell<bool>>,
    pub suppress_next_karaoke_click: Rc<Cell<bool>>,
    pub karaoke_ytm_browser_open: Rc<Cell<bool>>,
    pub lyrics_topbar_hovered: Rc<Cell<bool>>,
    pub lyrics_title_input: Option<Entity<SearchInput>>,
    pub lyrics_artist_input: Option<Entity<SearchInput>>,
    pub ytm_search_input: Option<Entity<SearchInput>>,
    pub on_open_karaoke_settings: Option<OpenSettingsFn>,
}

impl ExpandedScrollHandles {
    pub fn new() -> Self {
        Self {
            up_next: ScrollHandle::new(),
            lyrics: ScrollHandle::new(),
            mobile_scroll: ScrollHandle::new(),
            mobile_lyrics_open: Rc::new(Cell::new(false)),
            last_auto_scrolled_line: None,
            up_next_list_bounds: Rc::new(Cell::new(None)),
            up_next_bar_bounds: Rc::new(Cell::new(None)),
            up_next_bar_dragging: Rc::new(Cell::new(false)),
            up_next_hovered: Rc::new(Cell::new(false)),
            lyrics_bar_bounds: Rc::new(Cell::new(None)),
            lyrics_bar_dragging: Rc::new(Cell::new(false)),
            lyrics_hovered: Rc::new(Cell::new(false)),
            lyrics_manual_scroll: Rc::new(Cell::new(false)),
            lyrics_track_id: None,
            lyrics_viewport_bounds: Rc::new(Cell::new(None)),
            lyric_layouts: HashMap::new(),
            lyric_layout_key: None,
            lyric_line_content: Rc::new(RefCell::new(HashMap::new())),
            scroll_tween: None,
            scroll_focus_idx: None,
            line_activated_at: HashMap::new(),
            smooth_pos_ms: 0.0,
            smooth_pos_at: Instant::now(),
            drag_source_idx: Rc::new(Cell::new(None)),
            drag_target_idx: Rc::new(Cell::new(None)),
            drag_start_y: Rc::new(Cell::new(0.0)),
            drag_active: Rc::new(Cell::new(false)),
            cover_hovered: Rc::new(Cell::new(false)),
            lyrics_btn_hovered: Rc::new(Cell::new(false)),
            fs_btn_hovered: Rc::new(Cell::new(false)),
            back_to_top_hovered: Rc::new(Cell::new(false)),
            resume_btn_hovered: Rc::new(Cell::new(false)),
            fs_tabs_hovered: Rc::new(Cell::new(false)),
            fs_seeker_bounds: Rc::new(Cell::new(None)),
            fs_seeker_hovered: Rc::new(Cell::new(false)),
            fs_seeker_hover_frac: Rc::new(Cell::new(None)),
            fs_seeker_dragging: Rc::new(Cell::new(false)),
            fs_marquee_start: Rc::new(Cell::new(Instant::now())),
            fs_marquee_track_id: Rc::new(RefCell::new(None)),
            fs_marquee_meta: Rc::new(RefCell::new(String::new())),
            fs_marquee_needed: Rc::new(Cell::new(false)),
            fs_title_content_w: Rc::new(Cell::new(0.0)),
            fs_meta_content_w: Rc::new(Cell::new(0.0)),
            last_transition_seq: 0,
            last_cover_image: None,
            outgoing_cover_image: None,
            transition_dir: 0,
            wave_start: Instant::now(),
            line_transition_idx: None,
            prev_active_idx: None,
            line_transition_at: Instant::now(),
            lyrics_picker_open: Rc::new(Cell::new(false)),
            karaoke_popover_open: Rc::new(Cell::new(false)),
            suppress_next_picker_click: Rc::new(Cell::new(false)),
            suppress_next_karaoke_click: Rc::new(Cell::new(false)),
            karaoke_ytm_browser_open: Rc::new(Cell::new(false)),
            lyrics_topbar_hovered: Rc::new(Cell::new(false)),
            lyrics_title_input: None,
            lyrics_artist_input: None,
            ytm_search_input: None,
            on_open_karaoke_settings: None,
        }
    }
}

fn pointer_fraction(pos_x: Pixels, bounds: Bounds<Pixels>) -> f32 {
    let width = f32::from(bounds.size.width).max(1.0);
    ((f32::from(pos_x) - f32::from(bounds.origin.x)) / width).clamp(0.0, 1.0)
}

fn apply_v_scrollbar_drag(
    mouse_y: Pixels,
    bounds: Bounds<Pixels>,
    thumb_frac: f32,
    handle: &ScrollHandle,
) {
    let height = f32::from(bounds.size.height).max(1.0);
    let raw_frac = ((f32::from(mouse_y) - f32::from(bounds.origin.y)) / height).clamp(0.0, 1.0);
    let travel = (1.0 - thumb_frac).max(0.001);
    let scroll_frac = ((raw_frac - thumb_frac * 0.5) / travel).clamp(0.0, 1.0);
    let max_h = f32::from(handle.max_offset().height).max(0.0);
    let current = handle.offset();
    handle.set_offset(point(current.x, px(-(scroll_frac * max_h))));
}

fn render_v_scrollbar(
    id_prefix: &'static str,
    handle: ScrollHandle,
    bar_bounds_cell: Rc<Cell<Option<Bounds<Pixels>>>>,
    bar_dragging_cell: Rc<Cell<bool>>,
    on_manual_interact: Option<Rc<Cell<bool>>>,
    visible: bool,
    scale: f32,
) -> Option<AnyElement> {
    let max_y = f32::from(handle.max_offset().height).max(0.0);
    if max_y <= 1.0 {
        return None;
    }
    let cur_y = (-f32::from(handle.offset().y)).clamp(0.0, max_y);
    let thumb_frac = (500.0 / (500.0 + max_y)).clamp(0.14, 0.78);
    let thumb_top_frac = (cur_y / max_y) * (1.0 - thumb_frac);

    Some(
        div()
            .id(id_prefix)
            .w(s(12.0, scale))
            .h_full()
            .flex()
            .justify_center()
            .relative()
            .when(!visible, |el| el.opacity(0.0))
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, {
                let bounds_cell = bar_bounds_cell.clone();
                let drag_cell = bar_dragging_cell.clone();
                let manual_cell = on_manual_interact.clone();
                let handle = handle.clone();
                move |event, window, cx| {
                    drag_cell.set(true);
                    if let Some(m) = &manual_cell {
                        m.set(true);
                    }
                    if let Some(bounds) = bounds_cell.get() {
                        apply_v_scrollbar_drag(event.position.y, bounds, thumb_frac, &handle);
                        window.refresh();
                    }
                    cx.stop_propagation();
                }
            })
            .on_mouse_move({
                let bounds_cell = bar_bounds_cell.clone();
                let drag_cell = bar_dragging_cell.clone();
                let manual_cell = on_manual_interact;
                let handle = handle.clone();
                move |event, window, _| {
                    if event.dragging()
                        && drag_cell.get()
                        && let Some(bounds) = bounds_cell.get()
                    {
                        if let Some(m) = &manual_cell {
                            m.set(true);
                        }
                        apply_v_scrollbar_drag(event.position.y, bounds, thumb_frac, &handle);
                        window.refresh();
                    }
                }
            })
            .on_mouse_up(MouseButton::Left, {
                let drag_cell = bar_dragging_cell.clone();
                move |_, _, _| drag_cell.set(false)
            })
            .on_mouse_up_out(MouseButton::Left, {
                let drag_cell = bar_dragging_cell;
                move |_, _, _| drag_cell.set(false)
            })
            .child(
                div()
                    .w(s(6.0, scale))
                    .h_full()
                    .rounded(s(3.0, scale))
                    .bg(theme::scroll_track())
                    .relative()
                    .overflow_hidden()
                    .child(
                        div()
                            .absolute()
                            .left(px(0.0))
                            .right(px(0.0))
                            .top(relative(thumb_top_frac))
                            .h(relative(thumb_frac))
                            .rounded(s(3.0, scale))
                            .bg(theme::scroll_thumb()),
                    ),
            )
            .child(
                canvas(
                    move |bounds, _, _| {
                        bar_bounds_cell.set(Some(bounds));
                    },
                    |_, _, _, _| {},
                )
                .size_full()
                .absolute()
                .inset_0(),
            )
            .into_any_element(),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn render_expanded(
    state_entity: &Entity<EchoState>,
    tab: ExpandedTab,
    prev_tab: ExpandedTab,
    handles: &mut ExpandedScrollHandles,
    on_open_menu: OpenContextMenuFn,
    on_notify: Rc<dyn Fn(&mut App) + 'static>,
    window: &Window,
    cx: &mut App,
) -> AnyElement {
    let (
        scale,
        current,
        cover_image,
        pos_ms,
        dur_ms,
        is_playing,
        is_buffering,
        shuffle,
        repeat_mode,
        muted,
        is_saved,
        is_fullscreen,
        seeker_color,
        track_transition_seq,
        track_transition_dir,
        motion_frames,
        motion_frame_idx,
        motion_fade_gen,
    ) = {
        let state = state_entity.read(cx);
        let cur = state.current_track().cloned();
        let img = state.active_cover_hi.clone().or_else(|| {
            cur.as_ref()
                .and_then(|t| t.thumbnail_url.as_deref())
                .and_then(|u| state.get_image(u))
        });
        let m_frames = if cur
            .as_ref()
            .is_some_and(|t| state.motion_cover_track_id.as_deref() == Some(t.id.as_str()))
        {
            state.motion_cover_frames.clone()
        } else {
            None
        };
        let saved = cur
            .as_ref()
            .is_some_and(|t| state.saved_track_ids.contains(&t.id));
        (
            state.ui_scale,
            cur,
            img,
            state.effective_position_ms(),
            state.duration_ms.max(1),
            state.is_playing,
            state.is_buffering,
            state.shuffle,
            state.repeat_mode,
            state.muted,
            saved,
            state.expanded_fullscreen,
            theme::seekbar_color(state.shader_settings, state.ambient_palette),
            state.track_transition_seq,
            state.track_transition_dir,
            m_frames,
            state.motion_cover_frame_idx,
            state.motion_cover_fade_gen,
        )
    };

    if track_transition_seq != handles.last_transition_seq {
        if handles.last_transition_seq != 0 {
            handles.outgoing_cover_image = handles.last_cover_image.take();
            motion::trigger_from("expanded-cover-transition", 0.0, 1.0, MotionProfile::Route);
            motion::trigger_from("expanded-lyrics-transition", 0.0, 1.0, MotionProfile::Route);
        }
        handles.last_transition_seq = track_transition_seq;
        handles.transition_dir = track_transition_dir;
    }
    if cover_image.is_some() {
        handles.last_cover_image = cover_image.clone();
    } else if current.is_none() {
        handles.last_cover_image = None;
        handles.outgoing_cover_image = None;
    }

    let sleek_transitions = motion::current_settings().sleek_curves;
    let cover_t = if sleek_transitions {
        motion::spring_initial("expanded-cover-transition", 1.0, 1.0, MotionProfile::Route)
            .clamp(0.0, 1.0)
    } else {
        1.0
    };
    if cover_t >= 0.995 {
        handles.outgoing_cover_image = None;
    } else {
        window.request_animation_frame();
    }
    let dir_f = if handles.transition_dir < 0 { -1.0 } else { 1.0 };

    if !is_fullscreen {
        handles.fs_marquee_needed.set(false);
    }

    let viewport = window.viewport_size();
    let vp_w = f32::from(viewport.width).max(360.0);
    let vp_h = f32::from(viewport.height).max(400.0);
    let is_mobile = vp_w < 900.0;

    let mobile_lyrics_open = is_mobile && handles.mobile_lyrics_open.get();
    let mobile_lyrics_t = if is_mobile {
        motion::spring(
            "expanded-mobile-lyrics-open",
            if mobile_lyrics_open { 1.0 } else { 0.0 },
            MotionProfile::Route,
        )
        .clamp(0.0, 1.0)
    } else {
        0.0
    };
    let show_mobile_track = is_mobile && (!mobile_lyrics_open || mobile_lyrics_t < 0.995);
    let show_mobile_lyrics = is_mobile && (mobile_lyrics_open || mobile_lyrics_t > 0.005);

    let cover_card_needed = !is_mobile || show_mobile_track;

    let base_cover_px = sf(540.0, scale);
    let cover_px = if is_mobile {
        let max_w = (vp_w - 48.0).clamp(180.0, sf(540.0, scale));
        let max_h = (vp_h - if is_fullscreen { sf(220.0, scale) } else { sf(240.0, scale) })
            .clamp(180.0, sf(540.0, scale));
        base_cover_px.min(max_w).min(max_h)
    } else {
        let max_col_w = ((vp_w - sf(96.0, scale)) * 0.5 - sf(48.0, scale)).max(220.0);
        let max_col_h = (vp_h - if is_fullscreen { sf(210.0, scale) } else { sf(230.0, scale) })
            .max(220.0);
        base_cover_px.min(max_col_w).min(max_col_h)
    };
    let cover_size = px(cover_px);

    let cover_hovered = handles.cover_hovered.get();
    let cover_hover_cell = handles.cover_hovered.clone();
    let notify_hover = on_notify.clone();
    let mobile_lyrics_cell = handles.mobile_lyrics_open.clone();
    let notify_lyrics_btn = on_notify.clone();
    let lyrics_btn_hovered = handles.lyrics_btn_hovered.get();
    let lyrics_btn_hover_cell = handles.lyrics_btn_hovered.clone();
    let lyrics_btn_hover_reset = handles.lyrics_btn_hovered.clone();
    let notify_lyrics_btn_hover = on_notify.clone();
    let fs_btn_hovered = handles.fs_btn_hovered.get();
    let fs_btn_hover_cell = handles.fs_btn_hovered.clone();
    let fs_btn_hover_reset = handles.fs_btn_hovered.clone();
    let notify_fs_btn = on_notify.clone();

    let cover_card = div()
        .id("current-albumcover-playing")
        .flex_none()
        .relative()
        .size(cover_size)
        .rounded(s(16.0, scale))
        .bg(theme::glass_surface())
        .border_1()
        .border_color(theme::glass_rim_border())
        .shadow(vec![theme::glass_shadow(scale)])
        .overflow_hidden()
        .on_hover(move |hovered, _, cx| {
            if !*hovered {
                fs_btn_hover_reset.set(false);
                lyrics_btn_hover_reset.set(false);
            }
            if cover_hover_cell.replace(*hovered) != *hovered {
                notify_hover(cx);
            }
        })
        .when(cover_t < 0.995, |el| {
            let slide_px = sf(38.0, scale);
            let outgoing = handles.outgoing_cover_image.clone();
            let incoming = cover_image.clone();
            el.when_some(outgoing, |el, prev_img| {
                let inset = px(6.0 * cover_t * scale);
                el.child(
                    div()
                        .absolute()
                        .inset_0()
                        .ml(px(-dir_f * slide_px * cover_t))
                        .p(inset)
                        .opacity((1.0 - cover_t).clamp(0.0, 1.0))
                        .child(
                            img(prev_img)
                                .size_full()
                                .object_fit(ObjectFit::Cover)
                                .rounded(s(16.0, scale)),
                        ),
                )
            })
            .when_some(incoming, |el, next_img| {
                let inset = px(6.0 * (1.0 - cover_t) * scale);
                el.child(
                    div()
                        .absolute()
                        .inset_0()
                        .ml(px(dir_f * slide_px * (1.0 - cover_t)))
                        .p(inset)
                        .opacity(cover_t)
                        .child(
                            img(next_img)
                                .size_full()
                                .object_fit(ObjectFit::Cover)
                                .rounded(s(16.0, scale)),
                        ),
                )
            })
        })
        .when(cover_t >= 0.995, |el| {
            el.when_some(cover_image, |el, render_img| {
                el.child(
                    img(render_img)
                        .size_full()
                        .object_fit(ObjectFit::Cover)
                        .rounded(s(16.0, scale)),
                )
            })
            .when_some(motion_frames, |el, m_frames| {
                let total = m_frames.frame_count().max(1);
                let idx = motion_frame_idx % total;
                let corner = Corners::all(s(16.0, scale));
                el.child(
                    div()
                        .id("expanded-motion-art-layer")
                        .absolute()
                        .inset_0()
                        .rounded(s(16.0, scale))
                        .overflow_hidden()
                        .child(
                            canvas(
                                |_, _, _| {},
                                move |bounds, _, window, _| {
                                    let _ = window.paint_image(
                                        bounds,
                                        corner,
                                        m_frames.clone(),
                                        idx,
                                        false,
                                    );
                                },
                            )
                            .size_full(),
                        )
                        .with_animation(
                            SharedString::from(format!(
                                "expanded-motion-fade-{motion_fade_gen}"
                            )),
                            Animation::new(Duration::from_millis(500)),
                            |anim_el, delta| anim_el.opacity(delta),
                        ),
                )
            })
        })
        .when(is_mobile && cover_hovered && current.is_some(), |el| {
            let st_lyr = state_entity.clone();
            let lyr_flag = mobile_lyrics_cell.clone();
            let n_lyr = notify_lyrics_btn.clone();
            el.child(
                div()
                    .id("expanded-mobile-lyrics-toggle")
                    .absolute()
                    .top(s(14.0, scale))
                    .right(s(14.0, scale))
                    .size(s(40.0, scale))
                    .rounded(s(20.0, scale))
                    .bg(if lyrics_btn_hovered {
                        rgba(0x141022CC)
                    } else {
                        rgba(0x00000000)
                    })
                    .when(lyrics_btn_hovered, |b| {
                        b.border_1().border_color(theme::glass_rim_border())
                    })
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .tooltip(move |_, cx| theme::TooltipPill::build("Lyrics", scale, cx))
                    .on_hover(move |hovered, _, cx| {
                        if lyrics_btn_hover_cell.replace(*hovered) != *hovered {
                            notify_lyrics_btn_hover(cx);
                        }
                    })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        lyr_flag.set(true);
                        motion::trigger_from(
                            "expanded-mobile-lyrics-open",
                            0.0,
                            1.0,
                            MotionProfile::Route,
                        );
                        st_lyr.update(cx, |s, cx| s.open_expanded_tab(ExpandedTab::Lyrics, cx));
                        n_lyr(cx);
                    })
                    .child(
                        svg()
                            .path("icons/lyrics.svg")
                            .size(s(18.0, scale))
                            .text_color(theme::text_primary()),
                    ),
            )
        })
        .when(cover_hovered && current.is_some(), |el| {
            let st_fs = state_entity.clone();
            let tip = if is_fullscreen {
                "Exit fullscreen"
            } else {
                "Fullscreen"
            };
            let icon_path = if is_fullscreen {
                "icons/fullscreen-exit.svg"
            } else {
                "icons/fullscreen.svg"
            };
            el.child(
                div()
                    .id("expanded-fullscreen-toggle")
                    .absolute()
                    .bottom(s(14.0, scale))
                    .right(s(14.0, scale))
                    .size(s(40.0, scale))
                    .rounded(s(20.0, scale))
                    .bg(if fs_btn_hovered {
                        rgba(0x141022CC)
                    } else {
                        rgba(0x00000000)
                    })
                    .when(fs_btn_hovered, |b| {
                        b.border_1().border_color(theme::glass_rim_border())
                    })
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .tooltip(move |_, cx| theme::TooltipPill::build(tip, scale, cx))
                    .on_hover(move |hovered, _, cx| {
                        if fs_btn_hover_cell.replace(*hovered) != *hovered {
                            notify_fs_btn(cx);
                        }
                    })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        st_fs.update(cx, |s, cx| s.toggle_expanded_fullscreen(cx));
                    })
                    .child(
                        svg()
                            .path(icon_path)
                            .size(s(18.0, scale))
                            .text_color(theme::text_primary()),
                    ),
            )
        });

    if is_mobile {
        let _ = cover_card_needed;
        let mobile_track_el = if show_mobile_track {
            let mobile_col_w = (vp_w - 32.0).clamp(240.0, sf(540.0, scale));
            let mobile_scrolled = (-f32::from(handles.mobile_scroll.offset().y)) > 120.0;
            let mobile_hover_cell = handles.up_next_hovered.clone();
            let top_btn_hover_cell = handles.back_to_top_hovered.clone();
            let top_btn_visible =
                handles.up_next_hovered.get() || handles.back_to_top_hovered.get();
            let notify_mobile_hover = on_notify.clone();
            let notify_top_hover = on_notify.clone();
            let scroll_for_top = handles.mobile_scroll.clone();
            let notify_top_click = on_notify.clone();
            let up_next_inline = render_up_next(
                state_entity,
                handles,
                on_open_menu,
                on_notify.clone(),
                scale,
                true,
                cx,
            );

            Some(
                div()
                    .id("expanded-mobile-wrapper")
                    .flex_1()
                    .w_full()
                    .h_full()
                    .relative()
                    .on_hover(move |hovered, _, cx| {
                        if mobile_hover_cell.replace(*hovered) != *hovered {
                            notify_mobile_hover(cx);
                        }
                    })
                    .child(
                        div()
                            .id("expanded-mobile-scroll")
                            .track_scroll(&handles.mobile_scroll)
                            .size_full()
                            .overflow_y_scroll()
                            .on_scroll_wheel(|_, window, _| {
                                window.refresh();
                            })
                            .px(s(16.0, scale))
                            .py(s(20.0, scale))
                            .flex()
                            .flex_col()
                            .items_center()
                            .child(
                                div()
                                    .w(px(mobile_col_w))
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap(s(18.0, scale))
                                    .child(cover_card)
                                    .when(is_fullscreen, |col| {
                                        col.when_some(current.as_ref(), |col, track| {
                                            col.child(render_fullscreen_controls(
                                                state_entity,
                                                track,
                                                pos_ms,
                                                dur_ms,
                                                is_playing,
                                                is_buffering,
                                                shuffle,
                                                repeat_mode,
                                                muted,
                                                is_saved,
                                                handles,
                                                on_notify.clone(),
                                                cover_size,
                                                seeker_color,
                                                scale,
                                            ))
                                        })
                                    })
                                    .child(
                                        div()
                                            .w_full()
                                            .pt(s(6.0, scale))
                                            .flex()
                                            .flex_col()
                                            .gap(s(12.0, scale))
                                            .child(
                                                div()
                                                    .w_full()
                                                    .pb(s(8.0, scale))
                                                    .border_b_1()
                                                    .border_color(theme::glass_border())
                                                    .text_size(s(18.0, scale))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(theme::text_primary())
                                                    .child("UP NEXT"),
                                            )
                                            .child(up_next_inline),
                                    ),
                            ),
                    )
                    .when(mobile_scrolled, |wrapper| {
                        wrapper.child(render_back_to_top_button(
                            "mobile-upnext-back-to-top",
                            "mobile-upnext-top-op",
                            top_btn_visible,
                            s(18.0, scale),
                            scale,
                            top_btn_hover_cell,
                            notify_top_hover,
                            notify_top_click,
                            scroll_for_top,
                        ))
                    })
                    .into_any_element(),
            )
        } else {
            None
        };

        let mobile_lyrics_el = if show_mobile_lyrics {
            let mobile_col_w = (vp_w - 28.0).clamp(240.0, sf(620.0, scale));
            let lyrics_view = render_lyrics(
                state_entity,
                handles,
                pos_ms,
                dur_ms,
                on_notify,
                scale,
                true,
                window,
                cx,
            );
            Some(
                div()
                    .flex_1()
                    .w_full()
                    .h_full()
                    .px(s(14.0, scale))
                    .py(s(16.0, scale))
                    .flex()
                    .flex_col()
                    .items_center()
                    .overflow_hidden()
                    .child(
                        div()
                            .w(px(mobile_col_w))
                            .flex_1()
                            .min_h_0()
                            .relative()
                            .overflow_hidden()
                            .child(lyrics_view),
                    )
                    .into_any_element(),
            )
        } else {
            None
        };

        return div()
            .id("expanded-mobile-stage")
            .flex_1()
            .w_full()
            .h_full()
            .relative()
            .overflow_hidden()
            .when_some(mobile_track_el, |stage, el| {
                let track_shift = -32.0 * mobile_lyrics_t;
                let track_op = (1.0 - mobile_lyrics_t * 1.1).clamp(0.0, 1.0);
                stage.child(
                    div()
                        .id("expanded-mobile-track-layer")
                        .absolute()
                        .inset_0()
                        .left(px(track_shift))
                        .opacity(track_op)
                        .flex()
                        .flex_col()
                        .child(el),
                )
            })
            .when_some(mobile_lyrics_el, |stage, el| {
                let lyrics_shift = (vp_w * 0.14).max(28.0) * (1.0 - mobile_lyrics_t);
                stage.child(
                    div()
                        .id("expanded-mobile-lyrics-layer")
                        .absolute()
                        .inset_0()
                        .left(px(lyrics_shift))
                        .opacity(mobile_lyrics_t)
                        .flex()
                        .flex_col()
                        .child(el),
                )
            })
            .into_any_element();
    }

    if tab != ExpandedTab::Lyrics {
        handles.lyrics_topbar_hovered.set(false);
        handles.lyrics_picker_open.set(false);
        handles.karaoke_popover_open.set(false);
        handles.karaoke_ytm_browser_open.set(false);
    }

    let right_body: AnyElement = match tab {
        ExpandedTab::UpNext => render_up_next(
            state_entity,
            handles,
            on_open_menu,
            on_notify.clone(),
            scale,
            false,
            cx,
        ),
        ExpandedTab::Lyrics => render_lyrics(
            state_entity,
            handles,
            pos_ms,
            dur_ms,
            on_notify.clone(),
            scale,
            false,
            window,
            cx,
        ),
    };

    let prev_frac = if prev_tab == ExpandedTab::UpNext {
        0.0f32
    } else {
        0.5f32
    };
    let target_frac = if tab == ExpandedTab::UpNext {
        0.0f32
    } else {
        0.5f32
    };
    let slide_dir = if target_frac >= prev_frac {
        1.0f32
    } else {
        -1.0f32
    };

    let tab_body_t = motion::spring("expanded-tab-enter", 1.0, MotionProfile::Route).clamp(0.0, 1.0);
    let underline_frac = motion::spring("expanded-tab-underline", target_frac, MotionProfile::Pill);

    let animated_body = div()
        .id("expanded-tab-body")
        .relative()
        .size_full()
        .left(px(slide_dir * 26.0 * (1.0 - tab_body_t)))
        .opacity(tab_body_t)
        .child(right_body);

    let tabs_hover_cell = handles.fs_tabs_hovered.clone();
    let show_tabs = !is_fullscreen || handles.fs_tabs_hovered.get();
    let tabs_op = motion::spring(
        "expanded-fs-tabs-op",
        if show_tabs { 1.0 } else { 0.0 },
        MotionProfile::Hover,
    )
    .clamp(0.0, 1.0);
    let notify_tabs = on_notify.clone();

    let left_pane = div()
        .flex_1()
        .min_w_0()
        .h_full()
        .px(s(24.0, scale))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(s(18.0, scale))
        .child(cover_card)
        .when(is_fullscreen, |col| {
            col.when_some(current.as_ref(), |col, track| {
                col.child(render_fullscreen_controls(
                    state_entity,
                    track,
                    pos_ms,
                    dur_ms,
                    is_playing,
                    is_buffering,
                    shuffle,
                    repeat_mode,
                    muted,
                    is_saved,
                    handles,
                    on_notify,
                    cover_size,
                    seeker_color,
                    scale,
                ))
            })
        });

    div()
        .flex_1()
        .w_full()
        .h_full()
        .px(s(48.0, scale))
        .py(s(28.0, scale))
        .flex()
        .flex_row()
        .items_center()
        .overflow_hidden()
        .child(left_pane)
        .child(
            // Right half: equal 50% width, left-aligned content.
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .pr(s(24.0, scale))
                .flex()
                .flex_col()
                .items_start()
                .overflow_hidden()
                .child(
                    div()
                        .id("expanded-tabs-hover-zone")
                        .relative()
                        .w_full()
                        .on_hover(move |hovered, _, cx| {
                            if tabs_hover_cell.replace(*hovered) != *hovered {
                                notify_tabs(cx);
                            }
                        })
                        .child(
                            div()
                                .relative()
                                .w_full()
                                .flex()
                                .flex_row()
                                .items_center()
                                .border_b_1()
                                .border_color(theme::glass_border())
                                .opacity(tabs_op)
                                .child(expanded_tab_header(
                                    "tab-upnext",
                                    "UP NEXT",
                                    tab == ExpandedTab::UpNext,
                                    scale,
                                    state_entity.clone(),
                                    ExpandedTab::UpNext,
                                ))
                                .child(expanded_tab_header(
                                    "tab-lyrics",
                                    "LYRICS",
                                    tab == ExpandedTab::Lyrics,
                                    scale,
                                    state_entity.clone(),
                                    ExpandedTab::Lyrics,
                                ))
                                .child(
                                    div()
                                        .id("expanded-tab-underline")
                                        .absolute()
                                        .bottom_0()
                                        .left(relative(underline_frac))
                                        .h(s(2.0, scale))
                                        .w(relative(0.5))
                                        .bg(theme::text_primary()),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .w_full()
                        .pt(s(16.0, scale))
                        .overflow_hidden()
                        .child(animated_body),
                ),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_fullscreen_marquee_line(
    id: &'static str,
    text: String,
    font_size: Pixels,
    line_h: Pixels,
    weight: FontWeight,
    color: gpui::Rgba,
    view_w: f32,
    content_cell: Rc<Cell<f32>>,
    elapsed_secs: f32,
    scale: f32,
    needed: &Cell<bool>,
) -> impl IntoElement {
    let (offset, looping, gap) = crate::ui::playback_bar::marquee_offset(
        view_w,
        content_cell.get(),
        elapsed_secs,
        scale,
        needed,
    );
    let make_text = |measure: Option<Rc<Cell<f32>>>, suffix: &str| {
        div()
            .id(SharedString::from(format!("{id}-{suffix}")))
            .relative()
            .flex_none()
            .whitespace_nowrap()
            .text_size(font_size)
            .font_weight(weight)
            .text_color(color)
            .child(text.clone())
            .when_some(measure, |el, cell| {
                el.child(
                    canvas(
                        move |bounds, _, _| {
                            let w = f32::from(bounds.size.width);
                            if (cell.get() - w).abs() > 0.5 {
                                cell.set(w);
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .size_full()
                    .absolute()
                    .inset_0(),
                )
            })
    };

    let container = div().id(id).w_full().h(line_h).relative().overflow_hidden();
    if looping {
        container.child(
            div()
                .absolute()
                .top_0()
                .left(px(-offset))
                .h_full()
                .flex()
                .flex_row()
                .items_center()
                .child(make_text(Some(content_cell), "primary"))
                .child(div().flex_none().w(px(gap)))
                .child(make_text(None, "dup")),
        )
    } else {
        container.child(
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(make_text(Some(content_cell), "static")),
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn render_fullscreen_controls(
    state_entity: &Entity<EchoState>,
    track: &Track,
    pos_ms: u64,
    dur_ms: u64,
    is_playing: bool,
    is_buffering: bool,
    shuffle: bool,
    repeat_mode: RepeatMode,
    muted: bool,
    is_saved: bool,
    handles: &ExpandedScrollHandles,
    on_notify: Rc<dyn Fn(&mut App) + 'static>,
    width: Pixels,
    seeker_color: gpui::Rgba,
    scale: f32,
) -> AnyElement {
    let progress = (pos_ms as f32 / dur_ms.max(1) as f32).clamp(0.0, 1.0);
    let show_hover = handles.fs_seeker_hovered.get() || handles.fs_seeker_dragging.get();
    let hover_frac = handles.fs_seeker_hover_frac.get().unwrap_or(progress);
    let hover_ms = (dur_ms as f32 * hover_frac) as u64;
    let tooltip_left = handles.fs_seeker_bounds.get().map(|b| {
        let w = f32::from(b.size.width).max(1.0);
        let pill_w = 54.0 * scale;
        (hover_frac * w - pill_w * 0.5).clamp(4.0, (w - pill_w - 4.0).max(4.0))
    });

    let meta = {
        let mut parts = vec![track.artist.clone()];
        if let Some(a) = &track.album {
            parts.push(a.clone());
        }
        if let Some(y) = &track.year {
            parts.push(y.clone());
        }
        parts.join("  ·  ")
    };

    if handles.fs_marquee_track_id.borrow().as_deref() != Some(track.id.as_str()) {
        *handles.fs_marquee_track_id.borrow_mut() = Some(track.id.clone());
        *handles.fs_marquee_meta.borrow_mut() = meta.clone();
        handles.fs_marquee_start.set(Instant::now());
        handles.fs_title_content_w.set(0.0);
        handles.fs_meta_content_w.set(0.0);
    } else if *handles.fs_marquee_meta.borrow() != meta {
        *handles.fs_marquee_meta.borrow_mut() = meta.clone();
        handles.fs_meta_content_w.set(0.0);
    }
    handles.fs_marquee_needed.set(false);
    let fs_elapsed = handles.fs_marquee_start.get().elapsed().as_secs_f32();
    let view_w = f32::from(width);

    let seeker_bounds = handles.fs_seeker_bounds.clone();
    let seeker_hovered = handles.fs_seeker_hovered.clone();
    let seeker_hover_frac = handles.fs_seeker_hover_frac.clone();
    let seeker_dragging = handles.fs_seeker_dragging.clone();

    let repeat_icon = match repeat_mode {
        RepeatMode::One => "icons/repeat-one.svg",
        RepeatMode::Off | RepeatMode::All => "icons/repeat.svg",
    };

    let track_save = track.clone();

    div()
        .w(width)
        .flex()
        .flex_col()
        .items_center()
        .gap(s(12.0, scale))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .gap(s(3.0, scale))
                .child(render_fullscreen_marquee_line(
                    "fs-meta-title",
                    track.title.clone(),
                    s(22.0, scale),
                    s(30.0, scale),
                    FontWeight::BOLD,
                    theme::text_primary(),
                    view_w,
                    handles.fs_title_content_w.clone(),
                    fs_elapsed,
                    scale,
                    &handles.fs_marquee_needed,
                ))
                .child(render_fullscreen_marquee_line(
                    "fs-meta-subtitle",
                    meta,
                    s(14.0, scale),
                    s(20.0, scale),
                    FontWeight::NORMAL,
                    theme::text_secondary(),
                    view_w,
                    handles.fs_meta_content_w.clone(),
                    fs_elapsed,
                    scale,
                    &handles.fs_marquee_needed,
                )),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(s(4.0, scale))
                .child(
                    div()
                        .id("fs-seeker-hit")
                        .w_full()
                        .h(s(14.0, scale))
                        .relative()
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .on_hover({
                            let hovered_cell = seeker_hovered.clone();
                            let frac_cell = seeker_hover_frac.clone();
                            let drag_cell = seeker_dragging.clone();
                            let notify = on_notify.clone();
                            move |hovered, _, cx| {
                                hovered_cell.set(*hovered);
                                if !*hovered && !drag_cell.get() {
                                    frac_cell.set(None);
                                }
                                notify(cx);
                            }
                        })
                        .on_mouse_down(MouseButton::Left, {
                            let bounds_cell = seeker_bounds.clone();
                            let drag_cell = seeker_dragging.clone();
                            let frac_cell = seeker_hover_frac.clone();
                            let st = state_entity.clone();
                            move |event, _, cx| {
                                cx.stop_propagation();
                                drag_cell.set(true);
                                if let Some(bounds) = bounds_cell.get() {
                                    let frac = pointer_fraction(event.position.x, bounds);
                                    frac_cell.set(Some(frac));
                                    st.update(cx, |s, cx| {
                                        let target_ms = (s.duration_ms as f32 * frac) as u64;
                                        s.seek_to(Duration::from_millis(target_ms), cx);
                                    });
                                }
                            }
                        })
                        .on_mouse_move({
                            let bounds_cell = seeker_bounds.clone();
                            let hovered_cell = seeker_hovered.clone();
                            let frac_cell = seeker_hover_frac.clone();
                            let drag_cell = seeker_dragging.clone();
                            let st = state_entity.clone();
                            let notify = on_notify.clone();
                            move |event, _, cx| {
                                if let Some(bounds) = bounds_cell.get() {
                                    let frac = pointer_fraction(event.position.x, bounds);
                                    if event.dragging() && drag_cell.get() {
                                        frac_cell.set(Some(frac));
                                        st.update(cx, |s, cx| {
                                            let target_ms = (s.duration_ms as f32 * frac) as u64;
                                            s.seek_to(Duration::from_millis(target_ms), cx);
                                        });
                                    } else if hovered_cell.get() {
                                        let prev = frac_cell.get().unwrap_or(-1.0);
                                        if (prev - frac).abs() > 0.002 {
                                            frac_cell.set(Some(frac));
                                            notify(cx);
                                        }
                                    }
                                }
                            }
                        })
                        .on_mouse_up(MouseButton::Left, {
                            let drag_cell = seeker_dragging.clone();
                            let notify = on_notify.clone();
                            move |_, _, cx| {
                                if drag_cell.replace(false) {
                                    notify(cx);
                                }
                            }
                        })
                        .on_mouse_up_out(MouseButton::Left, {
                            let drag_cell = seeker_dragging;
                            let hovered_cell = seeker_hovered;
                            let frac_cell = seeker_hover_frac;
                            move |_, _, cx| {
                                if drag_cell.replace(false) {
                                    if !hovered_cell.get() {
                                        frac_cell.set(None);
                                    }
                                    on_notify(cx);
                                }
                            }
                        })
                        .child(
                            div()
                                .w_full()
                                .h(s(5.0, scale))
                                .rounded(s(3.0, scale))
                                .bg(theme::scroll_track())
                                .relative()
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(progress))
                                        .bg(seeker_color),
                                ),
                        )
                        .when(show_hover, |el| {
                            el.child(
                                div()
                                    .absolute()
                                    .top(so(1.0, scale))
                                    .left(relative(progress))
                                    .ml(so(-6.0, scale))
                                    .size(s(12.0, scale))
                                    .rounded(s(6.0, scale))
                                    .bg(theme::text_primary())
                                    .border_1()
                                    .border_color(seeker_color),
                            )
                            .when_some(tooltip_left, |el, left_px| {
                                el.child(
                                    div()
                                        .absolute()
                                        .bottom(s(18.0, scale))
                                        .left(px(left_px))
                                        .px(s(8.0, scale))
                                        .py(s(4.0, scale))
                                        .rounded(s(6.0, scale))
                                        .bg(theme::popover_bg())
                                        .border_1()
                                        .border_color(theme::glass_border())
                                        .text_size(s(11.0, scale))
                                        .text_color(theme::text_primary())
                                        .child(format_millis(hover_ms)),
                                )
                            })
                        })
                        .child(
                            canvas(
                                move |bounds, _, _| {
                                    seeker_bounds.set(Some(bounds));
                                },
                                |_, _, _, _| {},
                            )
                            .size_full()
                            .absolute()
                            .inset_0(),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .text_size(s(12.0, scale))
                        .text_color(theme::text_secondary())
                        .child(format_millis(pos_ms))
                        .child(format_millis(dur_ms)),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(s(8.0, scale))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_center()
                        .gap(s(14.0, scale))
                        .child(fs_icon_btn(
                            "fs-save",
                            if is_saved {
                                "icons/save-filled.svg"
                            } else {
                                "icons/save.svg"
                            },
                            is_saved,
                            scale,
                            {
                                let st = state_entity.clone();
                                move |cx| {
                                    st.update(cx, |s, cx| s.toggle_save_track(track_save.clone(), cx))
                                }
                            },
                        ))
                        .child(fs_icon_btn(
                            "fs-shuffle",
                            "icons/shuffle.svg",
                            shuffle,
                            scale,
                            {
                                let st = state_entity.clone();
                                move |cx| st.update(cx, |s, cx| s.toggle_shuffle(cx))
                            },
                        ))
                        .child(fs_icon_btn(
                            "fs-prev",
                            "icons/skip-prev.svg",
                            false,
                            scale,
                            {
                                let st = state_entity.clone();
                                move |cx| st.update(cx, |s, cx| s.prev_track(cx))
                            },
                        ))
                        .child({
                            let btn = div()
                                .id("fs-play-pause")
                                .size(s(50.0, scale))
                                .rounded(s(25.0, scale))
                                .border_1()
                                .border_color(theme::glass_rim_border())
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_click({
                                    let st = state_entity.clone();
                                    move |_, _, cx| {
                                        cx.stop_propagation();
                                        st.update(cx, |s, cx| s.toggle_play_pause(cx));
                                    }
                                });
                            theme::apply_smooth_hover(
                                btn,
                                "fs-play-pause",
                                theme::active_pill(),
                                theme::glass_surface_hover(),
                            )
                                .child(if is_buffering {
                                    div()
                                        .size(s(14.0, scale))
                                        .rounded(s(7.0, scale))
                                        .bg(theme::text_primary())
                                        .into_any_element()
                                } else if is_playing {
                                    svg()
                                        .path("icons/pause.svg")
                                        .size(s(20.0, scale))
                                        .text_color(theme::text_primary())
                                        .into_any_element()
                                } else {
                                    svg()
                                        .path("icons/play.svg")
                                        .size(s(20.0, scale))
                                        .ml(so(1.5, scale))
                                        .text_color(theme::text_primary())
                                        .into_any_element()
                                })
                        })
                        .child(fs_icon_btn(
                            "fs-next",
                            "icons/skip-next.svg",
                            false,
                            scale,
                            {
                                let st = state_entity.clone();
                                move |cx| st.update(cx, |s, cx| s.next_track(cx))
                            },
                        ))
                        .child(fs_icon_btn(
                            "fs-repeat",
                            repeat_icon,
                            repeat_mode != RepeatMode::Off,
                            scale,
                            {
                                let st = state_entity.clone();
                                move |cx| st.update(cx, |s, cx| s.cycle_repeat(cx))
                            },
                        ))
                        .child({
                            let btn = div()
                                .id("fs-mute")
                                .size(s(36.0, scale))
                                .rounded(s(18.0, scale))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_click({
                                    let st = state_entity.clone();
                                    move |_, _, cx| {
                                        cx.stop_propagation();
                                        st.update(cx, |s, cx| s.toggle_mute(cx));
                                    }
                                });
                            theme::apply_smooth_button_bg(
                                btn,
                                "fs-mute",
                                muted,
                                theme::transparent(),
                                theme::active_pill(),
                                theme::glass_surface_hover(),
                            )
                            .child(
                                svg()
                                    .path("icons/volume.svg")
                                    .size(s(18.0, scale))
                                    .text_color(if muted {
                                        theme::text_muted()
                                    } else {
                                        theme::text_primary()
                                    }),
                            )
                        }),
                ),
        )
        .into_any_element()
}

fn fs_icon_btn(
    id: &'static str,
    icon_path: &'static str,
    highlighted: bool,
    scale: f32,
    on_click: impl Fn(&mut App) + 'static,
) -> AnyElement {
    let btn = div()
        .id(id)
        .size(s(36.0, scale))
        .rounded(s(18.0, scale))
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_center()
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            on_click(cx);
        });
    let icon_color = if highlighted && !matches!(id, "fs-shuffle" | "fs-repeat") {
        theme::text_primary()
    } else {
        theme::text_secondary()
    };
    theme::apply_smooth_button_bg(
        btn,
        id,
        highlighted,
        rgba(0x00000000),
        theme::active_pill(),
        theme::glass_surface_hover(),
    )
        .child(
            svg()
                .path(icon_path)
                .size(s(18.0, scale))
                .text_color(icon_color),
        )
        .into_any_element()
}

fn expanded_tab_header(
    id: &'static str,
    label: &'static str,
    active: bool,
    scale: f32,
    state: Entity<EchoState>,
    target: ExpandedTab,
) -> impl IntoElement {
    let hdr = div()
        .id(id)
        .flex_1()
        .pb(s(12.0, scale))
        .rounded(s(10.0, scale))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .on_click(move |_, _, cx| {
            state.update(cx, |s, cx| s.open_expanded_tab(target, cx));
        });
    theme::with_smooth_hover(hdr, id, theme::glass_surface(), s(10.0, scale))
        .child(
            div()
                .text_size(s(22.0, scale))
                .font_weight(if active {
                    FontWeight::BOLD
                } else {
                    FontWeight::SEMIBOLD
                })
                .text_color(if active {
                    theme::text_primary()
                } else {
                    theme::text_muted()
                })
                .child(label),
        )
}

fn render_up_next(
    state_entity: &Entity<EchoState>,
    handles: &ExpandedScrollHandles,
    on_open_menu: OpenContextMenuFn,
    on_notify: Rc<dyn Fn(&mut App) + 'static>,
    scale: f32,
    inline_scroll: bool,
    cx: &App,
) -> AnyElement {
    let state = state_entity.read(cx);
    if state.queue.tracks.is_empty() {
        return div()
            .when(!inline_scroll, |el| el.size_full())
            .when(inline_scroll, |el| el.w_full().py(s(16.0, scale)))
            .flex()
            .items_center()
            .justify_start()
            .text_size(s(16.0, scale))
            .text_color(theme::text_secondary())
            .child("Your queue is empty. Play a song or playlist to populate Up Next.")
            .into_any_element();
    }

    let current_idx = state.queue.current_index;
    let start_idx = current_idx.unwrap_or(0);
    let visible_len = state.queue.tracks.len().saturating_sub(start_idx);
    let playlist_end_idx = state.queue.playlist_end_idx.min(state.queue.tracks.len());
    let radio_enabled = state.radio_enabled;
    let has_radio_tracks = playlist_end_idx < state.queue.tracks.len();
    let sep_before_first_radio = playlist_end_idx > start_idx && has_radio_tracks;
    let sep_at_top = playlist_end_idx <= start_idx && has_radio_tracks;
    let sep_at_bottom = !has_radio_tracks;
    let row_pitch = sf(70.0, scale) + sf(10.0, scale);
    let sep_pitch = sf(34.0, scale) + sf(10.0, scale);
    let dragging_active = handles.drag_active.get();
    let drag_src = handles.drag_source_idx.get();
    let drag_dst = handles.drag_target_idx.get();

    let list_bounds_cell = handles.up_next_list_bounds.clone();
    let drag_src_cell = handles.drag_source_idx.clone();
    let drag_dst_cell = handles.drag_target_idx.clone();
    let drag_start_cell = handles.drag_start_y.clone();
    let drag_active_cell = handles.drag_active.clone();

    let up_next_hovered_cell = handles.up_next_hovered.clone();
    let up_next_bar_visible = handles.up_next_hovered.get() || handles.up_next_bar_dragging.get();
    let up_next_scrolled = !inline_scroll && (-f32::from(handles.up_next.offset().y)) > 120.0;
    let top_btn_hover_cell = handles.back_to_top_hovered.clone();
    let top_btn_visible = handles.up_next_hovered.get() || handles.back_to_top_hovered.get();
    let scroll_for_top = handles.up_next.clone();
    let notify_top_hover = on_notify.clone();
    let notify_top_click = on_notify.clone();
    let notify_upnext_hover = on_notify.clone();

    let scrollbar = if inline_scroll {
        None
    } else {
        render_v_scrollbar(
            "upnext-v-scrollbar",
            handles.up_next.clone(),
            handles.up_next_bar_bounds.clone(),
            handles.up_next_bar_dragging.clone(),
            None,
            up_next_bar_visible,
            scale,
        )
    };

    let rows_iter = state.queue.tracks.iter().enumerate().skip(start_idx).map(|(idx, track)| {
        let is_current = current_idx == Some(idx);
        let is_dragged = dragging_active && drag_src == Some(idx);
        let show_divider_above = dragging_active
            && drag_dst == Some(idx)
            && drag_src.is_some_and(|src| src > idx);
        let show_divider_below = dragging_active
            && drag_dst == Some(idx)
            && drag_src.is_some_and(|src| src < idx);
        let is_saved = state.saved_track_ids.contains(&track.id);
        let cover = track
            .thumbnail_url
            .as_deref()
            .and_then(|u| state.get_image(u));

        let track_for_menu = track.clone();
        let title_for_menu = track.title.clone();
        let entity_for_menu = state_entity.clone();
        let menu_cb = on_open_menu.clone();
        let open_upnext_menu: Rc<dyn Fn(gpui::Point<Pixels>, &mut App) + 'static> =
            Rc::new(move |position, cx| {
                let mut items = Vec::new();
                if !is_current {
                    let e = entity_for_menu.clone();
                    items.push(ContextMenuItem {
                        label: "Play Next".into(),
                        on_click: Box::new(move |cx| {
                            e.update(cx, |s, cx| {
                                s.play_next_from_queue(idx, cx);
                            });
                        }),
                    });
                }
                {
                    let e = entity_for_menu.clone();
                    let tr = track_for_menu.clone();
                    items.push(ContextMenuItem {
                        label: if is_saved {
                            "Remove from Saved".into()
                        } else {
                            "Save Song".into()
                        },
                        on_click: Box::new(move |cx| {
                            e.update(cx, |s, cx| {
                                s.toggle_save_track(tr.clone(), cx);
                            });
                        }),
                    });
                }
                append_playlist_menu_items(&mut items, &entity_for_menu, &track_for_menu, cx);
                {
                    let e = entity_for_menu.clone();
                    items.push(ContextMenuItem {
                        label: "Remove from Queue".into(),
                        on_click: Box::new(move |cx| {
                            e.update(cx, |s, cx| {
                                s.remove_queue_track(idx, cx);
                            });
                        }),
                    });
                }
                menu_cb(
                    ContextMenuRequest {
                        title: title_for_menu.clone(),
                        position,
                        items,
                    },
                    cx,
                );
            });
        let open_upnext_menu_row = open_upnext_menu.clone();

        let src_down = drag_src_cell.clone();
        let dst_down = drag_dst_cell.clone();
        let start_down = drag_start_cell.clone();
        let active_down = drag_active_cell.clone();

        let row_id = format!("upnext-row-{idx}-{}", track.id);
        let base_bg = if is_current {
            theme::active_pill()
        } else {
            theme::glass_surface()
        };

        let row = div()
            .id(SharedString::from(row_id.clone()))
            .relative()
            .flex_none()
            .w_full()
            .h(s(70.0, scale))
            .px(s(13.0, scale))
            .rounded(s(6.0, scale))
            .when(is_dragged, |el| el.opacity(0.45))
            .border_1()
            .border_color(theme::glass_border())
            .cursor_pointer()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(s(10.0, scale))
            .on_mouse_down(MouseButton::Left, move |event, _, _| {
                src_down.set(Some(idx));
                dst_down.set(Some(idx));
                start_down.set(f32::from(event.position.y));
                active_down.set(false);
            })
            .on_mouse_down(MouseButton::Right, move |event, _, cx| {
                cx.stop_propagation();
                open_upnext_menu_row(event.position, cx);
            });
        let row_el = theme::apply_smooth_hover(row, row_id, base_bg, theme::glass_surface_hover())
            .when(show_divider_above, |el| {
                el.child(
                    div()
                        .absolute()
                        .left(s(4.0, scale))
                        .right(s(4.0, scale))
                        .top(if idx == start_idx {
                            px(0.0)
                        } else {
                            s(-6.0, scale)
                        })
                        .h(s(2.0, scale))
                        .rounded(s(1.0, scale))
                        .bg(rgba(0xC8D0FF88)),
                )
            })
            .when(show_divider_below, |el| {
                el.child(
                    div()
                        .absolute()
                        .left(s(4.0, scale))
                        .right(s(4.0, scale))
                        .bottom(s(-6.0, scale))
                        .h(s(2.0, scale))
                        .rounded(s(1.0, scale))
                        .bg(rgba(0xC8D0FF88)),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(s(12.0, scale))
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex_none()
                            .size(s(50.0, scale))
                            .rounded(s(4.0, scale))
                            .bg(theme::glass_surface())
                            .overflow_hidden()
                            .when_some(cover, |el, render_img| {
                                el.child(
                                    img(render_img)
                                        .size_full()
                                        .object_fit(ObjectFit::Cover),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(0.0))
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .child(
                                div()
                                    .text_size(s(18.0, scale))
                                    .line_height(relative(1.15))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::text_primary())
                                    .truncate()
                                    .child(track.title.clone()),
                            )
                            .child(
                                div()
                                    .text_size(s(14.0, scale))
                                    .line_height(relative(1.15))
                                    .text_color(theme::text_secondary())
                                    .truncate()
                                    .child(track.artist.clone()),
                            ),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(s(8.0, scale))
                    .child(
                        div()
                            .text_size(s(14.0, scale))
                            .text_color(theme::text_muted())
                            .child(format_duration(track.duration_secs)),
                    )
                    .child({
                        let more_id = format!("upnext-more-{idx}");
                        let btn = div()
                            .id(SharedString::from(more_id.clone()))
                            .size(s(28.0, scale))
                            .rounded(s(14.0, scale))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .tooltip(move |_, cx| {
                                theme::TooltipPill::build("Queue options", scale, cx)
                            })
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            });
                        theme::apply_smooth_hover(
                            btn,
                            more_id,
                            theme::transparent(),
                            theme::active_pill(),
                        )
                            .on_click(move |event, _, cx| {
                                cx.stop_propagation();
                                open_upnext_menu(event.position(), cx);
                            })
                            .child(
                                svg()
                                    .path("icons/more.svg")
                                    .size(s(16.0, scale))
                                    .text_color(theme::text_secondary()),
                            )
                    }),
            );
        if sep_before_first_radio && idx == playlist_end_idx {
            div()
                .flex()
                .flex_col()
                .gap(s(10.0, scale))
                .child(render_queue_radio_separator(
                    state_entity,
                    radio_enabled,
                    true,
                    scale,
                ))
                .child(row_el)
                .into_any_element()
        } else {
            row_el.into_any_element()
        }
    });

    div()
        .id("expanded-upnext-container")
        .relative()
        .when(!inline_scroll, |el| el.size_full())
        .when(inline_scroll, |el| el.w_full())
        .flex()
        .flex_row()
        .gap(s(8.0, scale))
        .on_hover(move |hovered, _, cx| {
            if up_next_hovered_cell.replace(*hovered) != *hovered {
                notify_upnext_hover(cx);
            }
        })
        .on_mouse_move({
            let list_bounds = list_bounds_cell.clone();
            let src_cell = drag_src_cell.clone();
            let dst_cell = drag_dst_cell.clone();
            let start_cell = drag_start_cell.clone();
            let active_cell = drag_active_cell.clone();
            let scroll = handles.up_next.clone();
            let notify = on_notify.clone();
            move |event, _, cx| {
                if !event.dragging() || src_cell.get().is_none() {
                    return;
                }
                let dist = (f32::from(event.position.y) - start_cell.get()).abs();
                if !active_cell.get() && dist > 6.0 {
                    active_cell.set(true);
                }
                if active_cell.get()
                    && let Some(bounds) = list_bounds.get()
                {
                    let scroll_y = if inline_scroll {
                        0.0
                    } else {
                        (-f32::from(scroll.offset().y)).max(0.0)
                    };
                    let raw_rel_y = f32::from(event.position.y) - f32::from(bounds.origin.y) + scroll_y;
                    let rel_y = if sep_at_top {
                        (raw_rel_y - sep_pitch).max(0.0)
                    } else if sep_before_first_radio {
                        let boundary_y = (playlist_end_idx - start_idx) as f32 * row_pitch;
                        if raw_rel_y > boundary_y {
                            (raw_rel_y - sep_pitch).max(boundary_y)
                        } else {
                            raw_rel_y
                        }
                    } else {
                        raw_rel_y
                    };
                    let visual_target = ((rel_y / row_pitch).floor().max(0.0) as usize)
                        .min(visible_len.saturating_sub(1));
                    let target = start_idx + visual_target;
                    if dst_cell.get() != Some(target) {
                        dst_cell.set(Some(target));
                        notify(cx);
                    }
                }
            }
        })
        .on_mouse_up(MouseButton::Left, {
            let src_cell = drag_src_cell.clone();
            let dst_cell = drag_dst_cell.clone();
            let active_cell = drag_active_cell.clone();
            let entity = state_entity.clone();
            let notify = on_notify.clone();
            move |_, _, cx| {
                let was_drag = active_cell.replace(false);
                let src = src_cell.take();
                let dst = dst_cell.take();
                if was_drag {
                    if let (Some(s), Some(d)) = (src, dst)
                        && s != d
                    {
                        entity.update(cx, |st, cx| st.move_queue_track(s, d, cx));
                    } else {
                        notify(cx);
                    }
                } else if let Some(idx) = src {
                    entity.update(cx, |st, cx| st.jump_queue(idx, cx));
                }
            }
        })
        .on_mouse_up_out(MouseButton::Left, {
            let src_cell = drag_src_cell.clone();
            let dst_cell = drag_dst_cell.clone();
            let active_cell = drag_active_cell.clone();
            move |_, _, cx| {
                let was_drag = active_cell.replace(false);
                src_cell.take();
                dst_cell.take();
                if was_drag {
                    on_notify(cx);
                }
            }
        })
        .child(if inline_scroll {
            div()
                .flex_1()
                .min_w_0()
                .relative()
                .flex()
                .flex_col()
                .gap(s(10.0, scale))
                .when(sep_at_top, |el| {
                    el.child(render_queue_radio_separator(
                        state_entity,
                        radio_enabled,
                        true,
                        scale,
                    ))
                })
                .children(rows_iter)
                .when(sep_at_bottom, |el| {
                    el.child(render_queue_radio_separator(
                        state_entity,
                        radio_enabled,
                        false,
                        scale,
                    ))
                })
                .child(
                    canvas(
                        move |bounds, _, _| {
                            list_bounds_cell.set(Some(bounds));
                        },
                        |_, _, _, _| {},
                    )
                    .size_full()
                    .absolute()
                    .inset_0(),
                )
        } else {
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .relative()
                .child(
                    div()
                        .id("expanded-upnext-scroll")
                        .track_scroll(&handles.up_next)
                        .size_full()
                        .overflow_y_scroll()
                        .on_scroll_wheel(|_, window, _| {
                            window.refresh();
                        })
                        .flex()
                        .flex_col()
                        .gap(s(10.0, scale))
                        .when(sep_at_top, |el| {
                            el.child(render_queue_radio_separator(
                                state_entity,
                                radio_enabled,
                                true,
                                scale,
                            ))
                        })
                        .children(rows_iter)
                        .when(sep_at_bottom, |el| {
                            el.child(render_queue_radio_separator(
                                state_entity,
                                radio_enabled,
                                false,
                                scale,
                            ))
                        }),
                )
                .child(
                    canvas(
                        move |bounds, _, _| {
                            list_bounds_cell.set(Some(bounds));
                        },
                        |_, _, _, _| {},
                    )
                    .size_full()
                    .absolute()
                    .inset_0(),
                )
        })
        .when_some(scrollbar, |row, sb| row.child(sb))
        .when(up_next_scrolled, |row| {
            row.child(render_back_to_top_button(
                "upnext-back-to-top",
                "upnext-back-to-top-op",
                top_btn_visible,
                s(16.0, scale),
                scale,
                top_btn_hover_cell,
                notify_top_hover,
                notify_top_click,
                scroll_for_top,
            ))
        })
        .into_any_element()
}

fn render_queue_radio_separator(
    state_entity: &Entity<EchoState>,
    radio_enabled: bool,
    has_radio_tracks: bool,
    scale: f32,
) -> AnyElement {
    let label = if !radio_enabled {
        "AUTOPLAY · OFF"
    } else if has_radio_tracks {
        "AUTOPLAY · RECOMMENDED"
    } else {
        "AUTOPLAY RADIO"
    };
    let toggle_label = if radio_enabled {
        "Radio: On"
    } else {
        "Radio: Off"
    };

    div()
        .w_full()
        .h(s(34.0, scale))
        .flex()
        .flex_row()
        .items_center()
        .gap(s(10.0, scale))
        .child(div().flex_1().h(px(1.0)).bg(theme::glass_border()))
        .child(
            div()
                .flex_none()
                .text_size(s(10.5, scale))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if radio_enabled {
                    theme::text_secondary()
                } else {
                    theme::text_muted()
                })
                .child(label),
        )
        .child({
            let st = state_entity.clone();
            let btn = div()
                .id("upnext-radio-toggle")
                .flex_none()
                .px(s(10.0, scale))
                .py(s(4.0, scale))
                .rounded(s(12.0, scale))
                .border_1()
                .border_color(if radio_enabled {
                    theme::glass_rim_border()
                } else {
                    theme::glass_border()
                })
                .cursor_pointer()
                .text_size(s(11.0, scale))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if radio_enabled {
                    theme::text_primary()
                } else {
                    theme::text_secondary()
                })
                .tooltip(move |_, cx| {
                    theme::TooltipPill::build(
                        "Toggle recommended radio tracks after playlist ends",
                        scale,
                        cx,
                    )
                })
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    st.update(cx, |s, cx| s.toggle_radio(cx));
                })
                .child(toggle_label);
            theme::apply_smooth_button_bg(
                btn,
                "upnext-radio-toggle",
                radio_enabled,
                theme::glass_surface(),
                theme::active_pill(),
                theme::glass_surface_hover(),
            )
        })
        .child(div().flex_1().h(px(1.0)).bg(theme::glass_border()))
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_back_to_top_button(
    id: &'static str,
    op_key: &'static str,
    visible: bool,
    bottom_offset: Pixels,
    scale: f32,
    hover_cell: Rc<Cell<bool>>,
    notify_hover: Rc<dyn Fn(&mut App) + 'static>,
    notify_click: Rc<dyn Fn(&mut App) + 'static>,
    scroll_handle: ScrollHandle,
) -> AnyElement {
    let top_op = motion::spring(op_key, if visible { 1.0 } else { 0.0 }, MotionProfile::Hover)
        .clamp(0.0, 1.0);
    let hov_t = motion::hover_progress(id);
    let bg = motion::lerp_rgba(rgba(0x141022CC), theme::active_pill(), hov_t);
    div()
        .id(id)
        .occlude()
        .absolute()
        .bottom(bottom_offset)
        .right(s(22.0, scale))
        .size(s(38.0, scale))
        .rounded(s(19.0, scale))
        .bg(bg)
        .border_1()
        .border_color(theme::glass_rim_border())
        .shadow(vec![theme::subtle_nav_shadow(scale)])
        .opacity(top_op)
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_center()
        .tooltip(move |_, cx| theme::TooltipPill::build("Back to top", scale, cx))
        .on_hover(move |hovered, window, cx| {
            motion::set_hovered(id, *hovered, window);
            if hover_cell.replace(*hovered) != *hovered {
                notify_hover(cx);
            }
        })
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            scroll_handle.set_offset(point(px(0.0), px(0.0)));
            window.refresh();
            notify_click(cx);
        })
        .child(
            svg()
                .path("icons/chevron-up.svg")
                .size(s(18.0, scale))
                .text_color(theme::text_primary()),
        )
        .into_any_element()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RowAlign {
    Left,
    Center,
    Right,
}

#[derive(Clone)]
enum SweepMode {
    Word {
        word_spans: Vec<(usize, usize, u64, u64)>,
        pos_ms: f64,
    },
    Line {
        frac: f32,
    },
}

#[derive(Clone)]
enum BlockFill {
    Inactive(f32),
    Crossfade {
        from_a: f32,
        to_a: f32,
        t: f32,
    },
    Sweep {
        unswept_alpha: f32,
        bright_alpha: f32,
        mode: SweepMode,
    },
}

#[derive(Clone, Copy)]
struct PaintParams {
    align: RowAlign,
    base_font_f: f32,
    base_line_h_f: f32,
    paint_scale: f32,
    blur_px: f32,
    dist_abs: usize,
    stagger_dy: f32,
    glow: bool,
    glow_alpha: f32,
    glow_radius: f32,
    lift_px: f32,
    word_push: bool,
    stylized: bool,
    letter_wave: bool,
    wave_elapsed: f32,
    ui_scale: f32,
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if (edge1 - edge0).abs() < 1e-6 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn reset_lyrics_viewport(handles: &mut ExpandedScrollHandles) {
    handles.lyrics.set_offset(point(px(0.0), px(0.0)));
    handles.last_auto_scrolled_line = None;
    handles.line_transition_idx = None;
    handles.prev_active_idx = None;
    handles.scroll_tween = None;
    handles.scroll_focus_idx = None;
    handles.lyric_layouts.clear();
    handles.lyric_layout_key = None;
    handles.lyric_line_content.borrow_mut().clear();
    handles.line_activated_at.clear();
    handles.smooth_pos_ms = 0.0;
    handles.smooth_pos_at = Instant::now();
}

#[allow(clippy::too_many_arguments)]
fn ensure_locked_layouts(
    handles: &mut ExpandedScrollHandles,
    data: &LyricsData,
    base_font_f: f32,
    bg_font_f: f32,
    wrap_w: f32,
    text_font: &gpui::Font,
    bg_font: &gpui::Font,
    window: &Window,
) {
    let key = (
        base_font_f.to_bits(),
        wrap_w.round() as u32,
        data.lines.len(),
        data.lines.as_ptr() as usize,
    );
    if handles.lyric_layout_key == Some(key) {
        return;
    }
    handles.lyric_layout_key = Some(key);
    handles.lyric_layouts.clear();
    let max_w = px(wrap_w);
    let base_px = px(base_font_f);
    let bg_px = px(bg_font_f);
    for (idx, line) in data.lines.iter().enumerate() {
        let rows = wrap_text_rows(&line.text, text_font, base_px, max_w, window);
        let bg_display = line.background_text.as_ref().map(|bg| {
            if bg.starts_with('(') && bg.ends_with(')') {
                bg.clone()
            } else {
                format!("({bg})")
            }
        });
        let bg_rows = bg_display
            .as_deref()
            .map(|txt| wrap_text_rows(txt, bg_font, bg_px, max_w, window))
            .unwrap_or_default();
        handles.lyric_layouts.insert(
            idx,
            LockedLayout {
                rows,
                bg_rows,
                bg_display,
            },
        );
    }
}

fn step_lyrics_scroll(
    handles: &mut ExpandedScrollHandles,
    focus_idx: Option<usize>,
    sync_kind: SyncKind,
    cfg: &LyricsSettings,
    motion: &ThemeMotion,
    adj_pos_ms: u64,
    dur_ms: u64,
) -> Option<(f32, f32, f32, CubicBezier)> {
    if handles.lyrics_manual_scroll.get() {
        handles.scroll_tween = None;
        return None;
    }

    if let Some(idx) = focus_idx {
        let desired = if let (Some(vp), Some(&(top, h))) = (
            handles.lyrics_viewport_bounds.get(),
            handles.lyric_line_content.borrow().get(&idx),
        ) {
            let max_y = f32::from(handles.lyrics.max_offset().height).max(0.0);
            let vp_h_actual = f32::from(vp.size.height);
            Some((top + h * 0.5 - motion.anchor * vp_h_actual).clamp(0.0, max_y))
        } else {
            None
        };

        let cur_y = (-f32::from(handles.lyrics.offset().y)).max(0.0);
        if handles.scroll_focus_idx != Some(idx) {
            handles.scroll_focus_idx = Some(idx);
            if let Some(to_y) = desired {
                if (to_y - cur_y).abs() > 1.0 {
                    handles.scroll_tween = Some(ScrollTween {
                        from_y: cur_y,
                        to_y,
                        started: Instant::now(),
                        duration_ms: motion.scroll_ms,
                        curve: motion.scroll_curve,
                    });
                } else {
                    handles.scroll_tween = None;
                }
            } else if handles.last_auto_scrolled_line != Some(idx) {
                handles.last_auto_scrolled_line = Some(idx);
                handles.lyrics.scroll_to_item(idx);
            }
        } else if let Some(to_y) = desired {
            if let Some(tw) = handles.scroll_tween.as_ref() {
                if (to_y - tw.to_y).abs() > 1.0 {
                    handles.scroll_tween = Some(ScrollTween {
                        from_y: cur_y,
                        to_y,
                        started: Instant::now(),
                        duration_ms: motion.scroll_ms,
                        curve: motion.scroll_curve,
                    });
                }
            } else if (to_y - cur_y).abs() > 1.5 {
                handles.scroll_tween = Some(ScrollTween {
                    from_y: cur_y,
                    to_y,
                    started: Instant::now(),
                    duration_ms: motion.scroll_ms,
                    curve: motion.scroll_curve,
                });
            }
        }
    } else if sync_kind == SyncKind::Plain && cfg.auto_scroll_unsynced && dur_ms > 0 {
        let max_y = f32::from(handles.lyrics.max_offset().height).max(0.0);
        if max_y > 1.0 {
            let cur_y = (-f32::from(handles.lyrics.offset().y)).max(0.0);
            let frac = (adj_pos_ms as f32 / dur_ms as f32).clamp(0.0, 1.0);
            let target_y = frac * max_y;
            if (target_y - cur_y).abs() > 1.5 {
                let step_y = cur_y + (target_y - cur_y) * 0.12;
                handles.lyrics.set_offset(point(px(0.0), px(-step_y)));
            }
        }
        return None;
    } else if sync_kind != SyncKind::Plain {
        handles.scroll_focus_idx = None;
        handles.scroll_tween = None;
        let cur_y = (-f32::from(handles.lyrics.offset().y)).max(0.0);
        if cur_y > 1.0 {
            handles.lyrics.set_offset(point(px(0.0), px(0.0)));
        }
        return None;
    }

    if let Some(tw) = handles.scroll_tween.as_ref() {
        let elapsed_ms = tw.started.elapsed().as_secs_f32() * 1000.0;
        let dur = tw.duration_ms.max(1.0);
        let t = (elapsed_ms / dur).clamp(0.0, 1.0);
        let eased = tw.curve.ease(t);
        let next_y = tw.from_y + (tw.to_y - tw.from_y) * eased;
        handles.lyrics.set_offset(point(px(0.0), px(-next_y)));
        if t < 1.0 {
            return Some((elapsed_ms, dur, tw.to_y - tw.from_y, tw.curve));
        }
        handles.scroll_tween = None;
    }
    None
}

fn render_intro_note_row(
    first_start_ms: u64,
    smooth_pos_ms: f64,
    wave_elapsed: f32,
    center: bool,
    scale: f32,
) -> (AnyElement, bool) {
    let first_f = first_start_ms.max(1) as f64;
    let (fill_frac, opacity, fading) = if smooth_pos_ms < first_f {
        let raw = (smooth_pos_ms / first_f).clamp(0.0, 1.0) as f32;
        let frac = (raw * 0.85 + (raw * raw * (3.0 - 2.0 * raw)) * 0.15).clamp(0.0, 1.0);
        (frac, 1.0f32, false)
    } else {
        let fade_t = ((smooth_pos_ms - first_f) as f32 / 300.0).clamp(0.0, 1.0);
        let opacity = 1.0 - fade_t * fade_t * (3.0 - 2.0 * fade_t);
        (1.0, opacity, fade_t < 1.0)
    };
    let icon_size = sf(28.0, scale);
    let slices: usize = 14;
    let slice_w = icon_size / slices as f32;
    let wave_amp = if fill_frac > 0.02 && fill_frac < 0.98 {
        icon_size * 0.075 * (fill_frac * (1.0 - fill_frac) * 4.0).sqrt()
    } else {
        0.0
    };

    let el = div()
        .flex_none()
        .w_full()
        .h(s(44.0, scale))
        .px(s(10.0, scale))
        .flex()
        .items_center()
        .when(center, |el| el.justify_center())
        .when(!center, |el| el.justify_start())
        .child(
            div()
                .relative()
                .size(px(icon_size))
                .opacity(opacity)
                .child(
                    svg()
                        .path("icons/music-note.svg")
                        .size(px(icon_size))
                        .text_color(white_alpha(0.28)),
                )
                .children((0..slices).map(|i| {
                    let x = i as f32 * slice_w;
                    let u = (i as f32 + 0.5) / slices as f32;
                    let wave_y = wave_amp
                        * ((u * std::f32::consts::TAU * 1.35 - wave_elapsed * 4.2).sin()
                            + 0.35
                                * (u * std::f32::consts::TAU * 2.5 + wave_elapsed * 2.6).cos());
                    let slice_h = (icon_size * fill_frac + wave_y).clamp(0.0, icon_size);
                    div()
                        .absolute()
                        .bottom_0()
                        .left(px(x))
                        .w(px(slice_w + 0.6))
                        .h(px(slice_h))
                        .overflow_hidden()
                        .child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left(px(-x))
                                .size(px(icon_size))
                                .child(
                                    svg()
                                        .path("icons/music-note.svg")
                                        .size(px(icon_size))
                                        .text_color(white_alpha(1.0)),
                                ),
                        )
                })),
        )
        .into_any_element();
    (el, fading)
}

#[allow(clippy::too_many_arguments)]
fn render_lyrics(
    state_entity: &Entity<EchoState>,
    handles: &mut ExpandedScrollHandles,
    pos_ms: u64,
    dur_ms: u64,
    on_notify: Rc<dyn Fn(&mut App) + 'static>,
    scale: f32,
    is_mobile: bool,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let state = state_entity.read(cx);
    let current_id = state.current_track().map(|t| t.id.clone());
    let is_loading = matches!(state.lyrics, LoadState::Loading);
    if handles.lyrics_track_id != current_id || is_loading {
        if handles.lyrics_track_id != current_id {
            handles.lyrics_track_id = current_id.clone();
            handles.lyrics_manual_scroll.set(false);
        }
        reset_lyrics_viewport(handles);
    }

    let loaded_source = match &state.lyrics {
        LoadState::Loaded(data) => Some(data.source),
        _ => None,
    };

    let vp_h_est = handles
        .lyrics_viewport_bounds
        .get()
        .map(|b| f32::from(b.size.height))
        .filter(|&h| h > 120.0)
        .unwrap_or_else(|| {
            let win_h = f32::from(window.viewport_size().height).max(400.0);
            if is_mobile {
                (win_h - sf(92.0, scale)).max(240.0)
            } else {
                (win_h - sf(160.0, scale)).max(240.0)
            }
        });
    let popover_max_h = (vp_h_est - sf(72.0, scale)).max(sf(180.0, scale));

    if current_id.is_none() {
        let placeholder = div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .text_size(s(16.0, scale))
            .text_color(theme::text_secondary())
            .child("Play a track to load synchronized lyrics.")
            .into_any_element();
        if !is_mobile {
            return placeholder;
        }
        return div()
            .size_full()
            .relative()
            .child(placeholder)
            .child(render_lyrics_top_bar(
                state_entity,
                handles,
                is_mobile,
                false,
                None,
                popover_max_h,
                on_notify,
                scale,
                cx,
            ))
            .into_any_element();
    }

    let cfg = state.lyrics_settings.clone();
    let adj_pos_ms = (pos_ms as i64 + cfg.offset_ms).max(0) as u64;
    let now = Instant::now();
    let dt_s = now
        .duration_since(handles.smooth_pos_at)
        .as_secs_f64()
        .clamp(0.0, 0.05);
    handles.smooth_pos_at = now;
    let target_pos = adj_pos_ms as f64;
    if !state.is_playing || (target_pos - handles.smooth_pos_ms).abs() > 180.0 {
        handles.smooth_pos_ms = target_pos;
    } else {
        let predicted = handles.smooth_pos_ms + dt_s * 1000.0;
        let diff = target_pos - predicted;
        handles.smooth_pos_ms = (predicted + diff * (dt_s * 10.0).min(1.0)).max(0.0);
    }
    let smooth_pos_ms = handles.smooth_pos_ms;
    let center = cfg.align == LyricsAlign::Center;
    let wave_elapsed = handles.wave_start.elapsed().as_secs_f32();

    let body = match &state.lyrics {
        LoadState::Loading => div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .text_size(s(18.0, scale))
            .text_color(theme::text_secondary())
            .child("Loading Better Lyrics...")
            .into_any_element(),
        LoadState::Idle | LoadState::Error(_) => {
            let is_err = matches!(&state.lyrics, LoadState::Error(_));
            let headline = match &state.lyrics {
                LoadState::Error(msg) => msg.clone(),
                _ => "No synchronized lyrics found for this track.".to_string(),
            };
            let picker_open = handles.lyrics_picker_open.get();
            let picker_toggle_cell = handles.lyrics_picker_open.clone();
            let karaoke_pop_reset = handles.karaoke_popover_open.clone();
            let suppress_picker_down = handles.suppress_next_picker_click.clone();
            let suppress_picker_click = handles.suppress_next_picker_click.clone();
            let notify_picker = on_notify.clone();

            div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .px(s(16.0, scale))
                .gap(s(12.0, scale))
                .child(
                    div()
                        .text_size(s(if is_err { 15.0 } else { 18.0 }, scale))
                        .text_color(if is_err {
                            theme::text_primary()
                        } else {
                            theme::text_secondary()
                        })
                        .text_center()
                        .child(headline),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .justify_center()
                        .gap(s(8.0, scale))
                        .child({
                            let btn = div()
                                .id("lyrics-retry-idle")
                                .px(s(16.0, scale))
                                .py(s(8.0, scale))
                                .rounded(s(16.0, scale))
                                .border_1()
                                .border_color(theme::glass_border())
                                .cursor_pointer()
                                .text_size(s(13.5, scale))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_primary())
                                .on_click({
                                    let entity = state_entity.clone();
                                    move |_, _, cx| entity.update(cx, |s, cx| s.retry_lyrics(cx))
                                })
                                .child("Refresh Lyrics");
                            theme::apply_smooth_hover(
                                btn,
                                "lyrics-retry-idle",
                                theme::glass_surface(),
                                theme::active_pill(),
                            )
                        })
                        .child({
                            let btn = div()
                                .id("lyrics-find-libraries-btn")
                                .px(s(14.0, scale))
                                .py(s(8.0, scale))
                                .rounded(s(16.0, scale))
                                .border_1()
                                .border_color(if picker_open {
                                    theme::glass_rim_border()
                                } else {
                                    theme::glass_border()
                                })
                                .cursor_pointer()
                                .text_size(s(13.5, scale))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_primary())
                                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                    cx.stop_propagation();
                                    suppress_picker_down.set(picker_open);
                                })
                                .on_click(move |_, _, cx| {
                                    if suppress_picker_click.replace(false) {
                                        picker_toggle_cell.set(false);
                                        notify_picker(cx);
                                        return;
                                    }
                                    let next = !picker_toggle_cell.get();
                                    picker_toggle_cell.set(next);
                                    if next {
                                        karaoke_pop_reset.set(false);
                                    }
                                    notify_picker(cx);
                                })
                                .child(if picker_open {
                                    "Hide Libraries"
                                } else {
                                    "Find in Libraries"
                                });
                            theme::apply_smooth_button_bg(
                                btn,
                                "lyrics-find-libraries-btn",
                                picker_open,
                                theme::glass_surface(),
                                theme::active_pill(),
                                theme::glass_surface_hover(),
                            )
                        }),
                )
                .when(picker_open, |col| {
                    col.child(render_lyrics_library_picker(
                        "idle-lyrics-picker",
                        state_entity,
                        handles,
                        None,
                        (popover_max_h * 0.72).max(sf(180.0, scale)),
                        on_notify.clone(),
                        scale,
                        cx,
                    ))
                })
                .into_any_element()
        }
        LoadState::Loaded(data) => {
            let motion = lyrics_motion::theme_motion(cfg.theme);
            let active_set = lyrics_motion::compute_active(data, adj_pos_ms);
            let focus_idx = active_set.focus;

            if focus_idx != handles.line_transition_idx {
                handles.prev_active_idx = handles.line_transition_idx;
                handles.line_transition_idx = focus_idx;
                handles.line_transition_at = Instant::now();
            }
            handles
                .line_activated_at
                .retain(|k, _| active_set.active.binary_search(k).is_ok());
            for &a_idx in &active_set.active {
                handles
                    .line_activated_at
                    .entry(a_idx)
                    .or_insert_with(Instant::now);
            }

            let focus_dur_s = (motion.focus_ms / 1000.0).max(0.001);
            let focus_raw =
                (handles.line_transition_at.elapsed().as_secs_f32() / focus_dur_s).clamp(0.0, 1.0);
            let focus_eased = motion.focus_curve.ease(focus_raw);
            let focus_transition_running = focus_raw < 1.0 && handles.prev_active_idx.is_some();

            let vp_bounds_now = handles.lyrics_viewport_bounds.get();
            let vp_h = vp_bounds_now
                .map(|b| f32::from(b.size.height))
                .unwrap_or(520.0);
            let avail_w = vp_bounds_now
                .map(|b| (f32::from(b.size.width) - sf(24.0, scale)).max(220.0))
                .unwrap_or_else(|| sf(560.0, scale));

            let base_font_f = sf(cfg.font_size, scale);
            let bg_font_f = sf((cfg.font_size * 0.60).max(13.0), scale);
            let text_font = font(theme::FONT_FAMILY).bold();
            let mut bg_font = font(theme::FONT_FAMILY);
            bg_font.weight = FontWeight::MEDIUM;
            let push_headroom = if cfg.stylized_animations && motion.word_push {
                0.18 * base_font_f
            } else {
                0.0
            };
            let wrap_w = (avail_w / motion.active_scale.max(1.0) - push_headroom).max(160.0);

            ensure_locked_layouts(
                handles,
                data,
                base_font_f,
                bg_font_f,
                wrap_w,
                &text_font,
                &bg_font,
                window,
            );

            let scroll_stagger = step_lyrics_scroll(
                handles,
                focus_idx,
                data.sync_kind,
                &cfg,
                &motion,
                adj_pos_ms,
                dur_ms,
            );
            let cur_scroll_y = (-f32::from(handles.lyrics.offset().y)).max(0.0);
            let bottom_pad = px((vp_h * (1.0 - motion.anchor)).max(120.0));

            let show_intro_note = data.sync_kind != SyncKind::Plain
                && data.lines.first().is_some_and(|l| l.start_ms >= 2000);
            let (intro_row, intro_fading) = if show_intro_note {
                let (el, fading) = render_intro_note_row(
                    data.lines[0].start_ms,
                    smooth_pos_ms,
                    wave_elapsed,
                    center,
                    scale,
                );
                (Some(el), fading)
            } else {
                (None, false)
            };

            let mut any_crossfade_running = intro_fading;
            if !motion.sweep && motion.crossfade_ms > 0.0 {
                for &a_idx in &active_set.active {
                    if let Some(t0) = handles.line_activated_at.get(&a_idx)
                        && t0.elapsed().as_secs_f32() * 1000.0 < motion.crossfade_ms
                    {
                        any_crossfade_running = true;
                        break;
                    }
                }
            }

            let lyrics_bar_visible =
                handles.lyrics_hovered.get() || handles.lyrics_bar_dragging.get();
            let scrollbar_el = render_v_scrollbar(
                "lyrics-v-scrollbar",
                handles.lyrics.clone(),
                handles.lyrics_bar_bounds.clone(),
                handles.lyrics_bar_dragging.clone(),
                Some(handles.lyrics_manual_scroll.clone()),
                lyrics_bar_visible,
                scale,
            )
            .unwrap_or_else(|| div().flex_none().w(s(12.0, scale)).h_full().into_any_element());

            let manual_scrolled = handles.lyrics_manual_scroll.get();
            let vp_bounds_cell = handles.lyrics_viewport_bounds.clone();
            let lyrics_hover_cell = handles.lyrics_hovered.clone();
            let manual_scroll_wheel = handles.lyrics_manual_scroll.clone();
            let manual_scroll_btn = handles.lyrics_manual_scroll.clone();
            let notify_wheel = on_notify.clone();
            let notify_lyrics_hover = on_notify.clone();
            let notify_resume_hover = on_notify.clone();
            let notify_btn = on_notify.clone();
            let scroll_for_btn = handles.lyrics.clone();
            let vp_for_btn = handles.lyrics_viewport_bounds.clone();
            let content_for_btn = handles.lyric_line_content.clone();
            let resume_hovered = handles.resume_btn_hovered.get();
            let resume_hover_cell = handles.resume_btn_hovered.clone();
            let show_resume_btn = manual_scrolled
                && (data.sync_kind != SyncKind::Plain || cfg.auto_scroll_unsynced);

            let line_elements: Vec<AnyElement> = data
                .lines
                .iter()
                .enumerate()
                .map(|(idx, line)| {
                    let is_active = active_set.active.binary_search(&idx).is_ok();
                    let curr_dist = if is_active {
                        0
                    } else {
                        focus_idx.map_or(idx as isize + 1, |f| idx as isize - f as isize)
                    };
                    let curr_depth = if data.sync_kind == SyncKind::Plain {
                        Depth::new(0.92, 0.0, 1.0)
                    } else {
                        lyrics_motion::depth_for(&motion, curr_dist, cfg.focus_fade)
                    };
                    let prev_depth = if data.sync_kind == SyncKind::Plain {
                        curr_depth
                    } else {
                        let prev_dist = handles.prev_active_idx.map_or(curr_dist, |pf| {
                            if is_active && focus_idx != Some(idx) {
                                0
                            } else {
                                idx as isize - pf as isize
                            }
                        });
                        lyrics_motion::depth_for(&motion, prev_dist, cfg.focus_fade)
                    };
                    let mut depth = prev_depth.lerp(curr_depth, focus_eased);

                    if !is_active
                        && data.sync_kind != SyncKind::Plain
                        && let Some(&(top, h)) = handles.lyric_line_content.borrow().get(&idx)
                    {
                        let vp_y = top + h * 0.5 - cur_scroll_y;
                        let y_frac = (vp_y / vp_h.max(1.0)).clamp(0.0, 1.0);
                        let top_fade = if motion.edge_top > 0.0 {
                            smoothstep(0.0, motion.edge_top, y_frac)
                        } else {
                            1.0
                        };
                        let bot_fade = if motion.edge_bottom < 1.0 {
                            1.0 - smoothstep(motion.edge_bottom, 1.0, y_frac)
                        } else {
                            1.0
                        };
                        depth.alpha *= (top_fade * bot_fade).clamp(0.0, 1.0);
                    }

                    let lead_align = if center {
                        RowAlign::Center
                    } else {
                        RowAlign::Left
                    };
                    let line_align = if line.secondary_voice && !center {
                        RowAlign::Right
                    } else {
                        lead_align
                    };
                    if line.secondary_voice && center {
                        depth.scale *= 0.92;
                        if !is_active {
                            depth.alpha *= 0.90;
                        }
                    }

                    let stagger_dy = if motion.stagger_ms > 0.0
                        && let (Some(f), Some((elapsed_ms, dur_s_ms, delta_y, curve))) =
                            (focus_idx, scroll_stagger)
                        && idx > f
                    {
                        let k = idx - f;
                        if k <= 6 {
                            let delay = k as f32 * motion.stagger_ms;
                            let t_lead = (elapsed_ms / dur_s_ms).clamp(0.0, 1.0);
                            let lag_dur = (dur_s_ms - delay).max(80.0);
                            let t_lag = ((elapsed_ms - delay).max(0.0) / lag_dur).clamp(0.0, 1.0);
                            (curve.ease(t_lead) - curve.ease(t_lag)) * delta_y
                        } else {
                            0.0
                        }
                    } else {
                        0.0
                    };

                    let activated_at = handles.line_activated_at.get(&idx).copied();
                    let empty_layout = LockedLayout::default();
                    let locked = handles
                        .lyric_layouts
                        .get(&idx)
                        .unwrap_or(&empty_layout);

                    let is_timed = data.sync_kind != SyncKind::Plain;
                    let line_start = line.start_ms;
                    let content_map = handles.lyric_line_content.clone();
                    let vp_for_line = handles.lyrics_viewport_bounds.clone();
                    let scroll_for_line = handles.lyrics.clone();
                    let manual_click = handles.lyrics_manual_scroll.clone();

                    div()
                        .id(SharedString::from(format!("lyric-line-{idx}")))
                        .relative()
                        .w_full()
                        .rounded(s(10.0, scale))
                        .px(s(10.0, scale))
                        .py(s(6.0, scale))
                        .flex()
                        .flex_col()
                        .gap(s(4.0, scale))
                        .map(|el| match line_align {
                            RowAlign::Left => el.items_start(),
                            RowAlign::Center => el.items_center(),
                            RowAlign::Right => el.items_end(),
                        })
                        .when(is_timed, |el| {
                            let target_ms = (line_start as i64 - cfg.offset_ms).max(0) as u64;
                            let entity = state_entity.clone();
                            let line_id = format!("lyric-line-{idx}");
                            let clickable = el.cursor_pointer().on_click(move |_, _, cx| {
                                manual_click.set(false);
                                entity.update(cx, |s, cx| {
                                    s.seek_to(Duration::from_millis(target_ms), cx);
                                });
                            });
                            theme::apply_smooth_hover(
                                clickable,
                                line_id,
                                theme::transparent(),
                                theme::glass_surface(),
                            )
                        })
                        .child(
                            canvas(
                                move |bounds, _, _| {
                                    if let Some(vp) = vp_for_line.get() {
                                        let scroll_y = f32::from(scroll_for_line.offset().y);
                                        let top = f32::from(bounds.origin.y)
                                            - f32::from(vp.origin.y)
                                            - scroll_y;
                                        let height = f32::from(bounds.size.height);
                                        content_map.borrow_mut().insert(idx, (top, height));
                                    }
                                },
                                |_, _, _, _| {},
                            )
                            .size_full()
                            .absolute()
                            .inset_0(),
                        )
                        .child(render_lyric_line_text(
                            line,
                            locked,
                            is_active,
                            curr_dist.unsigned_abs(),
                            depth,
                            line_align,
                            stagger_dy,
                            activated_at,
                            &motion,
                            data.sync_kind,
                            adj_pos_ms,
                            smooth_pos_ms,
                            wave_elapsed,
                            base_font_f,
                            bg_font_f,
                            &text_font,
                            &bg_font,
                            &cfg,
                            scale,
                        ))
                        .into_any_element()
                })
                .collect();

            let anim_active = handles.scroll_tween.is_some()
                || focus_transition_running
                || any_crossfade_running;
            if anim_active {
                window.request_animation_frame();
            }

            let anchor_frac = motion.anchor;
            div()
                .id("expanded-lyrics-container")
                .size_full()
                .relative()
                .flex()
                .flex_row()
                .gap(s(8.0, scale))
                .on_hover(move |hovered, _, cx| {
                    if lyrics_hover_cell.replace(*hovered) != *hovered {
                        notify_lyrics_hover(cx);
                    }
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .relative()
                        .child(
                            div()
                                .id("expanded-lyrics-scroll")
                                .track_scroll(&handles.lyrics)
                                .size_full()
                                .overflow_y_scroll()
                                .on_scroll_wheel(move |_, window, cx| {
                                    manual_scroll_wheel.set(true);
                                    window.refresh();
                                    notify_wheel(cx);
                                })
                                .flex()
                                .flex_col()
                                .when(center, |el| el.items_center())
                                .when(!center, |el| el.items_start())
                                .gap(s(cfg.line_gap, scale))
                                .child(div().flex_none().w_full().h(s(12.0, scale)))
                                .when_some(intro_row, |col, row| col.child(row))
                                .children(line_elements)
                                .child(div().flex_none().w_full().h(bottom_pad)),
                        )
                        .child(
                            canvas(
                                move |bounds, _, _| {
                                    vp_bounds_cell.set(Some(bounds));
                                },
                                |_, _, _, _| {},
                            )
                            .size_full()
                            .absolute()
                            .inset_0(),
                        ),
                )
                .when(show_resume_btn, |container| {
                    container.child(
                        div()
                            .absolute()
                            .bottom(s(18.0, scale))
                            .left_0()
                            .right_0()
                            .flex()
                            .justify_center()
                            .child(
                                div()
                                    .id("lyrics-resume-autoscroll")
                                    .occlude()
                                    .px(s(16.0, scale))
                                    .py(s(8.0, scale))
                                    .rounded(s(18.0, scale))
                                    .bg(if resume_hovered {
                                        rgba(0x141022D8)
                                    } else {
                                        theme::glass_surface()
                                    })
                                    .border_1()
                                    .border_color(theme::glass_rim_border())
                                    .shadow(vec![theme::subtle_nav_shadow(scale)])
                                    .cursor_pointer()
                                    .text_size(s(13.0, scale))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::text_primary())
                                    .on_hover(move |hovered, _, cx| {
                                        if resume_hover_cell.replace(*hovered) != *hovered {
                                            notify_resume_hover(cx);
                                        }
                                    })
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .on_click(move |_, _, cx| {
                                        cx.stop_propagation();
                                        manual_scroll_btn.set(false);
                                        if let (Some(idx), Some(vp)) = (focus_idx, vp_for_btn.get())
                                            && let Some(&(top, h)) =
                                                content_for_btn.borrow().get(&idx)
                                        {
                                            let max_y = f32::from(
                                                scroll_for_btn.max_offset().height,
                                            )
                                            .max(0.0);
                                            let target = (top + h * 0.5
                                                - anchor_frac * f32::from(vp.size.height))
                                            .clamp(0.0, max_y);
                                            scroll_for_btn
                                                .set_offset(point(px(0.0), px(-target)));
                                        }
                                        notify_btn(cx);
                                    })
                                    .child("Resume auto-scroll"),
                            ),
                    )
                })
                .child(scrollbar_el)
                .into_any_element()
        }
    };

    let lyrics_t = if motion::current_settings().sleek_curves {
        motion::spring_initial("expanded-lyrics-transition", 1.0, 1.0, MotionProfile::Route)
            .clamp(0.0, 1.0)
    } else {
        1.0
    };
    if lyrics_t < 0.995 {
        window.request_animation_frame();
    }
    let lyrics_dir_f = if handles.transition_dir < 0 { -1.0 } else { 1.0 };

    div()
        .size_full()
        .relative()
        .child(if lyrics_t < 0.995 {
            div()
                .size_full()
                .overflow_hidden()
                .child(
                    div()
                        .size_full()
                        .opacity(lyrics_t)
                        .mt(px(lyrics_dir_f * sf(18.0, scale) * (1.0 - lyrics_t)))
                        .child(body),
                )
                .into_any_element()
        } else {
            body
        })
        .child(render_lyrics_top_bar(
            state_entity,
            handles,
            is_mobile,
            true,
            loaded_source,
            popover_max_h,
            on_notify,
            scale,
            cx,
        ))
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_lyrics_library_picker(
    id_prefix: &'static str,
    state_entity: &Entity<EchoState>,
    handles: &ExpandedScrollHandles,
    active_source: Option<LyricsSource>,
    max_h_px: f32,
    on_notify: Rc<dyn Fn(&mut App) + 'static>,
    scale: f32,
    cx: &App,
) -> AnyElement {
    let state = state_entity.read(cx);
    let palette = state.ambient_palette;
    let angle_deg = state.ambient_angle_deg;
    let attempts = state.lyrics_lookup_attempts.clone();
    let offset_ms = state.lyrics_settings.offset_ms;
    let title_input = handles.lyrics_title_input.as_ref();
    let artist_input = handles.lyrics_artist_input.as_ref();
    let picker_cell = handles.lyrics_picker_open.clone();
    let dismiss_picker_cell = handles.lyrics_picker_open.clone();
    let dismiss_picker_notify = on_notify.clone();
    let body_max_h = (max_h_px - sf(60.0, scale)).max(sf(120.0, scale));

    div()
        .id(SharedString::from(format!("{id_prefix}-card")))
        .occlude()
        .relative()
        .overflow_hidden()
        .w_full()
        .max_w(s(440.0, scale))
        .max_h(px(max_h_px))
        .p(s(12.0, scale))
        .rounded(s(14.0, scale))
        .border_1()
        .border_color(theme::glass_rim_border())
        .shadow(vec![theme::glass_shadow(scale)])
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_mouse_down_out(move |_, _, cx| {
            if dismiss_picker_cell.replace(false) {
                dismiss_picker_notify(cx);
            }
        })
        .flex()
        .flex_col()
        .gap(s(10.0, scale))
        .child(theme::floating_glass_layers(palette, angle_deg, s(14.0, scale)))
        .child(
            div()
                .flex_none()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(s(12.5, scale))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_primary())
                        .child("Find Lyrics in Libraries"),
                )
                .child({
                    let close_cell = picker_cell.clone();
                    let close_notify = on_notify.clone();
                    div()
                        .id(SharedString::from(format!("{id_prefix}-close")))
                        .px(s(8.0, scale))
                        .py(s(3.0, scale))
                        .rounded(s(8.0, scale))
                        .bg(theme::glass_surface())
                        .cursor_pointer()
                        .text_size(s(11.0, scale))
                        .text_color(theme::text_secondary())
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            close_cell.set(false);
                            close_notify(cx);
                        })
                        .child("Close")
                }),
        )
        .child(
            div()
                .id(SharedString::from(format!("{id_prefix}-scroll")))
                .w_full()
                .min_h_0()
                .max_h(px(body_max_h))
                .overflow_y_scroll()
                .on_scroll_wheel(|_, window, _| {
                    window.refresh();
                })
                .pr(s(4.0, scale))
                .flex()
                .flex_col()
                .gap(s(10.0, scale))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(s(6.0, scale))
                        .child({
                            let st = state_entity.clone();
                            let t_in = title_input.cloned();
                            let a_in = artist_input.cloned();
                            let btn = div()
                                .id(SharedString::from(format!("{id_prefix}-try-all")))
                                .px(s(10.0, scale))
                                .py(s(5.0, scale))
                                .rounded(s(10.0, scale))
                                .border_1()
                                .border_color(theme::glass_rim_border())
                                .cursor_pointer()
                                .text_size(s(11.5, scale))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text_primary())
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    let t = t_in
                                        .as_ref()
                                        .map(|e| e.read(cx).value.trim().to_string());
                                    let a = a_in
                                        .as_ref()
                                        .map(|e| e.read(cx).value.trim().to_string());
                                    st.update(cx, |s, cx| s.fetch_lyrics_custom(None, t, a, cx));
                                })
                                .child("Try All");
                            theme::apply_smooth_hover(
                                btn,
                                SharedString::from(format!("{id_prefix}-try-all")),
                                theme::active_pill(),
                                theme::glass_surface_hover(),
                            )
                        })
                        .children(LyricsSource::all().into_iter().map(|src| {
                            let is_active = active_source == Some(src);
                            let status_suffix = attempts
                                .iter()
                                .find(|(s, _)| *s == src)
                                .map(|(_, st)| match st {
                                    LyricsSourceAttemptStatus::Found => " • Found",
                                    LyricsSourceAttemptStatus::NotFound => " • No match",
                                    LyricsSourceAttemptStatus::Error(_) => " • Error",
                                    LyricsSourceAttemptStatus::Skipped => " • Off",
                                })
                                .unwrap_or("");
                            let st = state_entity.clone();
                            let t_in = title_input.cloned();
                            let a_in = artist_input.cloned();
                            let close_cell = picker_cell.clone();
                            let id = SharedString::from(format!("{id_prefix}-src-{src:?}"));
                            let btn = div()
                                .id(id.clone())
                                .px(s(10.0, scale))
                                .py(s(5.0, scale))
                                .rounded(s(10.0, scale))
                                .border_1()
                                .border_color(if is_active {
                                    theme::glass_rim_border()
                                } else {
                                    theme::glass_border()
                                })
                                .cursor_pointer()
                                .text_size(s(11.5, scale))
                                .text_color(theme::text_primary())
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    let t = t_in
                                        .as_ref()
                                        .map(|e| e.read(cx).value.trim().to_string());
                                    let a = a_in
                                        .as_ref()
                                        .map(|e| e.read(cx).value.trim().to_string());
                                    close_cell.set(false);
                                    st.update(cx, |s, cx| {
                                        s.fetch_lyrics_custom(Some(src), t, a, cx)
                                    });
                                })
                                .child(format!("{}{status_suffix}", src.display_name()));
                            theme::apply_smooth_button_bg(
                                btn,
                                id,
                                is_active,
                                theme::glass_surface(),
                                theme::active_pill(),
                                theme::glass_surface_hover(),
                            )
                        })),
                )
                .when_some(title_input.zip(artist_input), |col, (t_ent, a_ent)| {
                    let st = state_entity.clone();
                    let t_ent_btn = t_ent.clone();
                    let a_ent_btn = a_ent.clone();
                    col.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(s(6.0, scale))
                            .child(
                                div()
                                    .text_size(s(11.0, scale))
                                    .text_color(theme::text_muted())
                                    .child("Custom title / artist override:"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(s(6.0, scale))
                                    .child(div().flex_1().min_w_0().child(t_ent.clone()))
                                    .child(div().flex_1().min_w_0().child(a_ent.clone()))
                                    .child({
                                        let id = SharedString::from(format!("{id_prefix}-custom-go"));
                                        let btn = div()
                                            .id(id.clone())
                                            .flex_none()
                                            .px(s(10.0, scale))
                                            .py(s(6.0, scale))
                                            .rounded(s(8.0, scale))
                                            .border_1()
                                            .border_color(theme::glass_rim_border())
                                            .cursor_pointer()
                                            .text_size(s(11.5, scale))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::text_primary())
                                            .on_click(move |_, _, cx| {
                                                cx.stop_propagation();
                                                let t = Some(
                                                    t_ent_btn.read(cx).value.trim().to_string(),
                                                );
                                                let a = Some(
                                                    a_ent_btn.read(cx).value.trim().to_string(),
                                                );
                                                st.update(cx, |s, cx| {
                                                    s.fetch_lyrics_custom(None, t, a, cx);
                                                });
                                            })
                                            .child("Search");
                                        theme::apply_smooth_hover(
                                            btn,
                                            id,
                                            theme::active_pill(),
                                            theme::glass_surface_hover(),
                                        )
                                    }),
                            ),
                    )
                })
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(s(6.0, scale))
                        .pt(s(4.0, scale))
                        .border_t_1()
                        .border_color(theme::glass_border())
                        .child(
                            div()
                                .text_size(s(11.5, scale))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_secondary())
                                .child("Sync Offset"),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(s(6.0, scale))
                                .child({
                                    let st = state_entity.clone();
                                    let id = SharedString::from(format!("{id_prefix}-off-minus"));
                                    let btn = div()
                                        .id(id.clone())
                                        .px(s(8.0, scale))
                                        .py(s(4.0, scale))
                                        .rounded(s(8.0, scale))
                                        .border_1()
                                        .border_color(theme::glass_border())
                                        .cursor_pointer()
                                        .text_size(s(11.0, scale))
                                        .text_color(theme::text_primary())
                                        .on_click(move |_, _, cx| {
                                            cx.stop_propagation();
                                            st.update(cx, |s, cx| {
                                                s.update_lyrics_settings(
                                                    |c| {
                                                        c.offset_ms =
                                                            (c.offset_ms - 250).clamp(-2000, 2000)
                                                    },
                                                    cx,
                                                );
                                            });
                                        })
                                        .child("-0.25s");
                                    theme::apply_smooth_hover(
                                        btn,
                                        id,
                                        theme::glass_surface(),
                                        theme::glass_surface_hover(),
                                    )
                                })
                                .child(
                                    div()
                                        .min_w(s(48.0, scale))
                                        .text_center()
                                        .text_size(s(11.5, scale))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::text_primary())
                                        .child(format!("{:+.2}s", offset_ms as f64 / 1000.0)),
                                )
                                .child({
                                    let st = state_entity.clone();
                                    let id = SharedString::from(format!("{id_prefix}-off-plus"));
                                    let btn = div()
                                        .id(id.clone())
                                        .px(s(8.0, scale))
                                        .py(s(4.0, scale))
                                        .rounded(s(8.0, scale))
                                        .border_1()
                                        .border_color(theme::glass_border())
                                        .cursor_pointer()
                                        .text_size(s(11.0, scale))
                                        .text_color(theme::text_primary())
                                        .on_click(move |_, _, cx| {
                                            cx.stop_propagation();
                                            st.update(cx, |s, cx| {
                                                s.update_lyrics_settings(
                                                    |c| {
                                                        c.offset_ms =
                                                            (c.offset_ms + 250).clamp(-2000, 2000)
                                                    },
                                                    cx,
                                                );
                                            });
                                        })
                                        .child("+0.25s");
                                    theme::apply_smooth_hover(
                                        btn,
                                        id,
                                        theme::glass_surface(),
                                        theme::glass_surface_hover(),
                                    )
                                })
                                .when(offset_ms != 0, |row| {
                                    let st = state_entity.clone();
                                    let id = SharedString::from(format!("{id_prefix}-off-reset"));
                                    let btn = div()
                                        .id(id.clone())
                                        .px(s(7.0, scale))
                                        .py(s(4.0, scale))
                                        .rounded(s(8.0, scale))
                                        .border_1()
                                        .border_color(theme::glass_border())
                                        .cursor_pointer()
                                        .text_size(s(11.0, scale))
                                        .text_color(theme::text_muted())
                                        .on_click(move |_, _, cx| {
                                            cx.stop_propagation();
                                            st.update(cx, |s, cx| {
                                                s.update_lyrics_settings(|c| c.offset_ms = 0, cx);
                                            });
                                        })
                                        .child("0s");
                                    row.child(theme::apply_smooth_hover(
                                        btn,
                                        id,
                                        theme::glass_surface(),
                                        theme::glass_surface_hover(),
                                    ))
                                }),
                        ),
                ),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_lyrics_top_bar(
    state_entity: &Entity<EchoState>,
    handles: &ExpandedScrollHandles,
    is_mobile: bool,
    has_track: bool,
    loaded_source: Option<LyricsSource>,
    popover_max_h: f32,
    on_notify: Rc<dyn Fn(&mut App) + 'static>,
    scale: f32,
    cx: &App,
) -> AnyElement {
    let state = state_entity.read(cx);
    let karaoke_enabled = state.karaoke_settings.enabled;
    let karaoke_badge = state.karaoke_status.badge_label();
    let picker_open = handles.lyrics_picker_open.get();
    let karaoke_popover_open = handles.karaoke_popover_open.get();
    let topbar_hovered = handles.lyrics_topbar_hovered.get();
    let any_btn_hovered = (is_mobile && motion::is_hovered("expanded-mobile-lyrics-back"))
        || (has_track && motion::is_hovered("lyrics-source-refresh-btn"))
        || (has_track && karaoke_badge.is_some() && motion::is_hovered("lyrics-karaoke-status-pill"))
        || (has_track && motion::is_hovered("lyrics-karaoke-toggle"));
    let show_topbar = topbar_hovered || any_btn_hovered || picker_open || karaoke_popover_open;
    let topbar_op = motion::transition_delayed(
        "expanded-lyrics-topbar-op",
        show_topbar,
        if show_topbar { 0.0 } else { 1000.0 },
        if show_topbar { 150.0 } else { 240.0 },
    )
    .clamp(0.0, 1.0);

    let topbar_hover_cell = handles.lyrics_topbar_hovered.clone();
    let notify_topbar_hover = on_notify.clone();

    let back_flag = handles.mobile_lyrics_open.clone();
    let back_hover_reset = handles.lyrics_topbar_hovered.clone();
    let back_picker_reset = handles.lyrics_picker_open.clone();
    let back_pop_reset = handles.karaoke_popover_open.clone();
    let back_ytm_reset = handles.karaoke_ytm_browser_open.clone();
    let notify_back = on_notify.clone();
    let st_back = state_entity.clone();

    let picker_toggle_cell = handles.lyrics_picker_open.clone();
    let pop_toggle_cell = handles.karaoke_popover_open.clone();
    let pop_for_picker = handles.karaoke_popover_open.clone();
    let pop_for_mic_rmb = handles.karaoke_popover_open.clone();
    let picker_for_pill = handles.lyrics_picker_open.clone();
    let picker_for_mic = handles.lyrics_picker_open.clone();
    let suppress_picker_down = handles.suppress_next_picker_click.clone();
    let suppress_picker_click = handles.suppress_next_picker_click.clone();
    let suppress_karaoke_down = handles.suppress_next_karaoke_click.clone();
    let suppress_karaoke_click = handles.suppress_next_karaoke_click.clone();
    let suppress_karaoke_rmb = handles.suppress_next_karaoke_click.clone();
    let notify_picker_btn = on_notify.clone();
    let notify_pop_pill = on_notify.clone();
    let notify_mic_rmb = on_notify.clone();
    let karaoke_entity_toggle = state_entity.clone();

    let source_label = loaded_source.map(|s| s.display_name()).unwrap_or("Lyrics");
    let source_tip = loaded_source
        .map(|s| format!("Lyrics: {} • Switch library or adjust offset", s.display_name()))
        .unwrap_or_else(|| "Lyrics libraries & sync offset".to_string());

    div()
        .id("lyrics-topbar-zone")
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .px(s(16.0, scale))
        .pt(s(12.0, scale))
        .pb(s(10.0, scale))
        .flex()
        .flex_col()
        .gap(s(8.0, scale))
        .on_hover(move |hovered, _, cx| {
            if topbar_hover_cell.replace(*hovered) != *hovered {
                notify_topbar_hover(cx);
            }
        })
        .child(
            div()
                .id("lyrics-topbar-controls-row")
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(s(8.0, scale))
                .opacity(topbar_op)
                .child(div().flex().flex_row().items_center().when(is_mobile, |left| {
                    let btn = div()
                        .id("expanded-mobile-lyrics-back")
                        .size(s(34.0, scale))
                        .rounded(s(17.0, scale))
                        .border_1()
                        .border_color(theme::glass_border())
                        .shadow(vec![theme::subtle_nav_shadow(scale)])
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .tooltip(move |_, cx| {
                            theme::TooltipPill::build("Back to track view", scale, cx)
                        })
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            back_flag.set(false);
                            back_hover_reset.set(false);
                            back_picker_reset.set(false);
                            back_pop_reset.set(false);
                            back_ytm_reset.set(false);
                            st_back.update(cx, |s, cx| {
                                s.open_expanded_tab(ExpandedTab::UpNext, cx);
                            });
                            notify_back(cx);
                        })
                        .child(
                            svg()
                                .path("icons/chevron-left.svg")
                                .size(s(16.0, scale))
                                .text_color(theme::text_primary()),
                        );
                    left.child(theme::apply_smooth_hover(
                        btn,
                        "expanded-mobile-lyrics-back",
                        theme::glass_surface(),
                        theme::glass_surface_hover(),
                    ))
                }))
                .when(has_track, |row| {
                    row.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(s(6.0, scale))
                            .child({
                                let tip = source_tip.clone();
                                let btn = div()
                                    .id("lyrics-source-refresh-btn")
                                    .h(s(34.0, scale))
                                    .px(s(10.0, scale))
                                    .rounded(s(17.0, scale))
                                    .border_1()
                                    .border_color(if picker_open {
                                        theme::glass_rim_border()
                                    } else {
                                        theme::glass_border()
                                    })
                                    .shadow(vec![theme::subtle_nav_shadow(scale)])
                                    .cursor_pointer()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(s(5.0, scale))
                                    .tooltip(move |_, cx| {
                                        theme::TooltipPill::build(tip.clone(), scale, cx)
                                    })
                                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                        cx.stop_propagation();
                                        suppress_picker_down.set(picker_open);
                                    })
                                    .on_click(move |_, _, cx| {
                                        cx.stop_propagation();
                                        if suppress_picker_click.replace(false) {
                                            picker_toggle_cell.set(false);
                                            notify_picker_btn(cx);
                                            return;
                                        }
                                        let next = !picker_toggle_cell.get();
                                        picker_toggle_cell.set(next);
                                        if next {
                                            pop_for_picker.set(false);
                                        }
                                        notify_picker_btn(cx);
                                    });
                                theme::apply_smooth_button_bg(
                                    btn,
                                    "lyrics-source-refresh-btn",
                                    picker_open,
                                    theme::glass_surface(),
                                    theme::active_pill(),
                                    theme::glass_surface_hover(),
                                )
                                .child(
                                    svg()
                                        .path("icons/lyrics.svg")
                                        .size(s(14.0, scale))
                                        .text_color(theme::text_secondary()),
                                )
                                .child(
                                    div()
                                        .text_size(s(11.0, scale))
                                        .text_color(theme::text_secondary())
                                        .child(source_label),
                                )
                            })
                            .when_some(karaoke_badge, |r, badge| {
                                let pop_cell = pop_toggle_cell.clone();
                                let p_cell = picker_for_pill.clone();
                                let n_pill = notify_pop_pill.clone();
                                let s_down = suppress_karaoke_down.clone();
                                let s_click = suppress_karaoke_click.clone();
                                r.child({
                                    let pill = div()
                                        .id("lyrics-karaoke-status-pill")
                                        .h(s(34.0, scale))
                                        .px(s(10.0, scale))
                                        .rounded(s(17.0, scale))
                                        .border_1()
                                        .border_color(theme::glass_rim_border())
                                        .shadow(vec![theme::subtle_nav_shadow(scale)])
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .tooltip(move |_, cx| {
                                            theme::TooltipPill::build(
                                                "Click to switch Karaoke vocal-removal method",
                                                scale,
                                                cx,
                                            )
                                        })
                                        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                            cx.stop_propagation();
                                            s_down.set(karaoke_popover_open);
                                        })
                                        .on_click(move |_, _, cx| {
                                            cx.stop_propagation();
                                            if s_click.replace(false) {
                                                pop_cell.set(false);
                                                n_pill(cx);
                                                return;
                                            }
                                            let next = !pop_cell.get();
                                            pop_cell.set(next);
                                            if next {
                                                p_cell.set(false);
                                            }
                                            n_pill(cx);
                                        })
                                        .child(
                                            div()
                                                .text_size(s(11.0, scale))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(theme::text_primary())
                                                .child(badge),
                                        );
                                    theme::apply_smooth_button_bg(
                                        pill,
                                        "lyrics-karaoke-status-pill",
                                        karaoke_popover_open,
                                        theme::glass_surface(),
                                        theme::active_pill(),
                                        theme::glass_surface_hover(),
                                    )
                                })
                            })
                            .child({
                                let btn = div()
                                    .id("lyrics-karaoke-toggle")
                                    .size(s(34.0, scale))
                                    .rounded(s(17.0, scale))
                                    .border_1()
                                    .border_color(if karaoke_enabled {
                                        theme::glass_rim_border()
                                    } else {
                                        theme::glass_border()
                                    })
                                    .shadow(vec![theme::subtle_nav_shadow(scale)])
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .tooltip(move |_, cx| {
                                        theme::TooltipPill::build(
                                            if karaoke_enabled {
                                                "Karaoke On (Right-click for methods)"
                                            } else {
                                                "Karaoke Off (Right-click for methods)"
                                            },
                                            scale,
                                            cx,
                                        )
                                    })
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                                        cx.stop_propagation();
                                        suppress_karaoke_rmb.set(false);
                                        let next = !karaoke_popover_open;
                                        pop_for_mic_rmb.set(next);
                                        if next {
                                            picker_for_mic.set(false);
                                        }
                                        notify_mic_rmb(cx);
                                    })
                                    .on_click(move |_, _, cx| {
                                        cx.stop_propagation();
                                        karaoke_entity_toggle
                                            .update(cx, |s, cx| s.toggle_karaoke(cx));
                                    });
                                theme::apply_smooth_button_bg(
                                    btn,
                                    "lyrics-karaoke-toggle",
                                    karaoke_enabled,
                                    theme::glass_surface(),
                                    theme::active_pill(),
                                    theme::glass_surface_hover(),
                                )
                                .child(
                                    svg()
                                        .path("icons/mic.svg")
                                        .size(s(16.0, scale))
                                        .text_color(if karaoke_enabled {
                                            theme::text_primary()
                                        } else {
                                            theme::text_secondary()
                                        }),
                                )
                            }),
                    )
                }),
        )
        .when(has_track && picker_open && loaded_source.is_some(), |col| {
            col.child(
                div().w_full().flex().justify_end().child(
                    render_lyrics_library_picker(
                        "loaded-lyrics-picker",
                        state_entity,
                        handles,
                        loaded_source,
                        popover_max_h,
                        on_notify.clone(),
                        scale,
                        cx,
                    ),
                ),
            )
        })
        .when(has_track && karaoke_popover_open, |col| {
            col.child(
                div().w_full().flex().justify_end().child(
                    render_karaoke_quick_popover(
                        state_entity,
                        handles,
                        popover_max_h,
                        on_notify.clone(),
                        scale,
                        cx,
                    ),
                ),
            )
        })
        .into_any_element()
}

fn render_karaoke_quick_popover(
    state_entity: &Entity<EchoState>,
    handles: &ExpandedScrollHandles,
    max_h_px: f32,
    on_notify: Rc<dyn Fn(&mut App) + 'static>,
    scale: f32,
    cx: &App,
) -> AnyElement {
    let state = state_entity.read(cx);
    let palette = state.ambient_palette;
    let angle_deg = state.ambient_angle_deg;
    let active_method = state.karaoke_settings.method;
    let status = &state.karaoke_status;
    let ytm_candidates = state.ytm_instrumental_candidates.clone();
    let ytm_browse_loading = state.ytm_browse_loading;
    let orig_dur = state.current_track().map(|t| t.duration_secs).unwrap_or(0);
    let ytm_matched_id = match status {
        KaraokeRuntimeStatus::YtmMatched { matched, .. } => Some(matched.id.clone()),
        _ => None,
    };

    let pop_cell = handles.karaoke_popover_open.clone();
    let dismiss_pop_cell = handles.karaoke_popover_open.clone();
    let dismiss_pop_notify = on_notify.clone();
    let browser_open = handles.karaoke_ytm_browser_open.get();
    let browser_cell = handles.karaoke_ytm_browser_open.clone();
    let ytm_input = handles.ytm_search_input.clone();
    let open_karaoke_settings = handles.on_open_karaoke_settings.clone();
    let body_max_h = (max_h_px - sf(60.0, scale)).max(sf(120.0, scale));

    let status_detail = match status {
        KaraokeRuntimeStatus::Off => "Karaoke vocal removal is off.".to_string(),
        KaraokeRuntimeStatus::DspActive(m) => format!("Active: {}", m.display_name()),
        KaraokeRuntimeStatus::SearchingYtm => {
            "Searching YouTube Music for instrumental...".to_string()
        }
        KaraokeRuntimeStatus::YtmMatched { matched, .. } => {
            format!("Playing YTM instrumental: {}", matched.title)
        }
        KaraokeRuntimeStatus::YtmFallbackDsp { reason, .. } => reason.clone(),
        KaraokeRuntimeStatus::AiModelMissing => {
            "MDX-Net AI model (~55 MB) not downloaded yet.".to_string()
        }
        KaraokeRuntimeStatus::AiDownloadingModel { progress } => {
            format!("Downloading AI model... {}%", (progress * 100.0).round() as u32)
        }
        KaraokeRuntimeStatus::AiSeparating {
            progress,
            using_preview,
            backend,
        } => {
            let prev = if *using_preview { " (DSP preview)" } else { "" };
            format!(
                "Separating ({backend}): {}%{prev}",
                (progress * 100.0).round() as u32
            )
        }
        KaraokeRuntimeStatus::AiReady { backend, .. } => {
            format!("AI instrumental active ({backend})")
        }
        KaraokeRuntimeStatus::Error(err) => format!("Error: {err}"),
    };
    let show_download_ai = matches!(status, KaraokeRuntimeStatus::AiModelMissing);

    div()
        .id("karaoke-quick-popover")
        .occlude()
        .relative()
        .overflow_hidden()
        .w_full()
        .max_w(s(320.0, scale))
        .max_h(px(max_h_px))
        .p(s(12.0, scale))
        .rounded(s(14.0, scale))
        .border_1()
        .border_color(theme::glass_rim_border())
        .shadow(vec![theme::glass_shadow(scale)])
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_mouse_down_out(move |_, _, cx| {
            if dismiss_pop_cell.replace(false) {
                dismiss_pop_notify(cx);
            }
        })
        .flex()
        .flex_col()
        .gap(s(8.0, scale))
        .child(theme::floating_glass_layers(palette, angle_deg, s(14.0, scale)))
        .child(
            div()
                .flex_none()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(s(12.5, scale))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_primary())
                        .child("Vocal Removal Method"),
                )
                .child({
                    let close_pop = pop_cell.clone();
                    let close_notify = on_notify.clone();
                    div()
                        .id("karaoke-pop-close")
                        .px(s(8.0, scale))
                        .py(s(3.0, scale))
                        .rounded(s(8.0, scale))
                        .bg(theme::glass_surface())
                        .cursor_pointer()
                        .text_size(s(11.0, scale))
                        .text_color(theme::text_secondary())
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            close_pop.set(false);
                            close_notify(cx);
                        })
                        .child("Close")
                }),
        )
        .child(
            div()
                .id("karaoke-popover-scroll")
                .w_full()
                .min_h_0()
                .max_h(px(body_max_h))
                .overflow_y_scroll()
                .on_scroll_wheel(|_, window, _| {
                    window.refresh();
                })
                .pr(s(4.0, scale))
                .flex()
                .flex_col()
                .gap(s(8.0, scale))
                .children(KaraokeMethod::all().into_iter().map(|method| {
                    let active = method == active_method;
                    let st = state_entity.clone();
                    let id = SharedString::from(format!("karaoke-pop-m-{method:?}"));
                    let btn = div()
                        .id(id.clone())
                        .w_full()
                        .px(s(10.0, scale))
                        .py(s(7.0, scale))
                        .rounded(s(10.0, scale))
                        .border_1()
                        .border_color(if active {
                            theme::glass_rim_border()
                        } else {
                            theme::glass_border()
                        })
                        .cursor_pointer()
                        .flex()
                        .flex_col()
                        .gap(s(2.0, scale))
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            st.update(cx, |s, cx| s.set_karaoke_method(method, cx));
                        })
                        .child(
                            div()
                                .text_size(s(12.0, scale))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text_primary())
                                .child(method.display_name()),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_size(s(10.5, scale))
                                .text_color(theme::text_muted())
                                .child(method.description()),
                        );
                    theme::apply_smooth_button_bg(
                        btn,
                        id,
                        active,
                        theme::glass_surface(),
                        theme::active_pill(),
                        theme::glass_surface_hover(),
                    )
                }))
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_size(s(11.0, scale))
                        .text_color(theme::text_secondary())
                        .child(status_detail),
                )
                .when(show_download_ai, |col| {
                    let st = state_entity.clone();
                    col.child({
                        let btn = div()
                            .id("karaoke-pop-dl-ai")
                            .w_full()
                            .py(s(6.0, scale))
                            .rounded(s(10.0, scale))
                            .border_1()
                            .border_color(theme::glass_rim_border())
                            .cursor_pointer()
                            .flex()
                            .justify_center()
                            .text_size(s(11.5, scale))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text_primary())
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                st.update(cx, |s, cx| s.download_ai_karaoke_model(cx));
                            })
                            .child("Download MDX-Net Model (~55 MB)");
                        theme::apply_smooth_hover(
                            btn,
                            "karaoke-pop-dl-ai",
                            theme::active_pill(),
                            theme::glass_surface_hover(),
                        )
                    })
                })
                .child({
                    let st = state_entity.clone();
                    let b_cell = browser_cell.clone();
                    let n_browse = on_notify.clone();
                    let need_fetch = ytm_candidates.is_empty() && !ytm_browse_loading;
                    let btn = div()
                        .id("karaoke-pop-browse-ytm")
                        .w_full()
                        .py(s(6.0, scale))
                        .px(s(10.0, scale))
                        .rounded(s(10.0, scale))
                        .border_1()
                        .border_color(if browser_open {
                            theme::glass_rim_border()
                        } else {
                            theme::glass_border()
                        })
                        .cursor_pointer()
                        .flex()
                        .justify_center()
                        .text_size(s(11.5, scale))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text_primary())
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            let next = !b_cell.get();
                            b_cell.set(next);
                            if next && need_fetch {
                                st.update(cx, |s, cx| s.browse_ytm_instrumentals(None, cx));
                            }
                            n_browse(cx);
                        })
                        .child(if browser_open {
                            "Hide YTM Instrumentals"
                        } else {
                            "Browse YTM Instrumentals"
                        });
                    theme::apply_smooth_button_bg(
                        btn,
                        "karaoke-pop-browse-ytm",
                        browser_open,
                        theme::glass_surface(),
                        theme::active_pill(),
                        theme::glass_surface_hover(),
                    )
                })
                .when(browser_open, |col| {
                    col.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(s(6.0, scale))
                            .pt(s(4.0, scale))
                            .border_t_1()
                            .border_color(theme::glass_border())
                            .when_some(ytm_input, |bcol, input_ent| {
                                let st = state_entity.clone();
                                let input_btn = input_ent.clone();
                                bcol.child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap(s(6.0, scale))
                                        .child(div().flex_1().min_w_0().child(input_ent))
                                        .child({
                                            let btn = div()
                                                .id("karaoke-pop-ytm-search-btn")
                                                .flex_none()
                                                .px(s(9.0, scale))
                                                .py(s(5.0, scale))
                                                .rounded(s(8.0, scale))
                                                .border_1()
                                                .border_color(theme::glass_rim_border())
                                                .cursor_pointer()
                                                .text_size(s(11.0, scale))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(theme::text_primary())
                                                .on_click(move |_, _, cx| {
                                                    cx.stop_propagation();
                                                    let q = input_btn
                                                        .read(cx)
                                                        .value
                                                        .trim()
                                                        .to_string();
                                                    st.update(cx, |s, cx| {
                                                        s.browse_ytm_instrumentals(Some(q), cx);
                                                    });
                                                })
                                                .child("Search");
                                            theme::apply_smooth_hover(
                                                btn,
                                                "karaoke-pop-ytm-search-btn",
                                                theme::active_pill(),
                                                theme::glass_surface_hover(),
                                            )
                                        }),
                                )
                            })
                            .when(ytm_browse_loading, |bcol| {
                                bcol.child(
                                    div()
                                        .text_size(s(11.0, scale))
                                        .text_color(theme::text_muted())
                                        .child("Searching YouTube Music..."),
                                )
                            })
                            .child(
                                div()
                                    .id("karaoke-ytm-browser-list")
                                    .w_full()
                                    .flex()
                                    .flex_col()
                                    .gap(s(4.0, scale))
                                    .when(ytm_candidates.is_empty() && !ytm_browse_loading, |list| {
                                        list.child(
                                            div()
                                                .text_size(s(10.5, scale))
                                                .text_color(theme::text_muted())
                                                .child("No instrumental matches yet. Try keywords like \"low key\" or \"piano\"."),
                                        )
                                    })
                                    .children(ytm_candidates.into_iter().map(|cand| {
                                        let selected =
                                            ytm_matched_id.as_deref() == Some(cand.id.as_str());
                                        let st = state_entity.clone();
                                        let cand_click = cand.clone();
                                        let id =
                                            SharedString::from(format!("karaoke-pop-ytm-{}", cand.id));
                                        let delta_str = if orig_dur > 0 && cand.duration_secs > 0 {
                                            let diff = cand.duration_secs as i64 - orig_dur as i64;
                                            if diff == 0 {
                                                " • exact".to_string()
                                            } else {
                                                format!(" • {diff:+}s")
                                            }
                                        } else {
                                            String::new()
                                        };
                                        let dur_str = if cand.duration_secs > 0 {
                                            format_duration(cand.duration_secs)
                                        } else {
                                            "?:??".to_string()
                                        };
                                        let btn = div()
                                            .id(id.clone())
                                            .w_full()
                                            .px(s(8.0, scale))
                                            .py(s(6.0, scale))
                                            .rounded(s(8.0, scale))
                                            .border_1()
                                            .border_color(if selected {
                                                theme::glass_rim_border()
                                            } else {
                                                theme::glass_border()
                                            })
                                            .cursor_pointer()
                                            .flex()
                                            .flex_col()
                                            .gap(s(1.5, scale))
                                            .on_click(move |_, _, cx| {
                                                cx.stop_propagation();
                                                st.update(cx, |s, cx| {
                                                    s.select_ytm_instrumental_candidate(
                                                        cand_click.clone(),
                                                        cx,
                                                    );
                                                });
                                            })
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .overflow_hidden()
                                                    .text_ellipsis()
                                                    .text_size(s(11.5, scale))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(theme::text_primary())
                                                    .child(cand.title),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .text_size(s(10.0, scale))
                                                    .text_color(theme::text_muted())
                                                    .child(format!(
                                                        "{} • {dur_str}{delta_str}",
                                                        cand.artist
                                                    )),
                                            );
                                        theme::apply_smooth_button_bg(
                                            btn,
                                            id,
                                            selected,
                                            theme::glass_surface(),
                                            theme::active_pill(),
                                            theme::glass_surface_hover(),
                                        )
                                    })),
                            ),
                    )
                })
                .when_some(open_karaoke_settings, |col, open_fn| {
                    let pop = pop_cell.clone();
                    let n = on_notify.clone();
                    col.child({
                        let btn = div()
                            .id("karaoke-pop-open-settings")
                            .w_full()
                            .py(s(6.0, scale))
                            .rounded(s(10.0, scale))
                            .border_1()
                            .border_color(theme::glass_border())
                            .cursor_pointer()
                            .flex()
                            .justify_center()
                            .text_size(s(11.5, scale))
                            .text_color(theme::text_secondary())
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                pop.set(false);
                                n(cx);
                                open_fn(cx);
                            })
                            .child("Open Karaoke Settings");
                        theme::apply_smooth_hover(
                            btn,
                            "karaoke-pop-open-settings",
                            theme::glass_surface(),
                            theme::active_pill(),
                        )
                    })
                }),
        )
        .into_any_element()
}

fn white_alpha(alpha: f32) -> Rgba {
    hsla(0.0, 0.0, 1.0, alpha.clamp(0.0, 1.0)).into()
}

fn wrap_text_rows(
    text: &str,
    text_font: &gpui::Font,
    font_size: Pixels,
    max_width: Pixels,
    window: &Window,
) -> Vec<LockedRow> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut tokens: Vec<(usize, usize)> = Vec::new();
    let mut in_word = false;
    let mut tok_start = 0usize;
    for (idx, ch) in text.char_indices() {
        if ch.is_whitespace() {
            if in_word {
                tokens.push((tok_start, idx));
                in_word = false;
            }
        } else if !in_word {
            tok_start = idx;
            in_word = true;
        }
    }
    if in_word {
        tokens.push((tok_start, text.len()));
    }
    if tokens.is_empty() {
        return Vec::new();
    }

    let measure = |slice: &str| -> Pixels {
        let run = TextRun {
            len: slice.len(),
            font: text_font.clone(),
            color: white_alpha(1.0).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        window
            .text_system()
            .shape_line(slice.to_string().into(), font_size, &[run], None)
            .width
    };

    let mut rows = Vec::new();
    let mut row_start = tokens[0].0;
    let mut row_end = tokens[0].1;

    for &(t0, t1) in tokens.iter().skip(1) {
        let candidate = &text[row_start..t1];
        if measure(candidate) <= max_width {
            row_end = t1;
        } else {
            let slice = &text[row_start..row_end];
            rows.push(LockedRow {
                start_byte: row_start,
                end_byte: row_end,
                text: slice.to_string(),
            });
            row_start = t0;
            row_end = t1;
        }
    }
    let slice = &text[row_start..row_end];
    rows.push(LockedRow {
        start_byte: row_start,
        end_byte: row_end,
        text: slice.to_string(),
    });
    rows
}

fn resolve_word_byte_ranges(text: &str, words: &[LyricWord]) -> Vec<(usize, usize, u64, u64)> {
    let mut out = Vec::with_capacity(words.len());
    let mut offset = 0usize;
    for w in words {
        let needle = w.text.trim();
        if needle.is_empty() {
            continue;
        }
        if let Some(found) = text[offset..].find(needle) {
            let start = offset + found;
            let end = start + needle.len();
            out.push((start, end, w.start_ms, w.end_ms));
            offset = end;
        }
    }
    out
}

fn active_window_in_row(
    row_text: &str,
    dim_line: &gpui::ShapedLine,
    sweep_px: f32,
    radius_px: f32,
) -> (usize, usize) {
    let mut win_s = row_text.len();
    let mut win_e = 0usize;
    let lo = sweep_px - radius_px;
    let hi = sweep_px + radius_px;
    for (b0, ch) in row_text.char_indices() {
        let b1 = b0 + ch.len_utf8();
        let mid = 0.5 * (f32::from(dim_line.x_for_index(b0)) + f32::from(dim_line.x_for_index(b1)));
        if mid >= lo && mid <= hi {
            win_s = win_s.min(b0);
            win_e = win_e.max(b1);
        }
    }
    if win_s >= win_e {
        (0, 0)
    } else {
        (win_s, win_e)
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_subpixel_char(
    ch_str: SharedString,
    ch_len: usize,
    ch_x: Pixels,
    ch_y: Pixels,
    ch_alpha: f32,
    text_font: &gpui::Font,
    paint_font_px: Pixels,
    paint_line_h: Pixels,
    window: &mut Window,
    cx: &mut App,
) {
    let sf = window.scale_factor().max(1.0);
    let y_dev = f32::from(ch_y) * sf;
    let y_floor = y_dev.floor();
    let frac_y = y_dev - y_floor;
    let make_run = |alpha: f32| TextRun {
        len: ch_len,
        font: text_font.clone(),
        color: white_alpha(alpha).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    if frac_y <= 0.04 || frac_y >= 0.96 {
        let snapped_y = px(y_dev.round() / sf);
        let shape = window.text_system().shape_line(
            ch_str,
            paint_font_px,
            &[make_run(ch_alpha)],
            None,
        );
        let _ = shape.paint(point(ch_x, snapped_y), paint_line_h, window, cx);
    } else {
        let a_top = ch_alpha * (1.0 - frac_y).powf(0.5);
        let a_bot = ch_alpha * frac_y.powf(0.5);
        let y_top = px(y_floor / sf);
        let y_bot = px((y_floor + 1.0) / sf);
        let s_top = window.text_system().shape_line(
            ch_str.clone(),
            paint_font_px,
            &[make_run(a_top)],
            None,
        );
        let _ = s_top.paint(point(ch_x, y_top), paint_line_h, window, cx);
        let s_bot = window.text_system().shape_line(
            ch_str,
            paint_font_px,
            &[make_run(a_bot)],
            None,
        );
        let _ = s_bot.paint(point(ch_x, y_bot), paint_line_h, window, cx);
    }
}

fn paint_lyric_block(
    rows: Vec<LockedRow>,
    text_font: gpui::Font,
    fill: BlockFill,
    params: PaintParams,
    total_h: Pixels,
) -> AnyElement {
    div()
        .w_full()
        .h(total_h)
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, cx| {
                    if rows.is_empty() {
                        return;
                    }
                    let block_h = rows.len() as f32 * params.base_line_h_f;
                    let paint_font_f = params.base_font_f * params.paint_scale;
                    let paint_font_px = px(paint_font_f);
                    let paint_line_h_f = params.base_line_h_f * params.paint_scale;
                    let paint_line_h = px(paint_line_h_f);
                    let y_offset =
                        block_h * (1.0 - params.paint_scale) * 0.5 + params.stagger_dy;

                    let make_run = |len: usize, color: gpui::Hsla| TextRun {
                        len,
                        font: text_font.clone(),
                        color,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };

                    let row_x_for = |w: Pixels, push_shift: f32| -> Pixels {
                        let base = match params.align {
                            RowAlign::Left => bounds.origin.x,
                            RowAlign::Center => bounds.origin.x + (bounds.size.width - w) * 0.5,
                            RowAlign::Right => bounds.origin.x + bounds.size.width - w,
                        };
                        base + px(push_shift)
                    };

                    match &fill {
                        BlockFill::Inactive(_) | BlockFill::Crossfade { .. } => {
                            let eff_alpha = match fill {
                                BlockFill::Inactive(a) => a,
                                BlockFill::Crossfade { from_a, to_a, t } => {
                                    from_a + (to_a - from_a) * t.clamp(0.0, 1.0)
                                }
                                BlockFill::Sweep { .. } => 1.0,
                            };
                            let do_blur = params.blur_px > 0.3 && params.dist_abs <= 4;
                            for (row_idx, row) in rows.iter().enumerate() {
                                if row.text.is_empty() {
                                    continue;
                                }
                                let display: SharedString = row.text.clone().into();
                                let row_y =
                                    bounds.origin.y + px(y_offset + row_idx as f32 * paint_line_h_f);
                                if do_blur {
                                    let r = params.blur_px * params.ui_scale * 0.9;
                                    let center_col: gpui::Hsla =
                                        white_alpha(eff_alpha * 0.40).into();
                                    let tap_col: gpui::Hsla = white_alpha(eff_alpha * 0.22).into();
                                    let c_shape = window.text_system().shape_line(
                                        display.clone(),
                                        paint_font_px,
                                        &[make_run(row.text.len(), center_col)],
                                        None,
                                    );
                                    let row_x = row_x_for(c_shape.width, 0.0);
                                    let t_shape = window.text_system().shape_line(
                                        display,
                                        paint_font_px,
                                        &[make_run(row.text.len(), tap_col)],
                                        None,
                                    );
                                    let d = r * 0.5;
                                    for (ox, oy) in [(-d, -d), (d, -d), (-d, d), (d, d)] {
                                        let _ = t_shape.paint(
                                            point(row_x + px(ox), row_y + px(oy)),
                                            paint_line_h,
                                            window,
                                            cx,
                                        );
                                    }
                                    let _ =
                                        c_shape.paint(point(row_x, row_y), paint_line_h, window, cx);
                                } else {
                                    let col: gpui::Hsla = white_alpha(eff_alpha).into();
                                    let shaped = window.text_system().shape_line(
                                        display,
                                        paint_font_px,
                                        &[make_run(row.text.len(), col)],
                                        None,
                                    );
                                    let row_x = row_x_for(shaped.width, 0.0);
                                    let _ =
                                        shaped.paint(point(row_x, row_y), paint_line_h, window, cx);
                                }
                            }
                        }
                        BlockFill::Sweep {
                            unswept_alpha,
                            bright_alpha,
                            mode,
                        } => {
                            let dim_color: gpui::Hsla = white_alpha(*unswept_alpha).into();
                            let bright_color: gpui::Hsla = white_alpha(*bright_alpha).into();
                            let glow_color: gpui::Hsla =
                                white_alpha(params.glow_alpha * 0.35 * *bright_alpha).into();

                            let shaped_dims: Vec<gpui::ShapedLine> = rows
                                .iter()
                                .map(|r| {
                                    window.text_system().shape_line(
                                        r.text.clone().into(),
                                        paint_font_px,
                                        &[make_run(r.text.len(), dim_color)],
                                        None,
                                    )
                                })
                                .collect();

                            let line_row_fills: Option<Vec<f32>> = match mode {
                                SweepMode::Line { frac } => {
                                    let widths: Vec<f32> =
                                        shaped_dims.iter().map(|s| f32::from(s.width)).collect();
                                    Some(lyrics_motion::row_fills(&widths, *frac))
                                }
                                SweepMode::Word { .. } => None,
                            };

                            let glow_r = (params.glow_radius * 0.25 * params.ui_scale).min(4.0);
                            let sf = window.scale_factor().max(1.0);
                            let mut global_char_idx = 0usize;

                            let cur_word_in_line = match mode {
                                SweepMode::Word { word_spans, pos_ms } => {
                                    word_spans.iter().copied().find(|w| *pos_ms < w.3 as f64)
                                }
                                SweepMode::Line { .. } => None,
                            };

                            for (row_idx, (row, dim_line)) in
                                rows.iter().zip(shaped_dims.iter()).enumerate()
                            {
                                let len = row.text.len();
                                if len == 0 {
                                    continue;
                                }
                                let raw_row_y = f32::from(bounds.origin.y)
                                    + y_offset
                                    + row_idx as f32 * paint_line_h_f;
                                let row_y = px((raw_row_y * sf).floor() / sf);
                                let dim_w = f32::from(dim_line.width);

                                let row_bounce_words: Vec<(usize, usize, u64, u64)> = match mode {
                                    SweepMode::Word { word_spans, pos_ms }
                                        if params.stylized && params.lift_px > 0.0 =>
                                    {
                                        word_spans
                                            .iter()
                                            .copied()
                                            .filter(|&(wb0, wb1, ws, we)| {
                                                wb1 > row.start_byte
                                                    && wb0 < row.end_byte
                                                    && lyrics_motion::word_bounce_envelope(
                                                        *pos_ms, ws, we,
                                                    ) > 0.001
                                            })
                                            .collect()
                                    }
                                    _ => Vec::new(),
                                };

                                let (sweep_px, mut win_s, mut win_e, push_word) = match mode {
                                    SweepMode::Word { pos_ms, .. } => {
                                        if let Some((wb0, wb1, ws, we)) = cur_word_in_line {
                                            let dur = we.saturating_sub(ws).max(120) as f64;
                                            let frac = ((*pos_ms - ws as f64) / dur)
                                                .clamp(0.0, 1.0)
                                                as f32;
                                            if row.end_byte <= wb0 {
                                                (dim_w + 24.0, len, len, None)
                                            } else if row.start_byte >= wb1 {
                                                (-1.0, 0, 0, None)
                                            } else {
                                                let ls = wb0
                                                    .saturating_sub(row.start_byte)
                                                    .min(len);
                                                let le = wb1
                                                    .saturating_sub(row.start_byte)
                                                    .min(len);
                                                let x0 = f32::from(dim_line.x_for_index(ls));
                                                let x1 = f32::from(dim_line.x_for_index(le));
                                                (
                                                    x0 + (x1 - x0) * frac,
                                                    ls,
                                                    le,
                                                    Some((ls, le, frac)),
                                                )
                                            }
                                        } else {
                                            (dim_w + 24.0, len, len, None)
                                        }
                                    }
                                    SweepMode::Line { .. } => {
                                        let fill_px = line_row_fills
                                            .as_ref()
                                            .and_then(|v| v.get(row_idx).copied())
                                            .unwrap_or(0.0);
                                        if fill_px >= dim_w - 0.5 {
                                            (dim_w + 24.0, len, len, None)
                                        } else if fill_px <= 0.01 {
                                            (-1.0, 0, 0, None)
                                        } else {
                                            let (ws, we) = active_window_in_row(
                                                &row.text,
                                                dim_line,
                                                fill_px,
                                                1.5 * paint_font_f,
                                            );
                                            (fill_px, ws, we, None)
                                        }
                                    }
                                };

                                if !row_bounce_words.is_empty() {
                                    if push_word.is_none() {
                                        win_s = len;
                                        win_e = 0;
                                    }
                                    for &(wb0, wb1, _, _) in &row_bounce_words {
                                        let ls = wb0.saturating_sub(row.start_byte).min(len);
                                        let le = wb1.saturating_sub(row.start_byte).min(len);
                                        if ls < le {
                                            win_s = win_s.min(ls);
                                            win_e = win_e.max(le);
                                        }
                                    }
                                }

                                if sweep_px < 0.0 && row_bounce_words.is_empty() {
                                    let row_x = row_x_for(dim_line.width, 0.0);
                                    let _ =
                                        dim_line.paint(point(row_x, row_y), paint_line_h, window, cx);
                                    global_char_idx += row.text.chars().count();
                                    continue;
                                }

                                let display: SharedString = row.text.clone().into();
                                let bright_line = window.text_system().shape_line(
                                    display.clone(),
                                    paint_font_px,
                                    &[make_run(len, bright_color)],
                                    None,
                                );

                                if sweep_px >= dim_w + 1.0
                                    && win_s >= len
                                    && row_bounce_words.is_empty()
                                {
                                    let row_x = row_x_for(dim_line.width, 0.0);
                                    if params.glow && params.glow_alpha > 0.0 {
                                        let glow_line = window.text_system().shape_line(
                                            display,
                                            paint_font_px,
                                            &[make_run(len, glow_color)],
                                            None,
                                        );
                                        for (ox, oy) in [
                                            (-glow_r, 0.0),
                                            (glow_r, 0.0),
                                            (0.0, -glow_r),
                                            (0.0, glow_r),
                                        ] {
                                            let _ = glow_line.paint(
                                                point(row_x + px(ox), row_y + px(oy)),
                                                paint_line_h,
                                                window,
                                                cx,
                                            );
                                        }
                                    }
                                    let _ = bright_line.paint(
                                        point(row_x, row_y),
                                        paint_line_h,
                                        window,
                                        cx,
                                    );
                                    global_char_idx += row.text.chars().count();
                                    continue;
                                }

                                let has_win = win_s < win_e;
                                let (tp, push_total) = if params.stylized
                                    && params.word_push
                                    && let Some((ps, pe, wf)) = push_word
                                {
                                    let env = smoothstep(0.0, 0.25, wf)
                                        * (1.0 - smoothstep(0.85, 1.0, wf));
                                    let tp = 0.035 * paint_font_f * env;
                                    let n_chars = row.text[ps..pe].chars().count();
                                    let max_push = 0.18 * paint_font_f;
                                    let pt =
                                        ((n_chars.saturating_sub(1)) as f32 * tp).min(max_push);
                                    (tp, pt)
                                } else {
                                    (0.0, 0.0)
                                };

                                let align_shift = match params.align {
                                    RowAlign::Left => 0.0,
                                    RowAlign::Center => -push_total * 0.5,
                                    RowAlign::Right => -push_total,
                                };
                                let row_x = row_x_for(dim_line.width, align_shift);
                                let x_ws = f32::from(dim_line.x_for_index(win_s));
                                let x_we = f32::from(dim_line.x_for_index(win_e));

                                if win_s > 0 {
                                    let before_mask = ContentMask {
                                        bounds: Bounds {
                                            origin: point(row_x - px(4.0), row_y - px(6.0)),
                                            size: size(px(x_ws + 4.0), px(paint_line_h_f + 12.0)),
                                        },
                                    };
                                    window.with_content_mask(Some(before_mask), |window| {
                                        if params.glow && params.glow_alpha > 0.0 {
                                            let glow_line = window.text_system().shape_line(
                                                display.clone(),
                                                paint_font_px,
                                                &[make_run(len, glow_color)],
                                                None,
                                            );
                                            for (ox, oy) in [
                                                (-glow_r, 0.0),
                                                (glow_r, 0.0),
                                                (0.0, -glow_r),
                                                (0.0, glow_r),
                                            ] {
                                                let _ = glow_line.paint(
                                                    point(row_x + px(ox), row_y + px(oy)),
                                                    paint_line_h,
                                                    window,
                                                    cx,
                                                );
                                            }
                                        }
                                        let _ = bright_line.paint(
                                            point(row_x, row_y),
                                            paint_line_h,
                                            window,
                                            cx,
                                        );
                                    });
                                }

                                if has_win {
                                    let prefix_chars = row.text[..win_s].chars().count();
                                    let mut ch_buf = [0u8; 4];
                                    for (j, (b0, ch)) in
                                        row.text[win_s..win_e].char_indices().enumerate()
                                    {
                                        let gb0 = win_s + b0;
                                        let gb1 = gb0 + ch.len_utf8();
                                        let line_gb = row.start_byte + gb0;
                                        let cx_l = f32::from(dim_line.x_for_index(gb0));
                                        let cx_r = f32::from(dim_line.x_for_index(gb1));
                                        let cx_mid = 0.5 * (cx_l + cx_r);

                                        let (char_push, char_sweep) =
                                            if let Some((ps, pe, _)) = push_word {
                                                let cp = if gb0 < ps {
                                                    0.0
                                                } else if gb0 < pe {
                                                    let j_push = row.text[ps..gb0].chars().count();
                                                    (j_push as f32 * tp).min(push_total)
                                                } else {
                                                    push_total
                                                };
                                                let cs = if gb0 < ps {
                                                    1.0
                                                } else {
                                                    ((sweep_px - cx_mid + 10.0) / 20.0)
                                                        .clamp(0.0, 1.0)
                                                };
                                                (cp, cs)
                                            } else if sweep_px >= dim_w + 1.0 {
                                                (0.0, 1.0)
                                            } else {
                                                (
                                                    0.0,
                                                    ((sweep_px - cx_mid + 10.0) / 20.0)
                                                        .clamp(0.0, 1.0),
                                                )
                                            };

                                        let bounce_dy = if !params.stylized || params.lift_px <= 0.0
                                        {
                                            0.0
                                        } else if let SweepMode::Word { pos_ms, .. } = mode {
                                            if let Some((_, _, ws, we)) = row_bounce_words
                                                .iter()
                                                .copied()
                                                .find(|&(wb0, wb1, _, _)| {
                                                    line_gb >= wb0 && line_gb < wb1
                                                })
                                            {
                                                -params.lift_px
                                                    * params.ui_scale
                                                    * lyrics_motion::word_bounce_envelope(
                                                        *pos_ms, ws, we,
                                                    )
                                            } else {
                                                0.0
                                            }
                                        } else {
                                            let dn = (cx_mid - sweep_px)
                                                / (0.6 * paint_font_f).max(1.0);
                                            -params.lift_px * params.ui_scale * (-dn * dn).exp()
                                        };

                                        let wave_dy = if params.letter_wave {
                                            let wave_env = if let Some((_, _, wf)) = push_word {
                                                (wf * std::f32::consts::PI).sin()
                                            } else if matches!(mode, SweepMode::Word { .. }) {
                                                0.0
                                            } else {
                                                let dn = (cx_mid - sweep_px)
                                                    / (0.9 * paint_font_f).max(1.0);
                                                (-dn * dn).exp()
                                            };
                                            let g_idx = global_char_idx + prefix_chars + j;
                                            ((params.wave_elapsed * 2.6) - (g_idx as f32 * 0.28))
                                                .sin()
                                                * (1.2 * params.ui_scale)
                                                * wave_env
                                        } else {
                                            0.0
                                        };

                                        let ch_str: SharedString =
                                            ch.encode_utf8(&mut ch_buf).to_string().into();
                                        let ch_len = ch_str.len();
                                        let ch_x = row_x + px(cx_l + char_push);
                                        let ch_y = row_y + px(bounce_dy + wave_dy);
                                        let ch_alpha = *unswept_alpha
                                            + (*bright_alpha - *unswept_alpha) * char_sweep;

                                        if params.glow && params.glow_alpha > 0.0 && char_sweep > 0.08
                                        {
                                            let g_alpha = params.glow_alpha
                                                * 0.45
                                                * *bright_alpha
                                                * char_sweep;
                                            for ox in [-glow_r * 0.6, glow_r * 0.6] {
                                                paint_subpixel_char(
                                                    ch_str.clone(),
                                                    ch_len,
                                                    ch_x + px(ox),
                                                    ch_y,
                                                    g_alpha,
                                                    &text_font,
                                                    paint_font_px,
                                                    paint_line_h,
                                                    window,
                                                    cx,
                                                );
                                            }
                                        }

                                        paint_subpixel_char(
                                            ch_str,
                                            ch_len,
                                            ch_x,
                                            ch_y,
                                            ch_alpha,
                                            &text_font,
                                            paint_font_px,
                                            paint_line_h,
                                            window,
                                            cx,
                                        );
                                    }
                                }

                                if win_e < len {
                                    let after_x = row_x + px(push_total);
                                    let mask_x = row_x + px(x_we + push_total);
                                    let mask_w = (dim_w - x_we + 8.0).max(0.0);
                                    let after_mask = ContentMask {
                                        bounds: Bounds {
                                            origin: point(mask_x, row_y - px(6.0)),
                                            size: size(px(mask_w), px(paint_line_h_f + 12.0)),
                                        },
                                    };
                                    window.with_content_mask(Some(after_mask), |window| {
                                        let _ = dim_line.paint(
                                            point(after_x, row_y),
                                            paint_line_h,
                                            window,
                                            cx,
                                        );
                                    });
                                }

                                global_char_idx += row.text.chars().count();
                            }
                        }
                    }
                },
            )
            .size_full(),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_lyric_line_text(
    line: &LyricLine,
    locked: &LockedLayout,
    is_active: bool,
    dist_abs: usize,
    depth: Depth,
    line_align: RowAlign,
    stagger_dy: f32,
    activated_at: Option<Instant>,
    motion: &ThemeMotion,
    sync_kind: SyncKind,
    pos_ms: u64,
    smooth_pos_ms: f64,
    wave_elapsed: f32,
    base_font_f: f32,
    bg_font_f: f32,
    text_font: &gpui::Font,
    bg_font: &gpui::Font,
    cfg: &LyricsSettings,
    scale: f32,
) -> AnyElement {
    let base_line_h_f = base_font_f * 1.24;
    let row_count = locked.rows.len().max(1);
    let total_h = px((row_count as f32) * base_line_h_f + sf(4.0, scale));

    let word_spans = if sync_kind == SyncKind::RichWord && cfg.word_sync && !line.words.is_empty()
    {
        resolve_word_byte_ranges(&line.text, &line.words)
    } else {
        Vec::new()
    };

    let main_fill = if sync_kind == SyncKind::Plain || !is_active {
        BlockFill::Inactive(depth.alpha)
    } else if !motion.sweep && motion.crossfade_ms > 0.0 {
        let cf_t = activated_at
            .map(|t0| (t0.elapsed().as_secs_f32() * 1000.0 / motion.crossfade_ms.max(1.0)).clamp(0.0, 1.0))
            .unwrap_or(1.0);
        BlockFill::Crossfade {
            from_a: motion.unswept_alpha,
            to_a: depth.alpha,
            t: motion.focus_curve.ease(cf_t),
        }
    } else if !word_spans.is_empty() {
        BlockFill::Sweep {
            unswept_alpha: motion.unswept_alpha,
            bright_alpha: depth.alpha,
            mode: SweepMode::Word {
                word_spans,
                pos_ms: smooth_pos_ms,
            },
        }
    } else if sync_kind == SyncKind::Line || (sync_kind == SyncKind::RichWord && !cfg.word_sync) {
        let dur = line.end_ms.saturating_sub(line.start_ms).max(400) as f64;
        let frac = ((smooth_pos_ms - line.start_ms as f64) / dur).clamp(0.0, 1.0) as f32;
        BlockFill::Sweep {
            unswept_alpha: motion.unswept_alpha,
            bright_alpha: depth.alpha,
            mode: SweepMode::Line { frac },
        }
    } else {
        BlockFill::Inactive(depth.alpha)
    };

    let main_params = PaintParams {
        align: line_align,
        base_font_f,
        base_line_h_f,
        paint_scale: depth.scale,
        blur_px: depth.blur,
        dist_abs,
        stagger_dy,
        glow: cfg.glow && motion.glow_alpha > 0.0,
        glow_alpha: motion.glow_alpha,
        glow_radius: motion.glow_radius,
        lift_px: motion.lift_px * cfg.bounce_level.clamp(0.0, 3.0),
        word_push: motion.word_push,
        stylized: cfg.stylized_animations,
        letter_wave: cfg.letter_wave,
        wave_elapsed,
        ui_scale: scale,
    };

    let main_el = paint_lyric_block(
        locked.rows.clone(),
        text_font.clone(),
        main_fill,
        main_params,
        total_h,
    );

    let bg_display = if cfg.show_background_vocals {
        locked.bg_display.clone()
    } else {
        None
    };
    let roman_text = if cfg.romanize_lyrics {
        line.romanization_text.clone()
    } else {
        None
    };
    let trans_text = if cfg.translate_lyrics {
        line.translation_text.clone()
    } else {
        None
    };

    if bg_display.is_some() || roman_text.is_some() || trans_text.is_some() {
        let base_inactive_color = white_alpha(depth.alpha);
        let bg_align = if cfg.theme == LyricsTheme::AppleMusic {
            RowAlign::Right
        } else {
            line_align
        };

        let bg_el: Option<AnyElement> = bg_display.map(|bg_txt| {
            let bg_line_h_f = bg_font_f * 1.24;
            let bg_row_count = locked.bg_rows.len().max(1);
            let bg_total_h = px((bg_row_count as f32) * bg_line_h_f + sf(2.0, scale));
            let bg_own_active = line
                .background_start_ms
                .zip(line.background_end_ms)
                .is_some_and(|(s, e)| pos_ms >= s && pos_ms < e);
            let bg_unswept = motion.unswept_alpha * 0.85;
            let bg_inactive = if is_active {
                bg_unswept
            } else {
                depth.alpha * 0.85
            };

            let bg_fill = if !motion.sweep {
                if bg_own_active || (is_active && pos_ms >= line.end_ms) {
                    let t = line
                        .background_start_ms
                        .map(|s| ((pos_ms.saturating_sub(s)) as f32 / 250.0).clamp(0.0, 1.0))
                        .unwrap_or_else(|| {
                            ((pos_ms.saturating_sub(line.end_ms)) as f32 / 250.0).clamp(0.0, 1.0)
                        });
                    BlockFill::Crossfade {
                        from_a: bg_inactive,
                        to_a: 0.92,
                        t,
                    }
                } else {
                    BlockFill::Inactive(bg_inactive)
                }
            } else if !line.background_words.is_empty() && cfg.word_sync {
                let bg_spans = resolve_word_byte_ranges(&bg_txt, &line.background_words);
                let first_s = line.background_words.iter().map(|w| w.start_ms).min().unwrap_or(0);
                let last_e = line.background_words.iter().map(|w| w.end_ms).max().unwrap_or(0);
                if pos_ms < first_s {
                    BlockFill::Inactive(bg_inactive)
                } else if pos_ms >= last_e {
                    BlockFill::Inactive(if is_active || bg_own_active { 0.92 } else { bg_inactive })
                } else if !bg_spans.is_empty() {
                    BlockFill::Sweep {
                        unswept_alpha: bg_unswept,
                        bright_alpha: 0.92,
                        mode: SweepMode::Word {
                            word_spans: bg_spans,
                            pos_ms: smooth_pos_ms,
                        },
                    }
                } else {
                    BlockFill::Inactive(bg_inactive)
                }
            } else if let (Some(bs), Some(be)) =
                (line.background_start_ms, line.background_end_ms)
            {
                if pos_ms >= bs && pos_ms < be {
                    let dur = be.saturating_sub(bs).max(300) as f64;
                    let frac = ((smooth_pos_ms - bs as f64) / dur).clamp(0.0, 1.0) as f32;
                    BlockFill::Sweep {
                        unswept_alpha: bg_unswept,
                        bright_alpha: 0.92,
                        mode: SweepMode::Line { frac },
                    }
                } else if pos_ms >= be && is_active {
                    BlockFill::Inactive(0.92)
                } else {
                    BlockFill::Inactive(bg_inactive)
                }
            } else if is_active && pos_ms >= line.end_ms {
                let t = ((pos_ms.saturating_sub(line.end_ms)) as f32 / 250.0).clamp(0.0, 1.0);
                BlockFill::Crossfade {
                    from_a: bg_unswept,
                    to_a: 0.92,
                    t,
                }
            } else {
                BlockFill::Inactive(bg_inactive)
            };

            let bg_params = PaintParams {
                align: bg_align,
                base_font_f: bg_font_f,
                base_line_h_f: bg_line_h_f,
                paint_scale: 1.0,
                blur_px: if bg_own_active { 0.0 } else { depth.blur },
                dist_abs,
                stagger_dy,
                glow: cfg.glow && motion.glow_alpha > 0.0 && (is_active || bg_own_active),
                glow_alpha: motion.glow_alpha * 0.7,
                glow_radius: motion.glow_radius * 0.8,
                lift_px: 0.0,
                word_push: false,
                stylized: cfg.stylized_animations,
                letter_wave: false,
                wave_elapsed,
                ui_scale: scale,
            };

            paint_lyric_block(
                locked.bg_rows.clone(),
                bg_font.clone(),
                bg_fill,
                bg_params,
                bg_total_h,
            )
        });

        let align_text = |d: gpui::Div| -> gpui::Div {
            match line_align {
                RowAlign::Left => d,
                RowAlign::Center => d.text_center(),
                RowAlign::Right => d.text_right(),
            }
        };

        return div()
            .w_full()
            .flex()
            .flex_col()
            .gap(s(3.0, scale))
            .map(|el| match line_align {
                RowAlign::Left => el.items_start(),
                RowAlign::Center => el.items_center(),
                RowAlign::Right => el.items_end(),
            })
            .child(main_el)
            .when_some(bg_el, |col, bg| col.child(bg))
            .when_some(roman_text, |col, txt| {
                col.child(
                    align_text(
                        div()
                            .w_full()
                            .text_size(s((cfg.font_size * 0.54).max(12.0), scale))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(if is_active {
                                theme::text_secondary()
                            } else {
                                base_inactive_color
                            }),
                    )
                    .child(txt),
                )
            })
            .when_some(trans_text, |col, txt| {
                col.child(
                    align_text(
                        div()
                            .w_full()
                            .text_size(s((cfg.font_size * 0.58).max(13.0), scale))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if is_active {
                                rgba(0xC8D4FFEC)
                            } else {
                                rgba(0xC8D4FF55)
                            }),
                    )
                    .child(txt),
                )
            })
            .into_any_element();
    }

    main_el
}
