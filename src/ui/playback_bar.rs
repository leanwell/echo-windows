use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, Bounds, Entity, FocusHandle, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ObjectFit, ParentElement, Pixels, SharedString, StatefulInteractiveElement, Styled,
    StyledImage as _, Window, canvas, div, img, px, relative, svg,
};

use crate::models::{RepeatMode, format_millis};
use crate::state::EchoState;
use crate::ui::motion::{self, MotionProfile};
use crate::ui::theme::{self, s, sf, so};

pub struct PlaybackBarState {
    pub seeker_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub seeker_hovered: Rc<Cell<bool>>,
    pub seeker_hover_frac: Rc<Cell<Option<f32>>>,
    pub seeker_dragging: Rc<Cell<bool>>,
    pub volume_popover_open: bool,
    pub volume_btn_hovered: Rc<Cell<bool>>,
    pub volume_slider_hovered: Rc<Cell<bool>>,
    pub volume_btn_focused: Rc<Cell<bool>>,
    pub volume_focus_handle: FocusHandle,
    pub volume_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub volume_tip_visible: Rc<Cell<bool>>,
    pub volume_tip_fading: Rc<Cell<bool>>,
    pub volume_tip_anim_gen: Cell<u64>,
    pub volume_dragging: Rc<Cell<bool>>,
    pub marquee_start: Rc<Cell<Instant>>,
    pub marquee_track_id: Rc<RefCell<Option<String>>>,
    pub marquee_needed: Rc<Cell<bool>>,
    pub title_view_w: Rc<Cell<f32>>,
    pub title_content_w: Rc<Cell<f32>>,
    pub meta_view_w: Rc<Cell<f32>>,
    pub meta_content_w: Rc<Cell<f32>>,
}

impl PlaybackBarState {
    pub fn new(volume_focus_handle: FocusHandle) -> Self {
        Self {
            seeker_bounds: Rc::new(Cell::new(None)),
            seeker_hovered: Rc::new(Cell::new(false)),
            seeker_hover_frac: Rc::new(Cell::new(None)),
            seeker_dragging: Rc::new(Cell::new(false)),
            volume_popover_open: false,
            volume_btn_hovered: Rc::new(Cell::new(false)),
            volume_slider_hovered: Rc::new(Cell::new(false)),
            volume_btn_focused: Rc::new(Cell::new(false)),
            volume_focus_handle,
            volume_bounds: Rc::new(Cell::new(None)),
            volume_tip_visible: Rc::new(Cell::new(false)),
            volume_tip_fading: Rc::new(Cell::new(false)),
            volume_tip_anim_gen: Cell::new(0),
            volume_dragging: Rc::new(Cell::new(false)),
            marquee_start: Rc::new(Cell::new(Instant::now())),
            marquee_track_id: Rc::new(RefCell::new(None)),
            marquee_needed: Rc::new(Cell::new(false)),
            title_view_w: Rc::new(Cell::new(0.0)),
            title_content_w: Rc::new(Cell::new(0.0)),
            meta_view_w: Rc::new(Cell::new(0.0)),
            meta_content_w: Rc::new(Cell::new(0.0)),
        }
    }
}

pub(crate) fn marquee_offset(
    view_w: f32,
    content_w: f32,
    elapsed_secs: f32,
    scale: f32,
    needed: &Cell<bool>,
) -> (f32, bool, f32) {
    let gap = (48.0 * scale).max(24.0);
    if view_w <= 1.0 || content_w <= view_w + 2.0 {
        return (0.0, false, gap);
    }
    needed.set(true);
    let cycle = content_w + gap;
    let speed = (34.0 * scale).max(14.0);
    let pause_start = 2.0;
    let scroll_dur = cycle / speed;
    let period = pause_start + scroll_dur;
    let phase = elapsed_secs % period;
    let offset = if phase < pause_start {
        0.0
    } else {
        ((phase - pause_start) * speed).min(cycle)
    };
    (offset, true, gap)
}

#[allow(clippy::too_many_arguments)]
fn render_playback_title_item(
    id: SharedString,
    title: String,
    title_size: Pixels,
    state_entity: &Entity<EchoState>,
    track: crate::models::Track,
    measure_cell: Option<Rc<Cell<f32>>>,
) -> gpui::Stateful<gpui::Div> {
    let st = state_entity.clone();
    div()
        .id(id)
        .relative()
        .flex_none()
        .whitespace_nowrap()
        .text_size(title_size)
        .font_weight(FontWeight::BOLD)
        .text_color(theme::text_primary())
        .cursor_pointer()
        .hover(|s_el| s_el.underline())
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            let t = track.clone();
            st.update(cx, |s, cx| {
                s.open_track_album_or_artist(t, cx);
            });
        })
        .child(title)
        .when_some(measure_cell, |el, cell| {
            el.child(
                canvas(
                    move |bounds, _, _| {
                        cell.set(f32::from(bounds.size.width));
                    },
                    |_, _, _, _| {},
                )
                .size_full()
                .absolute()
                .inset_0(),
            )
        })
}

#[allow(clippy::too_many_arguments)]
fn render_playback_meta_item(
    id_prefix: &'static str,
    track: &crate::models::Track,
    meta_size: Pixels,
    scale: f32,
    state_entity: &Entity<EchoState>,
    measure_cell: Option<Rc<Cell<f32>>>,
) -> gpui::Div {
    let track_artist = track.clone();
    let track_album = track.clone();
    let st_artist = state_entity.clone();
    let st_album = state_entity.clone();

    div()
        .relative()
        .flex_none()
        .flex()
        .flex_row()
        .items_center()
        .gap(s(5.0, scale))
        .whitespace_nowrap()
        .text_size(meta_size)
        .text_color(theme::text_secondary())
        .child(
            div()
                .id(SharedString::from(format!("{id_prefix}-artist")))
                .flex_none()
                .whitespace_nowrap()
                .cursor_pointer()
                .hover(|s_el| s_el.text_color(theme::text_primary()).underline())
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    let t = track_artist.clone();
                    st_artist.update(cx, |s, cx| {
                        s.open_track_artist(t, cx);
                    });
                })
                .child(track.artist.clone()),
        )
        .when_some(track.album.clone(), |row, album_name| {
            row.child(div().flex_none().child("·")).child(
                div()
                    .id(SharedString::from(format!("{id_prefix}-album")))
                    .flex_none()
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .hover(|s_el| s_el.text_color(theme::text_primary()).underline())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        let t = track_album.clone();
                        st_album.update(cx, |s, cx| {
                            s.open_track_album(t, cx);
                        });
                    })
                    .child(album_name),
            )
        })
        .when_some(track.year.clone(), |row, yr| {
            row.child(div().flex_none().text_color(theme::text_muted()).child("·"))
                .child(
                    div()
                        .flex_none()
                        .whitespace_nowrap()
                        .text_color(theme::text_muted())
                        .child(yr),
                )
        })
        .when_some(measure_cell, |el, cell| {
            el.child(
                canvas(
                    move |bounds, _, _| {
                        cell.set(f32::from(bounds.size.width));
                    },
                    |_, _, _, _| {},
                )
                .size_full()
                .absolute()
                .inset_0(),
            )
        })
}

fn pointer_fraction(pos_x: Pixels, bounds: Bounds<Pixels>) -> f32 {
    let width = f32::from(bounds.size.width).max(1.0);
    let rel_x = (f32::from(pos_x) - f32::from(bounds.origin.x)) / width;
    rel_x.clamp(0.0, 1.0)
}

#[allow(clippy::too_many_arguments)]
pub fn render_playback_bar(
    state_entity: &Entity<EchoState>,
    bar_state: &mut PlaybackBarState,
    frosted_opacity: f32,
    on_toggle_volume_popover: impl Fn(&mut App) + 'static,
    on_volume_hover_change: impl Fn(bool, &mut App) + Clone + 'static,
    on_volume_adjust: impl Fn(&mut App) + Clone + 'static,
    on_bar_change: impl Fn(&mut App) + Clone + 'static,
    window: &Window,
    cx: &mut App,
) -> impl IntoElement {
    let state = state_entity.read(cx);
    let scale = state.ui_scale;
    let current = state.current_track().cloned();
    let is_playing = state.is_playing;
    let is_buffering = state.is_buffering;
    let shuffle = state.shuffle;
    let repeat_mode = state.repeat_mode;
    let pos_ms = state.effective_position_ms();
    let dur_ms = state.duration_ms.max(1);
    let show_time_remaining = state.show_time_remaining;
    let shader_bg_active = state.shader_settings.enabled
        && (matches!(state.route, crate::models::Route::Expanded(_))
            || state.shader_settings.show_on_browse_pages);
    let time_color = theme::adaptive_timestamp_color(state.active_cover_luminance, shader_bg_active);
    let progress = if current.is_some() {
        (pos_ms as f32 / dur_ms as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let volume = if state.muted { 0.0 } else { state.volume };
    let muted = state.muted;
    let is_saved = current
        .as_ref()
        .is_some_and(|t| state.saved_track_ids.contains(&t.id));
    let cover_image = current
        .as_ref()
        .and_then(|t| t.thumbnail_url.as_deref())
        .and_then(|url| state.get_image(url));
    let frosted_backdrop = state.frosted_backdrop.clone();
    let seeker_color = theme::seekbar_color(state.shader_settings, state.ambient_palette);
    let viewport = window.viewport_size();
    let vp_w = f32::from(viewport.width);
    let vp_h = f32::from(viewport.height);

    let is_compact = vp_w < 840.0;
    let is_narrow = vp_w < 660.0;
    let is_tight = vp_w < 540.0;

    let current_id = current.as_ref().map(|t| t.id.clone());
    if *bar_state.marquee_track_id.borrow() != current_id {
        *bar_state.marquee_track_id.borrow_mut() = current_id;
        bar_state.marquee_start.set(Instant::now());
        bar_state.title_content_w.set(0.0);
        bar_state.meta_content_w.set(0.0);
    }
    bar_state.marquee_needed.set(false);
    let marquee_elapsed = bar_state.marquee_start.get().elapsed().as_secs_f32();
    let (title_offset, title_loop, title_gap) = marquee_offset(
        bar_state.title_view_w.get(),
        bar_state.title_content_w.get(),
        marquee_elapsed,
        scale,
        &bar_state.marquee_needed,
    );
    let (meta_offset, meta_loop, meta_gap) = marquee_offset(
        bar_state.meta_view_w.get(),
        bar_state.meta_content_w.get(),
        marquee_elapsed,
        scale,
        &bar_state.marquee_needed,
    );

    let seeker_bounds_ref = bar_state.seeker_bounds.clone();
    let seeker_hovered_ref = bar_state.seeker_hovered.clone();
    let seeker_hover_frac_ref = bar_state.seeker_hover_frac.clone();
    let seeker_dragging_ref = bar_state.seeker_dragging.clone();

    let volume_bounds_ref = bar_state.volume_bounds.clone();
    let volume_dragging_ref = bar_state.volume_dragging.clone();
    let tip_want_visible =
        bar_state.volume_dragging.get() || (bar_state.volume_tip_visible.get() && !bar_state.volume_tip_fading.get());
    let tip_t = motion::spring_initial(
        "playback-volume-tip",
        0.0,
        if tip_want_visible { 1.0 } else { 0.0 },
        MotionProfile::Hover,
    )
    .clamp(0.0, 1.0);
    let show_volume_tip = tip_want_visible || tip_t > 0.01;
    let popover_open = bar_state.volume_popover_open;
    let popover_t = motion::spring_initial(
        "playback-volume-popover",
        0.0,
        if popover_open { 1.0 } else { 0.0 },
        MotionProfile::Panel,
    )
    .clamp(0.0, 1.0);
    let popover_visible = popover_open || popover_t > 0.01;
    if !popover_visible {
        bar_state.volume_slider_hovered.set(false);
    }
    let vol_btn_hovered_ref = bar_state.volume_btn_hovered.clone();
    let vol_slider_hovered_ref = bar_state.volume_slider_hovered.clone();
    let vol_focus_handle = bar_state.volume_focus_handle.clone();

    let show_seeker_hover = current.is_some()
        && (bar_state.seeker_hovered.get() || bar_state.seeker_dragging.get());
    let hover_frac = bar_state.seeker_hover_frac.get().unwrap_or(progress);
    let hover_ms = (dur_ms as f32 * hover_frac) as u64;
    let tooltip_left_px = bar_state.seeker_bounds.get().map(|bounds| {
        let width = f32::from(bounds.size.width).max(1.0);
        let pill_w = 54.0 * scale;
        (hover_frac * width - pill_w * 0.5).clamp(8.0, (width - pill_w - 8.0).max(8.0))
    });

    let bar_h = px(theme::playback_bar_height_px(vp_h, scale));
    let bar_px = if is_narrow {
        s(12.0, scale)
    } else if is_compact {
        s(20.0, scale)
    } else {
        s(33.0, scale)
    };
    let thumb_size = if is_tight || vp_h < 620.0 {
        s(46.0, scale)
    } else if is_narrow {
        s(52.0, scale)
    } else {
        s(68.0, scale)
    };
    let dot_size = s(12.0, scale);
    let has_track = current.is_some();

    let repeat_icon = match repeat_mode {
        RepeatMode::One => "icons/repeat-one.svg",
        RepeatMode::Off | RepeatMode::All => "icons/repeat.svg",
    };
    let repeat_tooltip = match repeat_mode {
        RepeatMode::Off => "Repeat: Off",
        RepeatMode::One => "Repeat: One",
        RepeatMode::All => "Repeat: All",
    };

    div()
        .w_full()
        .h(bar_h)
        .relative()
        .flex()
        .flex_col()
        .border_t_1()
        .border_color(theme::glass_rim_border())
        .child(theme::frosted_glass_layers(
            frosted_backdrop,
            viewport,
            true,
            frosted_opacity,
        ))
        .child(
            div()
                .id("playback-seeker-hit")
                .w_full()
                .h(s(12.0, scale))
                .relative()
                .cursor_pointer()
                .on_hover({
                    let hovered_cell = seeker_hovered_ref.clone();
                    let hover_frac_cell = seeker_hover_frac_ref.clone();
                    let dragging_cell = seeker_dragging_ref.clone();
                    let notify = on_bar_change.clone();
                    move |hovered, _, cx| {
                        hovered_cell.set(*hovered);
                        if !*hovered && !dragging_cell.get() {
                            hover_frac_cell.set(None);
                        }
                        if has_track {
                            notify(cx);
                        }
                    }
                })
                .on_mouse_down(MouseButton::Left, {
                    let bounds_cell = seeker_bounds_ref.clone();
                    let dragging_cell = seeker_dragging_ref.clone();
                    let hover_frac_cell = seeker_hover_frac_ref.clone();
                    let state = state_entity.clone();
                    move |event, _, cx| {
                        cx.stop_propagation();
                        if !has_track {
                            return;
                        }
                        dragging_cell.set(true);
                        if let Some(bounds) = bounds_cell.get() {
                            let frac = pointer_fraction(event.position.x, bounds);
                            hover_frac_cell.set(Some(frac));
                            state.update(cx, |s, cx| {
                                let target_ms = (s.duration_ms as f32 * frac) as u64;
                                s.seek_to(Duration::from_millis(target_ms), cx);
                            });
                        }
                    }
                })
                .on_mouse_move({
                    let bounds_cell = seeker_bounds_ref.clone();
                    let hovered_cell = seeker_hovered_ref.clone();
                    let hover_frac_cell = seeker_hover_frac_ref.clone();
                    let dragging_cell = seeker_dragging_ref.clone();
                    let state = state_entity.clone();
                    let notify = on_bar_change.clone();
                    move |event, _, cx| {
                        if !has_track {
                            return;
                        }
                        if let Some(bounds) = bounds_cell.get() {
                            let frac = pointer_fraction(event.position.x, bounds);
                            if event.dragging() && dragging_cell.get() {
                                hover_frac_cell.set(Some(frac));
                                state.update(cx, |s, cx| {
                                    let target_ms = (s.duration_ms as f32 * frac) as u64;
                                    s.seek_to(Duration::from_millis(target_ms), cx);
                                });
                            } else if hovered_cell.get() {
                                let prev = hover_frac_cell.get().unwrap_or(-1.0);
                                if (prev - frac).abs() > 0.002 {
                                    hover_frac_cell.set(Some(frac));
                                    notify(cx);
                                }
                            }
                        }
                    }
                })
                .on_mouse_up(MouseButton::Left, {
                    let dragging_cell = seeker_dragging_ref.clone();
                    let notify = on_bar_change.clone();
                    move |_, _, cx| {
                        if dragging_cell.replace(false) {
                            notify(cx);
                        }
                    }
                })
                .on_mouse_up_out(MouseButton::Left, {
                    let dragging_cell = seeker_dragging_ref.clone();
                    let hovered_cell = seeker_hovered_ref.clone();
                    let hover_frac_cell = seeker_hover_frac_ref.clone();
                    let notify = on_bar_change.clone();
                    move |_, _, cx| {
                        if dragging_cell.replace(false) {
                            if !hovered_cell.get() {
                                hover_frac_cell.set(None);
                            }
                            notify(cx);
                        }
                    }
                })
                .child(
                    div()
                        .w_full()
                        .h(s(4.0, scale))
                        .bg(theme::scroll_track())
                        .relative()
                        .child(
                            div()
                                .h_full()
                                .w(relative(progress))
                                .bg(seeker_color),
                        ),
                )
                .when(show_seeker_hover, |el| {
                    el.child(
                        div()
                            .absolute()
                            .top(so(-4.0, scale))
                            .left(relative(progress))
                            .ml(so(-6.0, scale))
                            .size(dot_size)
                            .rounded(s(6.0, scale))
                            .bg(theme::text_primary())
                            .border_1()
                            .border_color(seeker_color),
                    )
                    .when_some(tooltip_left_px, |el, left_px| {
                        el.child(
                            div()
                                .absolute()
                                .bottom(s(16.0, scale))
                                .left(px(left_px))
                                .px(s(8.0, scale))
                                .py(s(4.0, scale))
                                .rounded(s(6.0, scale))
                                .bg(theme::popover_bg())
                                .border_1()
                                .border_color(theme::glass_border())
                                .text_size(s(12.0, scale))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_primary())
                                .child(format_millis(hover_ms)),
                        )
                    })
                })
                .child(
                    canvas(
                        move |bounds, _, _| {
                            seeker_bounds_ref.set(Some(bounds));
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
                .id("playback-bar-body")
                .flex_1()
                .w_full()
                .relative()
                .px(bar_px)
                .pb(s(4.0, scale))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(if is_narrow {
                    s(8.0, scale)
                } else {
                    s(16.0, scale)
                })
                .when(has_track, |el| {
                    el.cursor_pointer().on_click({
                        let state = state_entity.clone();
                        move |_, _, cx| {
                            state.update(cx, |s, cx| s.toggle_expanded(cx));
                        }
                    })
                })
                .child(if let Some(track) = current.clone() {
                    let title_size = if is_narrow {
                        s(16.0, scale)
                    } else if is_compact {
                        s(18.0, scale)
                    } else {
                        s(20.0, scale)
                    };
                    let meta_size = if is_narrow {
                        s(12.0, scale)
                    } else {
                        s(13.5, scale)
                    };
                    let title_line_h = if is_narrow {
                        s(21.0, scale)
                    } else if is_compact {
                        s(23.0, scale)
                    } else {
                        s(25.0, scale)
                    };
                    let meta_line_h = if is_narrow {
                        s(16.0, scale)
                    } else {
                        s(19.0, scale)
                    };
                    let title_view_cell = bar_state.title_view_w.clone();
                    let title_content_cell = bar_state.title_content_w.clone();
                    let meta_view_cell = bar_state.meta_view_w.clone();
                    let meta_content_cell = bar_state.meta_content_w.clone();
                    div()
                        .id("playback-left-info")
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(if is_narrow {
                            s(10.0, scale)
                        } else {
                            s(14.0, scale)
                        })
                        .overflow_hidden()
                        .child(
                            div()
                                .flex_none()
                                .size(thumb_size)
                                .rounded(s(6.0, scale))
                                .bg(theme::glass_surface())
                                .border_1()
                                .border_color(theme::glass_border())
                                .overflow_hidden()
                                .when_some(cover_image, |el, render_img| {
                                    el.child(
                                        img(render_img)
                                            .size_full()
                                            .object_fit(ObjectFit::Cover),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(s(2.0, scale))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .w_full()
                                        .h(title_line_h)
                                        .relative()
                                        .overflow_hidden()
                                        .child(
                                            canvas(
                                                move |bounds, _, _| {
                                                    title_view_cell
                                                        .set(f32::from(bounds.size.width));
                                                },
                                                |_, _, _, _| {},
                                            )
                                            .size_full()
                                            .absolute()
                                            .inset_0(),
                                        )
                                        .child(
                                            div()
                                                .absolute()
                                                .top_0()
                                                .left(px(-title_offset))
                                                .h_full()
                                                .flex()
                                                .flex_row()
                                                .items_center()
                                                .child(render_playback_title_item(
                                                    "playback-track-title".into(),
                                                    track.title.clone(),
                                                    title_size,
                                                    state_entity,
                                                    track.clone(),
                                                    Some(title_content_cell),
                                                ))
                                                .when(title_loop, |row| {
                                                    row.child(div().flex_none().w(px(title_gap)))
                                                        .child(render_playback_title_item(
                                                            "playback-track-title-dup".into(),
                                                            track.title.clone(),
                                                            title_size,
                                                            state_entity,
                                                            track.clone(),
                                                            None,
                                                        ))
                                                }),
                                        ),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .h(meta_line_h)
                                        .relative()
                                        .overflow_hidden()
                                        .child(
                                            canvas(
                                                move |bounds, _, _| {
                                                    meta_view_cell
                                                        .set(f32::from(bounds.size.width));
                                                },
                                                |_, _, _, _| {},
                                            )
                                            .size_full()
                                            .absolute()
                                            .inset_0(),
                                        )
                                        .child(
                                            div()
                                                .absolute()
                                                .top_0()
                                                .left(px(-meta_offset))
                                                .h_full()
                                                .flex()
                                                .flex_row()
                                                .items_center()
                                                .child(render_playback_meta_item(
                                                    "playback-meta-1",
                                                    &track,
                                                    meta_size,
                                                    scale,
                                                    state_entity,
                                                    Some(meta_content_cell),
                                                ))
                                                .when(meta_loop, |row| {
                                                    row.child(div().flex_none().w(px(meta_gap)))
                                                        .child(render_playback_meta_item(
                                                            "playback-meta-2",
                                                            &track,
                                                            meta_size,
                                                            scale,
                                                            state_entity,
                                                            None,
                                                        ))
                                                }),
                                        ),
                                ),
                        )
                } else {
                    div().id("playback-left-spacer").flex_1().min_w_0()
                })
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(if is_narrow {
                            s(8.0, scale)
                        } else {
                            s(18.0, scale)
                        })
                        .when(!is_narrow, |row| {
                            let btn = div()
                                .id("transport-shuffle")
                                .size(s(38.0, scale))
                                .rounded(s(19.0, scale))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .tooltip(move |_, cx| {
                                    theme::TooltipPill::build(
                                        if shuffle { "Shuffle: On" } else { "Shuffle: Off" },
                                        scale,
                                        cx,
                                    )
                                })
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation()
                                })
                                .on_click({
                                    let state = state_entity.clone();
                                    move |_, _, cx| {
                                        cx.stop_propagation();
                                        state.update(cx, |s, cx| s.toggle_shuffle(cx));
                                    }
                                });
                            row.child(
                                theme::apply_smooth_button_bg(
                                    btn,
                                    "transport-shuffle",
                                    shuffle,
                                    theme::transparent(),
                                    theme::active_pill(),
                                    theme::glass_surface_hover(),
                                )
                                .child(
                                    svg()
                                        .path("icons/shuffle.svg")
                                        .size(s(22.0, scale))
                                        .text_color(theme::text_secondary()),
                                ),
                            )
                        })
                        .child({
                            let btn = div()
                                .id("transport-prev")
                                .size(if is_narrow {
                                    s(36.0, scale)
                                } else {
                                    s(44.0, scale)
                                })
                                .rounded(s(22.0, scale))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click({
                                    let state = state_entity.clone();
                                    move |_, _, cx| {
                                        cx.stop_propagation();
                                        state.update(cx, |s, cx| s.prev_track(cx));
                                    }
                                });
                            theme::with_smooth_hover(
                                btn,
                                "transport-prev",
                                theme::glass_surface_hover(),
                                s(22.0, scale),
                            )
                            .child(
                                svg()
                                    .path("icons/skip-prev.svg")
                                    .size(if is_narrow {
                                        s(28.0, scale)
                                    } else {
                                        s(36.0, scale)
                                    })
                                    .text_color(theme::text_primary()),
                            )
                        })
                        .child({
                            let btn = div()
                                .id("transport-play-pause")
                                .size(if is_narrow {
                                    s(48.0, scale)
                                } else {
                                    s(60.0, scale)
                                })
                                .rounded(s(30.0, scale))
                                .bg(theme::active_pill())
                                .border_1()
                                .border_color(theme::glass_rim_border())
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click({
                                    let state = state_entity.clone();
                                    move |_, _, cx| {
                                        cx.stop_propagation();
                                        state.update(cx, |s, cx| s.toggle_play_pause(cx));
                                    }
                                });
                            theme::with_smooth_hover(
                                btn,
                                "transport-play-pause",
                                theme::glass_surface_hover(),
                                s(30.0, scale),
                            )
                            .child(
                                svg()
                                    .path(if is_playing {
                                        "icons/pause.svg"
                                    } else {
                                        "icons/play.svg"
                                    })
                                    .size(if is_narrow {
                                        s(28.0, scale)
                                    } else {
                                        s(36.0, scale)
                                    })
                                    .when(!is_playing, |el| el.relative().left(so(1.5, scale)))
                                    .text_color(theme::text_primary()),
                            )
                        })
                        .child({
                            let btn = div()
                                .id("transport-next")
                                .size(if is_narrow {
                                    s(36.0, scale)
                                } else {
                                    s(44.0, scale)
                                })
                                .rounded(s(22.0, scale))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click({
                                    let state = state_entity.clone();
                                    move |_, _, cx| {
                                        cx.stop_propagation();
                                        state.update(cx, |s, cx| s.next_track(cx));
                                    }
                                });
                            theme::with_smooth_hover(
                                btn,
                                "transport-next",
                                theme::glass_surface_hover(),
                                s(22.0, scale),
                            )
                            .child(
                                svg()
                                    .path("icons/skip-next.svg")
                                    .size(if is_narrow {
                                        s(28.0, scale)
                                    } else {
                                        s(36.0, scale)
                                    })
                                    .text_color(theme::text_primary()),
                            )
                        })
                        .when(!is_narrow, |row| {
                            let repeat_active = repeat_mode != RepeatMode::Off;
                            let btn = div()
                                .id("transport-repeat")
                                .size(s(38.0, scale))
                                .rounded(s(19.0, scale))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .tooltip(move |_, cx| {
                                    theme::TooltipPill::build(repeat_tooltip, scale, cx)
                                })
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation()
                                })
                                .on_click({
                                    let state = state_entity.clone();
                                    move |_, _, cx| {
                                        cx.stop_propagation();
                                        state.update(cx, |s, cx| s.cycle_repeat(cx));
                                    }
                                });
                            row.child(
                                theme::apply_smooth_button_bg(
                                    btn,
                                    "transport-repeat",
                                    repeat_active,
                                    theme::transparent(),
                                    theme::active_pill(),
                                    theme::glass_surface_hover(),
                                )
                                .child(
                                    svg()
                                        .path(repeat_icon)
                                        .size(s(22.0, scale))
                                        .text_color(theme::text_secondary()),
                                ),
                            )
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_end()
                        .gap(if is_narrow {
                            s(6.0, scale)
                        } else {
                            s(12.0, scale)
                        })
                        .when_some(current, |el, track| {
                            el.when(!is_compact, |row| {
                                let st_time = state_entity.clone();
                                row.child(
                                    div()
                                        .id("playback-time-toggle")
                                        .flex_none()
                                        .min_w(s(108.0, scale))
                                        .flex()
                                        .justify_end()
                                        .cursor_pointer()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .on_click(move |_, _, cx| {
                                            cx.stop_propagation();
                                            st_time.update(cx, |s, cx| s.toggle_time_remaining(cx));
                                        })
                                        .child(if is_buffering {
                                            div()
                                                .text_size(s(13.0, scale))
                                                .text_color(time_color)
                                                .child("Buffering...")
                                        } else {
                                            let time_str = format!(
                                                "{} / {}",
                                                theme::format_time_display(
                                                    pos_ms,
                                                    dur_ms,
                                                    show_time_remaining
                                                ),
                                                format_millis(dur_ms)
                                            );
                                            theme::render_locked_time_text(
                                                &time_str,
                                                13.0,
                                                scale,
                                                time_color,
                                            )
                                        }),
                                )
                            })
                            .when(!is_tight, |row| {
                                let btn = div()
                                    .id("playback-save-btn")
                                    .size(s(36.0, scale))
                                    .rounded(s(18.0, scale))
                                    .border_1()
                                    .border_color(theme::glass_border())
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .tooltip(move |_, cx| {
                                        theme::TooltipPill::build(
                                            if is_saved { "Saved" } else { "Save" },
                                            scale,
                                            cx,
                                        )
                                    })
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click({
                                        let state = state_entity.clone();
                                        move |_, _, cx| {
                                            cx.stop_propagation();
                                            state.update(cx, |s, cx| {
                                                s.toggle_save_track(track.clone(), cx);
                                            });
                                        }
                                    });
                                row.child(
                                    theme::apply_smooth_button_bg(
                                        btn,
                                        "playback-save-btn",
                                        is_saved,
                                        theme::glass_surface(),
                                        theme::active_pill(),
                                        theme::glass_surface_hover(),
                                    )
                                    .child(
                                        svg()
                                            .path(if is_saved {
                                                "icons/save-filled.svg"
                                            } else {
                                                "icons/save.svg"
                                            })
                                            .size(s(18.0, scale))
                                            .text_color(theme::text_primary()),
                                    ),
                                )
                            })
                        })
                        .when(popover_visible, |el| {
                            let track_w = if is_narrow {
                                sf(72.0, scale)
                            } else {
                                sf(110.0, scale)
                            };
                            let thumb_pad = sf(7.0, scale);
                            let outer_w = track_w + thumb_pad * 2.0;
                            let tip_w = sf(46.0, scale);
                            let tip_left = (thumb_pad + track_w * volume - tip_w * 0.5)
                                .clamp(0.0, (outer_w - tip_w).max(0.0));
                            el.child(
                                div()
                                    .relative()
                                    .flex()
                                    .items_center()
                                    .child(
                                        div()
                                            .id("volume-inline-slider")
                                            .w(px(outer_w * popover_t))
                                            .opacity(popover_t)
                                            .h(s(28.0, scale))
                                            .px(px(thumb_pad))
                                            .flex()
                                            .items_center()
                                            .overflow_hidden()
                                            .cursor_pointer()
                                            .on_hover({
                                                let slider_hov = vol_slider_hovered_ref.clone();
                                                let hover_cb = on_volume_hover_change.clone();
                                                move |hovered, _, cx| {
                                                    if slider_hov.replace(*hovered) != *hovered {
                                                        hover_cb(*hovered, cx);
                                                    }
                                                }
                                            })
                                            .on_click(|_, _, cx| cx.stop_propagation())
                                            .on_mouse_down(MouseButton::Left, {
                                                let bounds_cell = volume_bounds_ref.clone();
                                                let dragging_cell = volume_dragging_ref.clone();
                                                let state = state_entity.clone();
                                                let adjust_cb = on_volume_adjust.clone();
                                                move |event, _, cx| {
                                                    cx.stop_propagation();
                                                    dragging_cell.set(true);
                                                    if let Some(bounds) = bounds_cell.get() {
                                                        let rel =
                                                            pointer_fraction(event.position.x, bounds);
                                                        state.update(cx, |s, cx| {
                                                            s.set_volume(rel, cx)
                                                        });
                                                    }
                                                    adjust_cb(cx);
                                                }
                                            })
                                            .on_mouse_move({
                                                let bounds_cell = volume_bounds_ref.clone();
                                                let dragging_cell = volume_dragging_ref.clone();
                                                let state = state_entity.clone();
                                                let adjust_cb = on_volume_adjust.clone();
                                                move |event, _, cx| {
                                                    if event.dragging()
                                                        && dragging_cell.get()
                                                        && let Some(bounds) = bounds_cell.get()
                                                    {
                                                        let rel =
                                                            pointer_fraction(event.position.x, bounds);
                                                        state.update(cx, |s, cx| {
                                                            s.set_volume(rel, cx)
                                                        });
                                                        adjust_cb(cx);
                                                    }
                                                }
                                            })
                                            .on_mouse_up(MouseButton::Left, {
                                                let dragging_cell = volume_dragging_ref.clone();
                                                let adjust_cb = on_volume_adjust.clone();
                                                let hover_cb = on_volume_hover_change.clone();
                                                let btn_hov = vol_btn_hovered_ref.clone();
                                                let slider_hov = vol_slider_hovered_ref.clone();
                                                move |_, _, cx| {
                                                    cx.stop_propagation();
                                                    if dragging_cell.replace(false) {
                                                        adjust_cb(cx);
                                                        if !btn_hov.get() && !slider_hov.get() {
                                                            hover_cb(false, cx);
                                                        }
                                                    }
                                                }
                                            })
                                            .on_mouse_up_out(MouseButton::Left, {
                                                let dragging_cell = volume_dragging_ref.clone();
                                                let adjust_cb = on_volume_adjust.clone();
                                                let hover_cb = on_volume_hover_change.clone();
                                                let btn_hov = vol_btn_hovered_ref.clone();
                                                let slider_hov = vol_slider_hovered_ref.clone();
                                                move |_, _, cx| {
                                                    if dragging_cell.replace(false) {
                                                        adjust_cb(cx);
                                                        if !btn_hov.get() && !slider_hov.get() {
                                                            hover_cb(false, cx);
                                                        }
                                                    }
                                                }
                                            })
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .h_full()
                                                    .relative()
                                                    .flex()
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .h(s(5.0, scale))
                                                            .rounded(s(3.0, scale))
                                                            .bg(theme::scroll_track())
                                                            .relative()
                                                            .child(
                                                                div()
                                                                    .h_full()
                                                                    .w(relative(volume))
                                                                    .rounded(s(3.0, scale))
                                                                    .bg(theme::accent_seeker()),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .absolute()
                                                            .left(relative(volume))
                                                            .ml(so(-6.0, scale))
                                                            .size(s(12.0, scale))
                                                            .rounded(s(6.0, scale))
                                                            .bg(theme::text_primary())
                                                            .border_1()
                                                            .border_color(theme::accent_seeker()),
                                                    )
                                                    .child(
                                                        canvas(
                                                            move |bounds, _, _| {
                                                                volume_bounds_ref.set(Some(bounds));
                                                            },
                                                            |_, _, _, _| {},
                                                        )
                                                        .size_full()
                                                        .absolute()
                                                        .inset_0(),
                                                    ),
                                            ),
                                    )
                                    .when(show_volume_tip, |wrapper| {
                                        wrapper.child(
                                            div()
                                                .id("volume-tip-pill")
                                                .absolute()
                                                .bottom(px(sf(34.0, scale) - 4.0 * (1.0 - tip_t)))
                                                .left(px(tip_left))
                                                .opacity(tip_t)
                                                .min_w(px(tip_w))
                                                .px(s(8.0, scale))
                                                .py(s(4.0, scale))
                                                .rounded(s(6.0, scale))
                                                .bg(theme::popover_bg())
                                                .border_1()
                                                .border_color(theme::glass_border())
                                                .text_center()
                                                .text_size(s(12.0, scale))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(theme::text_primary())
                                                .child(format!(
                                                    "{}%",
                                                    (volume * 100.0).round() as u32
                                                )),
                                        )
                                    }),
                            )
                        })
                        .child({
                            let btn = div()
                                .id("volume-toggle-popover")
                                .track_focus(&vol_focus_handle)
                                .size(s(42.0, scale))
                                .rounded(s(21.0, scale))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .tooltip(move |_, cx| {
                                    let label = if muted {
                                        "Volume (Muted)".to_string()
                                    } else {
                                        format!("Volume {}%", (volume * 100.0).round() as u32)
                                    };
                                    theme::TooltipPill::build(label, scale, cx)
                                })
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    on_toggle_volume_popover(cx);
                                })
                                .on_mouse_down(MouseButton::Right, {
                                    let state = state_entity.clone();
                                    move |_, _, cx| {
                                        cx.stop_propagation();
                                        state.update(cx, |s, cx| s.toggle_mute(cx));
                                    }
                                });
                            div()
                                .id("volume-toggle-hover-wrap")
                                .on_hover({
                                    let btn_hov = vol_btn_hovered_ref.clone();
                                    let hover_cb = on_volume_hover_change.clone();
                                    move |hovered, _, cx| {
                                        if btn_hov.replace(*hovered) != *hovered {
                                            hover_cb(*hovered, cx);
                                        }
                                    }
                                })
                                .child(
                                    theme::apply_smooth_button_bg(
                                        btn,
                                        "volume-toggle-popover",
                                        popover_open,
                                        theme::transparent(),
                                        theme::active_pill(),
                                        theme::glass_surface_hover(),
                                    )
                                    .child(
                                        svg()
                                            .path("icons/volume.svg")
                                            .size(s(28.0, scale))
                                            .text_color(if muted {
                                                theme::text_muted()
                                            } else if popover_open {
                                                theme::accent_seeker()
                                            } else {
                                                theme::text_primary()
                                            }),
                                    ),
                                )
                        }),
                ),
        )
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::marquee_offset;

    #[test]
    fn marquee_only_scrolls_when_text_overflows() {
        let needed = Cell::new(false);
        let (off_fit, loop_fit, _) = marquee_offset(200.0, 180.0, 4.0, 1.0, &needed);
        assert_eq!(off_fit, 0.0);
        assert!(!loop_fit);
        assert!(!needed.get());

        let (off_pause, loop_pause, gap) = marquee_offset(200.0, 320.0, 1.0, 1.0, &needed);
        assert_eq!(off_pause, 0.0);
        assert!(loop_pause);
        assert!(needed.get());
        assert!(gap >= 24.0);

        let (off_scroll, loop_scroll, _) = marquee_offset(200.0, 320.0, 3.0, 1.0, &needed);
        assert!(loop_scroll);
        assert!(off_scroll > 0.0);
    }
}
