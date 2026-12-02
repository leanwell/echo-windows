use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Bounds, ContentMask, Entity, FontWeight, InteractiveElement, IntoElement,
    MouseButton, ObjectFit, ParentElement, Pixels, Rgba, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, StyledImage as _, TextRun, Window, canvas, div, font,
    hsla, img, point, px, relative, rgba, size, svg,
};

use crate::models::{
    ExpandedTab, LoadState, LyricLine, LyricWord, LyricsAlign, LyricsData, LyricsSettings,
    LyricsTheme, RepeatMode, SyncKind, Track, format_duration, format_millis,
};
use crate::state::EchoState;
use crate::ui::carousel::{ContextMenuItem, ContextMenuRequest, OpenContextMenuFn};
use crate::ui::motion::{self, MotionProfile};
use crate::ui::theme::{self, s, sf, so};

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
    pub lyrics_line_bounds: Rc<RefCell<HashMap<usize, Bounds<Pixels>>>>,
    pub drag_source_idx: Rc<Cell<Option<usize>>>,
    pub drag_target_idx: Rc<Cell<Option<usize>>>,
    pub drag_start_y: Rc<Cell<f32>>,
    pub drag_active: Rc<Cell<bool>>,
    pub cover_hovered: Rc<Cell<bool>>,
    pub lyrics_btn_hovered: Rc<Cell<bool>>,
    pub fs_btn_hovered: Rc<Cell<bool>>,
    pub mobile_back_hovered: Rc<Cell<bool>>,
    pub back_to_top_hovered: Rc<Cell<bool>>,
    pub resume_btn_hovered: Rc<Cell<bool>>,
    pub fs_tabs_hovered: Rc<Cell<bool>>,
    pub fs_seeker_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub fs_seeker_hovered: Rc<Cell<bool>>,
    pub fs_seeker_hover_frac: Rc<Cell<Option<f32>>>,
    pub fs_seeker_dragging: Rc<Cell<bool>>,
    pub wave_start: Instant,
    pub line_transition_idx: Option<usize>,
    pub prev_active_idx: Option<usize>,
    pub line_transition_at: Instant,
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
            lyrics_line_bounds: Rc::new(RefCell::new(HashMap::new())),
            drag_source_idx: Rc::new(Cell::new(None)),
            drag_target_idx: Rc::new(Cell::new(None)),
            drag_start_y: Rc::new(Cell::new(0.0)),
            drag_active: Rc::new(Cell::new(false)),
            cover_hovered: Rc::new(Cell::new(false)),
            lyrics_btn_hovered: Rc::new(Cell::new(false)),
            fs_btn_hovered: Rc::new(Cell::new(false)),
            mobile_back_hovered: Rc::new(Cell::new(false)),
            back_to_top_hovered: Rc::new(Cell::new(false)),
            resume_btn_hovered: Rc::new(Cell::new(false)),
            fs_tabs_hovered: Rc::new(Cell::new(false)),
            fs_seeker_bounds: Rc::new(Cell::new(None)),
            fs_seeker_hovered: Rc::new(Cell::new(false)),
            fs_seeker_hover_frac: Rc::new(Cell::new(None)),
            fs_seeker_dragging: Rc::new(Cell::new(false)),
            wave_start: Instant::now(),
            line_transition_idx: None,
            prev_active_idx: None,
            line_transition_at: Instant::now(),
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
    ) = {
        let state = state_entity.read(cx);
        let cur = state.current_track().cloned();
        let img = state.active_cover_hi.clone().or_else(|| {
            cur.as_ref()
                .and_then(|t| t.thumbnail_url.as_deref())
                .and_then(|u| state.get_image(u))
        });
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
        )
    };

    let viewport = window.viewport_size();
    let vp_w = f32::from(viewport.width).max(360.0);
    let vp_h = f32::from(viewport.height).max(400.0);
    let is_mobile = vp_w < 900.0;

    if is_mobile && handles.mobile_lyrics_open.get() {
        let mobile_col_w = (vp_w - 28.0).clamp(240.0, sf(620.0, scale));
        let back_flag = handles.mobile_lyrics_open.clone();
        let back_hovered = handles.mobile_back_hovered.get();
        let back_hover_cell = handles.mobile_back_hovered.clone();
        let back_hover_reset = handles.mobile_back_hovered.clone();
        let notify_back_hover = on_notify.clone();
        let notify_back = on_notify.clone();
        let lyrics_view = render_lyrics(
            state_entity,
            handles,
            pos_ms,
            dur_ms,
            on_notify,
            scale,
            window,
            cx,
        );

        return div()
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
                    .child(lyrics_view)
                    .child(
                        div()
                            .id("mobile-lyrics-back-zone")
                            .absolute()
                            .top_0()
                            .left_0()
                            .w(s(76.0, scale))
                            .h(s(76.0, scale))
                            .p(s(8.0, scale))
                            .flex()
                            .items_start()
                            .justify_start()
                            .on_hover(move |hovered, _, cx| {
                                if back_hover_cell.replace(*hovered) != *hovered {
                                    notify_back_hover(cx);
                                }
                            })
                            .child({
                                let back_op = motion::spring(
                                    "expanded-mobile-lyrics-back-op",
                                    if back_hovered { 1.0 } else { 0.0 },
                                    MotionProfile::Hover,
                                )
                                .clamp(0.0, 1.0);
                                let btn = div()
                                    .id("expanded-mobile-lyrics-back")
                                    .size(s(36.0, scale))
                                    .rounded(s(18.0, scale))
                                    .border_1()
                                    .border_color(theme::glass_rim_border())
                                    .opacity(back_op)
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .tooltip(move |_, cx| theme::TooltipPill::build("Back", scale, cx))
                                    .on_click(move |_, _, cx| {
                                        cx.stop_propagation();
                                        back_hover_reset.set(false);
                                        back_flag.set(false);
                                        notify_back(cx);
                                    })
                                    .child(
                                        svg()
                                            .path("icons/chevron-left.svg")
                                            .size(s(20.0, scale))
                                            .text_color(theme::text_primary()),
                                    );
                                theme::apply_smooth_hover(
                                    btn,
                                    "expanded-mobile-lyrics-back",
                                    rgba(0x141022CC),
                                    theme::active_pill(),
                                )
                            }),
                    ),
            )
            .into_any_element();
    }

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
        .when_some(cover_image, |el, render_img| {
            el.child(
                img(render_img)
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .rounded(s(16.0, scale)),
            )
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
        let mobile_col_w = (vp_w - 32.0).clamp(240.0, sf(540.0, scale));
        let mobile_scrolled = (-f32::from(handles.mobile_scroll.offset().y)) > 120.0;
        let mobile_hover_cell = handles.up_next_hovered.clone();
        let top_btn_hover_cell = handles.back_to_top_hovered.clone();
        let top_btn_visible = handles.up_next_hovered.get() || handles.back_to_top_hovered.get();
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

        return div()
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
                                        on_notify,
                                        cover_size,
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
            .into_any_element();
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
                .child(
                    div()
                        .w_full()
                        .text_center()
                        .text_size(s(22.0, scale))
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme::text_primary())
                        .truncate()
                        .child(track.title.clone()),
                )
                .child(
                    div()
                        .w_full()
                        .text_center()
                        .text_size(s(14.0, scale))
                        .text_color(theme::text_secondary())
                        .truncate()
                        .child(meta),
                ),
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
                                        .bg(theme::accent_seeker()),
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
                                    .border_color(theme::accent_seeker()),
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
                .text_color(if highlighted {
                    theme::text_primary()
                } else {
                    theme::text_secondary()
                }),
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
    let row_pitch = sf(70.0, scale) + sf(10.0, scale);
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
        theme::apply_smooth_hover(row, row_id, base_bg, theme::glass_surface_hover())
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
            )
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
                    let rel_y = f32::from(event.position.y) - f32::from(bounds.origin.y) + scroll_y;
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
                .children(rows_iter)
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
                        .children(rows_iter),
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

#[allow(clippy::too_many_arguments)]
fn render_lyrics(
    state_entity: &Entity<EchoState>,
    handles: &mut ExpandedScrollHandles,
    pos_ms: u64,
    dur_ms: u64,
    on_notify: Rc<dyn Fn(&mut App) + 'static>,
    scale: f32,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let state = state_entity.read(cx);
    let current_id = state.current_track().map(|t| t.id.clone());
    if handles.lyrics_track_id != current_id {
        handles.lyrics_track_id = current_id.clone();
        handles.lyrics_manual_scroll.set(false);
        handles.last_auto_scrolled_line = None;
        handles.line_transition_idx = None;
        handles.prev_active_idx = None;
        handles.lyrics_line_bounds.borrow_mut().clear();
    }

    if current_id.is_none() {
        return div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .text_size(s(16.0, scale))
            .text_color(theme::text_secondary())
            .child("Play a track to load synchronized lyrics.")
            .into_any_element();
    }

    let cfg = state.lyrics_settings.clone();
    let adj_pos_ms = (pos_ms as i64 + cfg.offset_ms).max(0) as u64;
    let center = cfg.align == LyricsAlign::Center;
    let wave_elapsed = handles.wave_start.elapsed().as_secs_f32();

    match &state.lyrics {
        LoadState::Loading => div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .text_size(s(18.0, scale))
            .text_color(theme::text_secondary())
            .child("Loading Better Lyrics...")
            .into_any_element(),
        LoadState::Idle => div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(s(12.0, scale))
            .child(
                div()
                    .text_size(s(18.0, scale))
                    .text_color(theme::text_secondary())
                    .child("No synchronized lyrics found for this track."),
            )
            .child({
                let btn = div()
                    .id("lyrics-retry-idle")
                    .px(s(16.0, scale))
                    .py(s(8.0, scale))
                    .rounded(s(16.0, scale))
                    .border_1()
                    .border_color(theme::glass_border())
                    .cursor_pointer()
                    .text_size(s(14.0, scale))
                    .text_color(theme::text_primary())
                    .on_click({
                        let entity = state_entity.clone();
                        move |_, _, cx| entity.update(cx, |s, cx| s.retry_lyrics(cx))
                    })
                    .child("Check Again");
                theme::apply_smooth_hover(
                    btn,
                    "lyrics-retry-idle",
                    theme::glass_surface(),
                    theme::active_pill(),
                )
            })
            .into_any_element(),
        LoadState::Error(msg) => div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(s(12.0, scale))
            .child(
                div()
                    .text_size(s(16.0, scale))
                    .text_color(theme::text_primary())
                    .child(msg.clone()),
            )
            .child(
                div()
                    .id("lyrics-retry-err")
                    .px(s(16.0, scale))
                    .py(s(8.0, scale))
                    .rounded(s(16.0, scale))
                    .bg(theme::active_pill())
                    .cursor_pointer()
                    .text_size(s(14.0, scale))
                    .text_color(theme::text_primary())
                    .on_click({
                        let entity = state_entity.clone();
                        move |_, _, cx| entity.update(cx, |s, cx| s.retry_lyrics(cx))
                    })
                    .child("Retry"),
            )
            .into_any_element(),
        LoadState::Loaded(data) => {
            let active_idx = active_lyric_index(data, adj_pos_ms);
            if active_idx != handles.line_transition_idx {
                handles.prev_active_idx = handles.line_transition_idx;
                handles.line_transition_idx = active_idx;
                handles.line_transition_at = Instant::now();
            }
            let trans_raw =
                (handles.line_transition_at.elapsed().as_secs_f32() / 0.28).clamp(0.0, 1.0);
            let ease_out = 1.0 - (1.0 - trans_raw).powi(3);
            let manual_scrolled = handles.lyrics_manual_scroll.get();

            // Center active lyric vertically inside the viewport when auto-scrolling is active.
            if !manual_scrolled {
                if let Some(idx) = active_idx {
                    if let (Some(vp_bounds), Some(line_bounds)) = (
                        handles.lyrics_viewport_bounds.get(),
                        handles.lyrics_line_bounds.borrow().get(&idx).copied(),
                    ) {
                        let current_y = (-f32::from(handles.lyrics.offset().y)).max(0.0);
                        let max_y = f32::from(handles.lyrics.max_offset().height).max(0.0);
                        let delta_center =
                            f32::from(line_bounds.center().y) - f32::from(vp_bounds.center().y);
                        let target_y = (current_y + delta_center).clamp(0.0, max_y);
                        if (target_y - current_y).abs() > 2.0 {
                            let step_y = current_y + (target_y - current_y) * 0.24;
                            handles.lyrics.set_offset(point(px(0.0), px(-step_y)));
                        }
                        handles.last_auto_scrolled_line = Some(idx);
                    } else if handles.last_auto_scrolled_line != Some(idx) {
                        handles.last_auto_scrolled_line = Some(idx);
                        handles.lyrics.scroll_to_item(idx);
                    }
                } else if data.sync_kind == SyncKind::Plain
                    && cfg.auto_scroll_unsynced
                    && dur_ms > 0
                {
                    let max_y = f32::from(handles.lyrics.max_offset().height).max(0.0);
                    if max_y > 1.0 {
                        let current_y = (-f32::from(handles.lyrics.offset().y)).max(0.0);
                        let frac = (adj_pos_ms as f32 / dur_ms as f32).clamp(0.0, 1.0);
                        let target_y = frac * max_y;
                        if (target_y - current_y).abs() > 1.5 {
                            let step_y = current_y + (target_y - current_y) * 0.12;
                            handles.lyrics.set_offset(point(px(0.0), px(-step_y)));
                        }
                    }
                }
            }

            let vp_h = handles
                .lyrics_viewport_bounds
                .get()
                .map(|b| f32::from(b.size.height))
                .unwrap_or(520.0);
            let avail_w = handles
                .lyrics_viewport_bounds
                .get()
                .map(|b| (f32::from(b.size.width) - sf(44.0, scale)).max(220.0))
                .unwrap_or_else(|| sf(560.0, scale));
            let half_pad = px((vp_h * 0.42).max(120.0));

            let lyrics_bar_visible =
                handles.lyrics_hovered.get() || handles.lyrics_bar_dragging.get();
            let scrollbar = render_v_scrollbar(
                "lyrics-v-scrollbar",
                handles.lyrics.clone(),
                handles.lyrics_bar_bounds.clone(),
                handles.lyrics_bar_dragging.clone(),
                Some(handles.lyrics_manual_scroll.clone()),
                lyrics_bar_visible,
                scale,
            );

            let vp_bounds_cell = handles.lyrics_viewport_bounds.clone();
            let lyrics_hover_cell = handles.lyrics_hovered.clone();
            let manual_scroll_wheel = handles.lyrics_manual_scroll.clone();
            let manual_scroll_btn = handles.lyrics_manual_scroll.clone();
            let notify_wheel = on_notify.clone();
            let notify_lyrics_hover = on_notify.clone();
            let notify_resume_hover = on_notify.clone();
            let notify_btn = on_notify;
            let scroll_for_btn = handles.lyrics.clone();
            let vp_for_btn = handles.lyrics_viewport_bounds.clone();
            let line_bounds_for_btn = handles.lyrics_line_bounds.clone();
            let resume_hovered = handles.resume_btn_hovered.get();
            let resume_hover_cell = handles.resume_btn_hovered.clone();
            let show_resume_btn = manual_scrolled
                && (data.sync_kind != SyncKind::Plain || cfg.auto_scroll_unsynced);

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
                                .child(div().flex_none().w_full().h(half_pad))
                                .children(data.lines.iter().enumerate().map(|(idx, line)| {
                                    let is_active = active_idx == Some(idx);
                                    let is_outgoing = !is_active
                                        && handles.prev_active_idx == Some(idx)
                                        && trans_raw < 1.0;
                                    let dist = active_idx.map_or(1, |a| idx.abs_diff(a));
                                    let target_inactive_alpha = if !cfg.focus_fade {
                                        0.60f32
                                    } else if cfg.theme == LyricsTheme::Spotlight {
                                        match dist {
                                            1 => 0.30,
                                            2 => 0.18,
                                            _ => 0.10,
                                        }
                                    } else {
                                        match dist {
                                            1 => 0.42,
                                            2 => 0.28,
                                            _ => 0.18,
                                        }
                                    };
                                    let is_timed = data.sync_kind != SyncKind::Plain;
                                    let line_start = line.start_ms;
                                    let lb_map = handles.lyrics_line_bounds.clone();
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
                                        .when(center, |el| el.items_center())
                                        .when(!center, |el| el.items_start())
                                        .when(is_timed, |el| {
                                            let target_ms =
                                                (line_start as i64 - cfg.offset_ms).max(0) as u64;
                                            let entity = state_entity.clone();
                                            let line_id = format!("lyric-line-{idx}");
                                            let clickable = el.cursor_pointer().on_click(
                                                move |_, _, cx| {
                                                    manual_click.set(false);
                                                    entity.update(cx, |s, cx| {
                                                        s.seek_to(
                                                            Duration::from_millis(target_ms),
                                                            cx,
                                                        );
                                                    });
                                                },
                                            );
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
                                                    lb_map.borrow_mut().insert(idx, bounds);
                                                },
                                                |_, _, _, _| {},
                                            )
                                            .size_full()
                                            .absolute()
                                            .inset_0(),
                                        )
                                        .child(render_lyric_line_text(
                                            line,
                                            is_active,
                                            is_outgoing,
                                            ease_out,
                                            target_inactive_alpha,
                                            data.sync_kind,
                                            adj_pos_ms,
                                            wave_elapsed,
                                            avail_w,
                                            &cfg,
                                            scale,
                                            window,
                                        ))
                                }))
                                .child(div().flex_none().w_full().h(half_pad)),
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
                                        if let (Some(idx), Some(vp)) =
                                            (active_idx, vp_for_btn.get())
                                            && let Some(lb) =
                                                line_bounds_for_btn.borrow().get(&idx).copied()
                                        {
                                            let cur = (-f32::from(scroll_for_btn.offset().y)).max(0.0);
                                            let max_y = f32::from(
                                                scroll_for_btn.max_offset().height,
                                            )
                                            .max(0.0);
                                            let target = (cur
                                                + (f32::from(lb.center().y)
                                                    - f32::from(vp.center().y)))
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
                .when_some(scrollbar, |row, sb| row.child(sb))
                .into_any_element()
        }
    }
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
) -> Vec<(usize, usize, String)> {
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
            rows.push((row_start, row_end, text[row_start..row_end].to_string()));
            row_start = t0;
            row_end = t1;
        }
    }
    rows.push((row_start, row_end, text[row_start..row_end].to_string()));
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

#[allow(clippy::too_many_arguments)]
fn render_lyric_line_text(
    line: &LyricLine,
    is_active: bool,
    is_outgoing: bool,
    ease_out: f32,
    target_inactive_alpha: f32,
    sync_kind: SyncKind,
    pos_ms: u64,
    wave_elapsed: f32,
    avail_w: f32,
    cfg: &LyricsSettings,
    scale: f32,
    window: &Window,
) -> AnyElement {
    let center = cfg.align == LyricsAlign::Center;
    let base_inactive_color = white_alpha(target_inactive_alpha);
    let active_mult = if cfg.stylized_animations {
        1.0 + 0.06 * ease_out
    } else {
        1.0
    };
    let line_font_size_f = if is_active {
        cfg.font_size * active_mult
    } else if is_outgoing && cfg.stylized_animations {
        cfg.font_size * (1.0 + 0.06 * (1.0 - ease_out))
    } else {
        cfg.font_size
    };
    let font_px = s(line_font_size_f, scale);
    let line_h_f = f32::from(font_px) * 1.24;
    let line_h = px(line_h_f);
    let text_font = font(theme::FONT_FAMILY).bold();

    let rows = wrap_text_rows(&line.text, &text_font, font_px, px(avail_w), window);
    let row_count = rows.len().max(1);
    let total_h = px((row_count as f32) * line_h_f + sf(4.0, scale));

    let word_ranges = resolve_word_byte_ranges(&line.text, &line.words);
    let has_word_timing = sync_kind == SyncKind::RichWord && cfg.word_sync && !word_ranges.is_empty();
    let (sweep_byte_start, sweep_byte_end, word_frac) = if is_active && has_word_timing {
        if let Some((b0, b1, w_start, w_end)) =
            word_ranges.iter().copied().find(|w| pos_ms < w.3)
        {
            let dur = w_end.saturating_sub(w_start).max(120) as f32;
            let frac = ((pos_ms.saturating_sub(w_start)) as f32 / dur).clamp(0.0, 1.0);
            (b0, b1, frac)
        } else {
            (line.text.len(), line.text.len(), 1.0)
        }
    } else if is_active && sync_kind == SyncKind::Line && cfg.stylized_animations {
        let dur = line.end_ms.saturating_sub(line.start_ms).max(400) as f32;
        let frac = ((pos_ms.saturating_sub(line.start_ms)) as f32 / dur).clamp(0.0, 1.0);
        (0, line.text.len(), frac)
    } else {
        (line.text.len(), line.text.len(), 1.0)
    };

    let show_glow = cfg.glow && cfg.theme != LyricsTheme::Minimal;
    let glow_max_alpha = if matches!(cfg.theme, LyricsTheme::Hdr | LyricsTheme::Spotlight) {
        0.22f32
    } else {
        0.13f32
    };
    let stylized = cfg.stylized_animations;
    let letter_wave = cfg.letter_wave;
    let full_text_len = line.text.len();

    let inactive_line_alpha = if is_outgoing && stylized {
        target_inactive_alpha + (1.0 - target_inactive_alpha) * (1.0 - ease_out)
    } else if sync_kind == SyncKind::Plain {
        0.92
    } else {
        target_inactive_alpha
    };

    let main_el: AnyElement = if is_active {
        let rows_paint = rows;
        let font_paint = text_font.clone();
        div()
            .w_full()
            .h(total_h)
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, cx| {
                        let entry_alpha = if stylized { 0.45 + 0.55 * ease_out } else { 1.0 };
                        let dim_alpha = 0.28f32;
                        let dim_color: gpui::Hsla = white_alpha(dim_alpha).into();
                        let bright_color: gpui::Hsla = white_alpha(entry_alpha).into();
                        let glow_color: gpui::Hsla =
                            white_alpha(glow_max_alpha * entry_alpha).into();

                        let mut global_char_idx = 0usize;

                        for (row_idx, (row_start, row_end, row_text)) in
                            rows_paint.iter().enumerate()
                        {
                            let len = row_text.len();
                            if len == 0 {
                                continue;
                            }
                            let display: SharedString = row_text.clone().into();
                            let make_run = |color: gpui::Hsla| TextRun {
                                len,
                                font: font_paint.clone(),
                                color,
                                background_color: None,
                                underline: None,
                                strikethrough: None,
                            };

                            let dim_line = window.text_system().shape_line(
                                display.clone(),
                                font_px,
                                &[make_run(dim_color)],
                                None,
                            );
                            let row_x = if center {
                                bounds.origin.x + (bounds.size.width - dim_line.width) * 0.5
                            } else {
                                bounds.origin.x
                            };
                            let row_y = bounds.origin.y + px(row_idx as f32 * line_h_f);

                            let word_lift = if stylized && has_word_timing {
                                let t_lift = 1.0 - (1.0 - word_frac).powi(2);
                                -1.4 * scale * t_lift
                            } else {
                                0.0
                            };

                            let sweep_px = if (!stylized && !has_word_timing)
                                || *row_end <= sweep_byte_start
                            {
                                f32::from(dim_line.width) + 24.0
                            } else if *row_start >= sweep_byte_end {
                                -1.0
                            } else {
                                let local_s = sweep_byte_start.saturating_sub(*row_start).min(len);
                                let local_e = sweep_byte_end.saturating_sub(*row_start).min(len);
                                let x0 = f32::from(dim_line.x_for_index(local_s));
                                let x1 = f32::from(dim_line.x_for_index(local_e));
                                x0 + (x1 - x0) * word_frac
                            };

                            if letter_wave {
                                // Gentle per-character wave weighted on the currently sung region.
                                let row_char_offsets: Vec<(usize, usize, char)> = row_text
                                    .char_indices()
                                    .map(|(b0, ch)| (b0, b0 + ch.len_utf8(), ch))
                                    .collect();
                                for (b0, b1, ch) in row_char_offsets {
                                    let gb = *row_start + b0;
                                    let x_left = dim_line.x_for_index(b0);
                                    let x_right = dim_line.x_for_index(b1);
                                    let mid_x = f32::from(x_left + x_right) * 0.5;
                                    let sweep_t = if !stylized && !has_word_timing {
                                        1.0
                                    } else {
                                        ((sweep_px - mid_x + 11.0) / 22.0).clamp(0.0, 1.0)
                                    };

                                    let wave_env = if has_word_timing {
                                        if gb >= sweep_byte_start && gb < sweep_byte_end {
                                            (word_frac * std::f32::consts::PI).sin()
                                        } else {
                                            0.0
                                        }
                                    } else {
                                        let pos_norm = gb as f32 / full_text_len.max(1) as f32;
                                        (-(pos_norm - word_frac).powi(2) * 18.0).exp()
                                    };
                                    let dy = ((wave_elapsed * 2.6)
                                        - (global_char_idx as f32 * 0.28))
                                        .sin()
                                        * (1.2 * scale)
                                        * wave_env;
                                    global_char_idx += 1;

                                    let mut ch_buf = [0u8; 4];
                                    let ch_str: SharedString =
                                        ch.encode_utf8(&mut ch_buf).to_string().into();
                                    let ch_len = ch_str.len();
                                    let ch_alpha =
                                        dim_alpha + (entry_alpha - dim_alpha) * sweep_t;
                                    let ch_origin = point(
                                        row_x + x_left,
                                        row_y + px(dy + word_lift * wave_env),
                                    );

                                    if show_glow && sweep_t > 0.08 {
                                        let g_run = TextRun {
                                            len: ch_len,
                                            font: font_paint.clone(),
                                            color: white_alpha(
                                                glow_max_alpha * entry_alpha * sweep_t,
                                            )
                                            .into(),
                                            background_color: None,
                                            underline: None,
                                            strikethrough: None,
                                        };
                                        let g_shape = window.text_system().shape_line(
                                            ch_str.clone(),
                                            font_px,
                                            &[g_run],
                                            None,
                                        );
                                        for (ox, oy) in
                                            [(-1.6, 0.0), (1.6, 0.0), (0.0, -1.6), (0.0, 1.6)]
                                        {
                                            let _ = g_shape.paint(
                                                point(ch_origin.x + px(ox), ch_origin.y + px(oy)),
                                                line_h,
                                                window,
                                                cx,
                                            );
                                        }
                                    }

                                    let c_run = TextRun {
                                        len: ch_len,
                                        font: font_paint.clone(),
                                        color: white_alpha(ch_alpha).into(),
                                        background_color: None,
                                        underline: None,
                                        strikethrough: None,
                                    };
                                    let c_shape = window.text_system().shape_line(
                                        ch_str,
                                        font_px,
                                        &[c_run],
                                        None,
                                    );
                                    let _ = c_shape.paint(ch_origin, line_h, window, cx);
                                }
                                continue;
                            }

                            let paint_y = row_y + px(word_lift * 0.45);
                            let _ = dim_line.paint(point(row_x, paint_y), line_h, window, cx);

                            if sweep_px > 0.0 {
                                if show_glow {
                                    let glow_w = (sweep_px + 14.0).max(0.0);
                                    let glow_mask = ContentMask {
                                        bounds: Bounds {
                                            origin: point(row_x - px(6.0), paint_y - px(6.0)),
                                            size: size(px(glow_w), px(line_h_f + 12.0)),
                                        },
                                    };
                                    let glow_line = window.text_system().shape_line(
                                        display.clone(),
                                        font_px,
                                        &[make_run(glow_color)],
                                        None,
                                    );
                                    window.with_content_mask(Some(glow_mask), |window| {
                                        for (ox, oy) in [
                                            (-1.8, 0.0),
                                            (1.8, 0.0),
                                            (0.0, -1.8),
                                            (0.0, 1.8),
                                            (-3.2, 0.0),
                                            (3.2, 0.0),
                                        ] {
                                            let _ = glow_line.paint(
                                                point(row_x + px(ox), paint_y + px(oy)),
                                                line_h,
                                                window,
                                                cx,
                                            );
                                        }
                                    });
                                }

                                let bright_w = (sweep_px + 2.0).max(0.0);
                                let bright_mask = ContentMask {
                                    bounds: Bounds {
                                        origin: point(row_x - px(2.0), paint_y - px(2.0)),
                                        size: size(px(bright_w), px(line_h_f + 4.0)),
                                    },
                                };
                                let bright_line = window.text_system().shape_line(
                                    display.clone(),
                                    font_px,
                                    &[make_run(bright_color)],
                                    None,
                                );
                                window.with_content_mask(Some(bright_mask), |window| {
                                    let _ = bright_line.paint(
                                        point(row_x, paint_y),
                                        line_h,
                                        window,
                                        cx,
                                    );
                                });

                                // Soft multi-step feathered leading edge slices cleanly through glyphs.
                                let feather_slices = [
                                    (0.0f32, 4.0f32, 0.78f32),
                                    (4.0, 5.0, 0.56),
                                    (9.0, 6.0, 0.36),
                                    (15.0, 7.0, 0.20),
                                ];
                                for (dx, slice_w, alpha) in feather_slices {
                                    let slice_color: gpui::Hsla =
                                        white_alpha(alpha * entry_alpha).into();
                                    let slice_line = window.text_system().shape_line(
                                        display.clone(),
                                        font_px,
                                        &[make_run(slice_color)],
                                        None,
                                    );
                                    let slice_mask = ContentMask {
                                        bounds: Bounds {
                                            origin: point(
                                                row_x + px(sweep_px + dx),
                                                paint_y - px(2.0),
                                            ),
                                            size: size(px(slice_w), px(line_h_f + 4.0)),
                                        },
                                    };
                                    window.with_content_mask(Some(slice_mask), |window| {
                                        let _ = slice_line.paint(
                                            point(row_x, paint_y),
                                            line_h,
                                            window,
                                            cx,
                                        );
                                    });
                                }
                            }
                        }
                    },
                )
                .size_full(),
            )
            .into_any_element()
    } else {
        let rows_paint = rows;
        let font_paint = text_font;
        div()
            .w_full()
            .h(total_h)
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, cx| {
                        let line_color: gpui::Hsla = white_alpha(inactive_line_alpha).into();
                        for (row_idx, (_, _, row_text)) in rows_paint.iter().enumerate() {
                            if row_text.is_empty() {
                                continue;
                            }
                            let run = TextRun {
                                len: row_text.len(),
                                font: font_paint.clone(),
                                color: line_color,
                                background_color: None,
                                underline: None,
                                strikethrough: None,
                            };
                            let shaped = window.text_system().shape_line(
                                row_text.clone().into(),
                                font_px,
                                &[run],
                                None,
                            );
                            let row_x = if center {
                                bounds.origin.x + (bounds.size.width - shaped.width) * 0.5
                            } else {
                                bounds.origin.x
                            };
                            let row_y = bounds.origin.y + px(row_idx as f32 * line_h_f);
                            let _ = shaped.paint(point(row_x, row_y), line_h, window, cx);
                        }
                    },
                )
                .size_full(),
            )
            .into_any_element()
    };

    let bg_vocals = if cfg.show_background_vocals {
        line.background_text.clone()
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

    if bg_vocals.is_some() || roman_text.is_some() || trans_text.is_some() {
        return div()
            .w_full()
            .flex()
            .flex_col()
            .gap(s(3.0, scale))
            .when(center, |el| el.items_center())
            .when(!center, |el| el.items_start())
            .child(main_el)
            .when_some(bg_vocals, |col, txt| {
                col.child(
                    div()
                        .w_full()
                        .text_size(s((cfg.font_size * 0.60).max(13.0), scale))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if is_active {
                            theme::text_secondary()
                        } else {
                            base_inactive_color
                        })
                        .when(center, |el| el.text_center())
                        .child(format!("({txt})")),
                )
            })
            .when_some(roman_text, |col, txt| {
                col.child(
                    div()
                        .w_full()
                        .text_size(s((cfg.font_size * 0.54).max(12.0), scale))
                        .font_weight(FontWeight::NORMAL)
                        .text_color(if is_active {
                            theme::text_secondary()
                        } else {
                            base_inactive_color
                        })
                        .when(center, |el| el.text_center())
                        .child(txt),
                )
            })
            .when_some(trans_text, |col, txt| {
                col.child(
                    div()
                        .w_full()
                        .text_size(s((cfg.font_size * 0.58).max(13.0), scale))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if is_active {
                            rgba(0xC8D4FFEC)
                        } else {
                            rgba(0xC8D4FF55)
                        })
                        .when(center, |el| el.text_center())
                        .child(txt),
                )
            })
            .into_any_element();
    }

    main_el
}

fn active_lyric_index(data: &LyricsData, pos_ms: u64) -> Option<usize> {
    if data.sync_kind == SyncKind::Plain || data.lines.is_empty() {
        return None;
    }
    let idx = data.lines.partition_point(|l| l.start_ms <= pos_ms);
    if idx == 0 { None } else { Some(idx - 1) }
}
