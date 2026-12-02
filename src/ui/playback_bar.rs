use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Animation, AnimationExt as _, AnyElement, App, Bounds, Entity, FontWeight, InteractiveElement,
    IntoElement, MouseButton, ObjectFit, ParentElement, Pixels, Rgba, SharedString,
    StatefulInteractiveElement, Styled, StyledImage as _, TextRun, Window, canvas, div,
    ease_out_quint, font, img, point, px, relative, svg,
};

use crate::models::{RepeatMode, format_millis};
use crate::state::EchoState;
use crate::ui::theme::{self, s, sf, so};

pub struct PlaybackBarState {
    pub seeker_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub seeker_hovered: Rc<Cell<bool>>,
    pub seeker_hover_frac: Rc<Cell<Option<f32>>>,
    pub seeker_dragging: Rc<Cell<bool>>,
    pub volume_popover_open: bool,
    pub volume_anim_gen: u64,
    pub volume_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub volume_dragging: Rc<Cell<bool>>,
    pub marquee_start: Rc<Cell<Instant>>,
    pub marquee_track_id: Rc<RefCell<Option<String>>>,
    pub marquee_needed: Rc<Cell<bool>>,
}

impl PlaybackBarState {
    pub fn new() -> Self {
        Self {
            seeker_bounds: Rc::new(Cell::new(None)),
            seeker_hovered: Rc::new(Cell::new(false)),
            seeker_hover_frac: Rc::new(Cell::new(None)),
            seeker_dragging: Rc::new(Cell::new(false)),
            volume_popover_open: false,
            volume_anim_gen: 0,
            volume_bounds: Rc::new(Cell::new(None)),
            volume_dragging: Rc::new(Cell::new(false)),
            marquee_start: Rc::new(Cell::new(Instant::now())),
            marquee_track_id: Rc::new(RefCell::new(None)),
            marquee_needed: Rc::new(Cell::new(false)),
        }
    }
}

fn pointer_fraction(pos_x: Pixels, bounds: Bounds<Pixels>) -> f32 {
    let width = f32::from(bounds.size.width).max(1.0);
    let rel_x = (f32::from(pos_x) - f32::from(bounds.origin.x)) / width;
    rel_x.clamp(0.0, 1.0)
}

#[allow(clippy::too_many_arguments)]
fn render_marquee_text(
    text: String,
    font_size: Pixels,
    line_height: Pixels,
    bold: bool,
    color: Rgba,
    elapsed_secs: f32,
    scale: f32,
    marquee_needed: Rc<Cell<bool>>,
) -> AnyElement {
    let mut text_font = font(theme::FONT_FAMILY);
    if bold {
        text_font = text_font.bold();
    }
    div()
        .w_full()
        .h(line_height)
        .overflow_hidden()
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, cx| {
                    let display: SharedString = text.clone().into();
                    let run = TextRun {
                        len: display.len(),
                        font: text_font.clone(),
                        color: color.into(),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let shaped =
                        window
                            .text_system()
                            .shape_line(display, font_size, &[run], None);
                    let view_w = f32::from(bounds.size.width).max(1.0);
                    let text_w = f32::from(shaped.width);
                    let origin_y = bounds.origin.y + (bounds.size.height - line_height) * 0.5;

                    if text_w <= view_w + 1.0 {
                        let _ = shaped.paint(
                            point(bounds.origin.x, origin_y),
                            line_height,
                            window,
                            cx,
                        );
                        return;
                    }

                    marquee_needed.set(true);
                    let gap = 42.0 * scale;
                    let cycle_dist = text_w + gap;
                    let speed = 34.0 * scale;
                    let pause = 2.0f32;
                    let scroll_time = cycle_dist / speed.max(8.0);
                    let period = pause + scroll_time;
                    let phase = elapsed_secs % period;
                    let offset = if phase < pause {
                        0.0
                    } else {
                        (phase - pause) * speed
                    };

                    let _ = shaped.paint(
                        point(bounds.origin.x - px(offset), origin_y),
                        line_height,
                        window,
                        cx,
                    );
                    if text_w - offset < view_w {
                        let _ = shaped.paint(
                            point(bounds.origin.x + px(cycle_dist - offset), origin_y),
                            line_height,
                            window,
                            cx,
                        );
                    }
                },
            )
            .size_full(),
        )
        .into_any_element()
}

pub fn render_playback_bar(
    state_entity: &Entity<EchoState>,
    bar_state: &mut PlaybackBarState,
    on_toggle_volume_popover: impl Fn(&mut App) + 'static,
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
    let shader_visible = state.shader_visible();
    let viewport = window.viewport_size();

    let current_id = current.as_ref().map(|t| t.id.clone());
    if *bar_state.marquee_track_id.borrow() != current_id {
        *bar_state.marquee_track_id.borrow_mut() = current_id;
        bar_state.marquee_start.set(Instant::now());
    }
    bar_state.marquee_needed.set(false);
    let marquee_elapsed = if is_playing {
        bar_state.marquee_start.get().elapsed().as_secs_f32()
    } else {
        0.0
    };

    let seeker_bounds_ref = bar_state.seeker_bounds.clone();
    let seeker_hovered_ref = bar_state.seeker_hovered.clone();
    let seeker_hover_frac_ref = bar_state.seeker_hover_frac.clone();
    let seeker_dragging_ref = bar_state.seeker_dragging.clone();

    let volume_bounds_ref = bar_state.volume_bounds.clone();
    let volume_dragging_ref = bar_state.volume_dragging.clone();
    let popover_open = bar_state.volume_popover_open;
    let vol_gen = bar_state.volume_anim_gen;

    let show_seeker_hover = current.is_some()
        && (bar_state.seeker_hovered.get() || bar_state.seeker_dragging.get());
    let hover_frac = bar_state.seeker_hover_frac.get().unwrap_or(progress);
    let hover_ms = (dur_ms as f32 * hover_frac) as u64;
    let tooltip_left_px = bar_state.seeker_bounds.get().map(|bounds| {
        let width = f32::from(bounds.size.width).max(1.0);
        let pill_w = 54.0 * scale;
        (hover_frac * width - pill_w * 0.5).clamp(8.0, (width - pill_w - 8.0).max(8.0))
    });

    let bar_h = s(100.0, scale);
    let side_w = s(420.0, scale);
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
        .shadow(vec![theme::glass_shadow(scale)])
        .child(theme::frosted_glass_layers(
            frosted_backdrop,
            viewport,
            true,
            shader_visible,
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
                                .bg(theme::accent_seeker()),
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
                            .border_color(theme::accent_seeker()),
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
                .px(s(33.0, scale))
                .pb(s(4.0, scale))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .when(has_track, |el| {
                    el.cursor_pointer().on_click({
                        let state = state_entity.clone();
                        move |_, _, cx| {
                            state.update(cx, |s, cx| s.toggle_expanded(cx));
                        }
                    })
                })
                .child(if let Some(track) = current.clone() {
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
                    div()
                        .id("playback-left-info")
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(s(14.0, scale))
                        .w(side_w)
                        .overflow_hidden()
                        .child(
                            div()
                                .flex_none()
                                .size(s(68.0, scale))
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
                                .gap(px(0.0))
                                .overflow_hidden()
                                .child(render_marquee_text(
                                    track.title,
                                    s(21.0, scale),
                                    s(25.0, scale),
                                    true,
                                    theme::text_primary(),
                                    marquee_elapsed,
                                    scale,
                                    bar_state.marquee_needed.clone(),
                                ))
                                .child(render_marquee_text(
                                    meta,
                                    s(14.0, scale),
                                    s(18.0, scale),
                                    false,
                                    theme::text_secondary(),
                                    marquee_elapsed,
                                    scale,
                                    bar_state.marquee_needed.clone(),
                                )),
                        )
                } else {
                    div().id("playback-left-spacer").w(side_w)
                })
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(s(18.0, scale))
                        .child(
                            div()
                                .id("transport-shuffle")
                                .size(s(38.0, scale))
                                .rounded(s(19.0, scale))
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(shuffle, |el| el.bg(theme::active_pill()))
                                .hover(|s_el| s_el.bg(theme::glass_surface_hover()))
                                .cursor_pointer()
                                .tooltip(move |_, cx| {
                                    theme::TooltipPill::build(
                                        if shuffle { "Shuffle: On" } else { "Shuffle: Off" },
                                        scale,
                                        cx,
                                    )
                                })
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click({
                                    let state = state_entity.clone();
                                    move |_, _, cx| {
                                        cx.stop_propagation();
                                        state.update(cx, |s, cx| s.toggle_shuffle(cx));
                                    }
                                })
                                .child(
                                    svg()
                                        .path("icons/shuffle.svg")
                                        .size(s(22.0, scale))
                                        .text_color(if shuffle {
                                            theme::accent_seeker()
                                        } else {
                                            theme::text_secondary()
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .id("transport-prev")
                                .size(s(44.0, scale))
                                .rounded(s(22.0, scale))
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(|s_el| s_el.bg(theme::glass_surface_hover()))
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click({
                                    let state = state_entity.clone();
                                    move |_, _, cx| {
                                        cx.stop_propagation();
                                        state.update(cx, |s, cx| s.prev_track(cx));
                                    }
                                })
                                .child(
                                    svg()
                                        .path("icons/skip-prev.svg")
                                        .size(s(36.0, scale))
                                        .text_color(theme::text_primary()),
                                ),
                        )
                        .child(
                            div()
                                .id("transport-play-pause")
                                .size(s(60.0, scale))
                                .rounded(s(30.0, scale))
                                .bg(theme::active_pill())
                                .border_1()
                                .border_color(theme::glass_rim_border())
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(|s_el| s_el.bg(theme::glass_surface_hover()))
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click({
                                    let state = state_entity.clone();
                                    move |_, _, cx| {
                                        cx.stop_propagation();
                                        state.update(cx, |s, cx| s.toggle_play_pause(cx));
                                    }
                                })
                                .child(
                                    svg()
                                        .path(if is_playing {
                                            "icons/pause.svg"
                                        } else {
                                            "icons/play.svg"
                                        })
                                        .size(s(36.0, scale))
                                        .when(!is_playing, |el| el.relative().left(so(1.5, scale)))
                                        .text_color(theme::text_primary()),
                                ),
                        )
                        .child(
                            div()
                                .id("transport-next")
                                .size(s(44.0, scale))
                                .rounded(s(22.0, scale))
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(|s_el| s_el.bg(theme::glass_surface_hover()))
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click({
                                    let state = state_entity.clone();
                                    move |_, _, cx| {
                                        cx.stop_propagation();
                                        state.update(cx, |s, cx| s.next_track(cx));
                                    }
                                })
                                .child(
                                    svg()
                                        .path("icons/skip-next.svg")
                                        .size(s(36.0, scale))
                                        .text_color(theme::text_primary()),
                                ),
                        )
                        .child(
                            div()
                                .id("transport-repeat")
                                .size(s(38.0, scale))
                                .rounded(s(19.0, scale))
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(repeat_mode != RepeatMode::Off, |el| {
                                    el.bg(theme::active_pill())
                                })
                                .hover(|s_el| s_el.bg(theme::glass_surface_hover()))
                                .cursor_pointer()
                                .tooltip(move |_, cx| {
                                    theme::TooltipPill::build(repeat_tooltip, scale, cx)
                                })
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click({
                                    let state = state_entity.clone();
                                    move |_, _, cx| {
                                        cx.stop_propagation();
                                        state.update(cx, |s, cx| s.cycle_repeat(cx));
                                    }
                                })
                                .child(
                                    svg()
                                        .path(repeat_icon)
                                        .size(s(22.0, scale))
                                        .text_color(if repeat_mode != RepeatMode::Off {
                                            theme::accent_seeker()
                                        } else {
                                            theme::text_secondary()
                                        }),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_end()
                        .w(side_w)
                        .gap(s(12.0, scale))
                        .when_some(current, |el, track| {
                            el.child(
                                div()
                                    .text_size(s(13.0, scale))
                                    .text_color(theme::text_muted())
                                    .child(if is_buffering {
                                        "Buffering...".to_string()
                                    } else {
                                        format!(
                                            "{} / {}",
                                            format_millis(pos_ms),
                                            format_millis(dur_ms)
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .id("playback-save-btn")
                                    .size(s(36.0, scale))
                                    .rounded(s(18.0, scale))
                                    .bg(if is_saved {
                                        theme::active_pill()
                                    } else {
                                        theme::glass_surface()
                                    })
                                    .border_1()
                                    .border_color(theme::glass_border())
                                    .hover(|s_el| s_el.bg(theme::glass_surface_hover()))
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
                                    })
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
                        .when(popover_open, |el| {
                            let slider_w = sf(110.0, scale);
                            el.child(
                                div()
                                    .id("volume-inline-slider")
                                    .h(s(28.0, scale))
                                    .flex()
                                    .items_center()
                                    .relative()
                                    .overflow_hidden()
                                    .cursor_pointer()
                                    .tooltip(move |_, cx| {
                                        theme::TooltipPill::build(
                                            format!("Volume {}%", (volume * 100.0).round() as u32),
                                            scale,
                                            cx,
                                        )
                                    })
                                    .on_click(|_, _, cx| cx.stop_propagation())
                                    .on_mouse_down(MouseButton::Left, {
                                        let bounds_cell = volume_bounds_ref.clone();
                                        let dragging_cell = volume_dragging_ref.clone();
                                        let state = state_entity.clone();
                                        move |event, _, cx| {
                                            cx.stop_propagation();
                                            dragging_cell.set(true);
                                            if let Some(bounds) = bounds_cell.get() {
                                                let rel = pointer_fraction(event.position.x, bounds);
                                                state.update(cx, |s, cx| s.set_volume(rel, cx));
                                            }
                                        }
                                    })
                                    .on_mouse_move({
                                        let bounds_cell = volume_bounds_ref.clone();
                                        let dragging_cell = volume_dragging_ref.clone();
                                        let state = state_entity.clone();
                                        move |event, _, cx| {
                                            if event.dragging()
                                                && dragging_cell.get()
                                                && let Some(bounds) = bounds_cell.get()
                                            {
                                                let rel = pointer_fraction(event.position.x, bounds);
                                                state.update(cx, |s, cx| s.set_volume(rel, cx));
                                            }
                                        }
                                    })
                                    .on_mouse_up(MouseButton::Left, {
                                        let dragging_cell = volume_dragging_ref.clone();
                                        move |_, _, cx| {
                                            cx.stop_propagation();
                                            dragging_cell.set(false);
                                        }
                                    })
                                    .on_mouse_up_out(MouseButton::Left, {
                                        let dragging_cell = volume_dragging_ref.clone();
                                        move |_, _, _| dragging_cell.set(false)
                                    })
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
                                    )
                                    .with_animation(
                                        SharedString::from(format!("volume-open-{vol_gen}")),
                                        Animation::new(Duration::from_millis(200))
                                            .with_easing(ease_out_quint()),
                                        move |anim_el, delta| {
                                            anim_el.w(px(slider_w * delta)).opacity(delta)
                                        },
                                    ),
                            )
                        })
                        .child(
                            div()
                                .id("volume-toggle-popover")
                                .size(s(42.0, scale))
                                .rounded(s(21.0, scale))
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(popover_open, |el| el.bg(theme::active_pill()))
                                .hover(|s_el| s_el.bg(theme::glass_surface_hover()))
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
                                })
                                .child(
                                    svg()
                                        .path("icons/volume.svg")
                                        .size(s(28.0, scale))
                                        .text_color(if muted {
                                            theme::text_muted()
                                        } else {
                                            theme::text_primary()
                                        }),
                                ),
                        ),
                ),
        )
}
