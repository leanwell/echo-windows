use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Bounds, FontWeight, InteractiveElement, IntoElement, MouseButton, ObjectFit,
    ParentElement, Pixels, Point, RenderImage, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, StyledImage as _, canvas, div, img, linear_color_stop,
    linear_gradient, point, px, relative, rgba, svg,
};

use crate::models::Track;
use crate::state::EchoState;
use crate::ui::motion;
use crate::ui::theme::{self, s, sf};

pub fn append_playlist_menu_items(
    items: &mut Vec<ContextMenuItem>,
    state_entity: &gpui::Entity<EchoState>,
    track: &Track,
    cx: &App,
) {
    let new_entity = state_entity.clone();
    let new_track = track.clone();
    items.push(ContextMenuItem {
        label: "New Playlist...".into(),
        on_click: Box::new(move |cx| {
            new_entity.update(cx, |s, cx| {
                s.request_create_playlist(Some(new_track.clone()), cx);
            });
        }),
    });

    let playlists = &state_entity.read(cx).custom_playlists;
    for pl in playlists {
        let add_entity = state_entity.clone();
        let pl_id = pl.id.clone();
        let add_track = track.clone();
        items.push(ContextMenuItem {
            label: format!("Add to \"{}\"", pl.name).into(),
            on_click: Box::new(move |cx| {
                add_entity.update(cx, |s, cx| {
                    s.add_track_to_custom_playlist(&pl_id, add_track.clone(), cx);
                });
            }),
        });
    }
}

pub type CardAction = Box<dyn Fn(&mut App) + 'static>;
pub type CardMoreAction = Box<dyn Fn(Point<Pixels>, &mut App) + 'static>;
pub type HoverCardFn = Rc<dyn Fn(Option<String>, &mut App) + 'static>;

pub struct ContextMenuItem {
    pub label: SharedString,
    pub on_click: CardAction,
}

pub struct ContextMenuRequest {
    pub title: String,
    pub position: Point<Pixels>,
    pub items: Vec<ContextMenuItem>,
}

pub type OpenContextMenuFn = Rc<dyn Fn(ContextMenuRequest, &mut App) + 'static>;

#[derive(Default)]
pub struct CardHoverState {
    pub active_id: Option<String>,
    pub prev_id: Option<String>,
    pub generation: u64,
}

impl CardHoverState {
    pub fn set_hovered(&mut self, next: Option<String>) -> bool {
        if self.active_id == next {
            return false;
        }
        self.prev_id = self.active_id.take();
        self.active_id = next;
        self.generation = self.generation.wrapping_add(1);
        true
    }
}

pub struct CarouselScrollState {
    pub handle: ScrollHandle,
    pub bar_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub dragging: Rc<Cell<bool>>,
}

impl CarouselScrollState {
    pub fn new() -> Self {
        Self {
            handle: ScrollHandle::new(),
            bar_bounds: Rc::new(Cell::new(None)),
            dragging: Rc::new(Cell::new(false)),
        }
    }
}

pub struct CarouselCardData {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub image: Option<Arc<RenderImage>>,
    pub collage_images: Vec<Arc<RenderImage>>,
    pub is_saved: Option<bool>,
    pub on_open: CardAction,
    pub on_toggle_save: Option<CardAction>,
    pub on_more: Option<CardMoreAction>,
}

pub fn render_cover_collage(images: &[Arc<RenderImage>], radius: Pixels) -> AnyElement {
    let q0 = images[0].clone();
    let q1 = images[1].clone();
    let q2 = images.get(2).cloned().unwrap_or_else(|| images[1].clone());
    let q3 = images.get(3).cloned().unwrap_or_else(|| images[0].clone());

    let cell = |im: Arc<RenderImage>| {
        div()
            .flex_1()
            .h_full()
            .min_w_0()
            .overflow_hidden()
            .child(img(im).size_full().object_fit(ObjectFit::Cover))
    };

    div()
        .size_full()
        .rounded(radius)
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(
            div()
                .flex_1()
                .w_full()
                .min_h_0()
                .flex()
                .flex_row()
                .child(cell(q0))
                .child(cell(q1)),
        )
        .child(
            div()
                .flex_1()
                .w_full()
                .min_h_0()
                .flex()
                .flex_row()
                .child(cell(q2))
                .child(cell(q3)),
        )
        .into_any_element()
}

pub enum SectionStatus<'a> {
    Loading,
    Empty(&'a str),
    Error {
        message: &'a str,
        on_retry: Box<dyn Fn(&mut App) + 'static>,
    },
    Ready(Vec<CarouselCardData>),
}

fn apply_scrollbar_drag(
    mouse_x: Pixels,
    bounds: Bounds<Pixels>,
    thumb_frac: f32,
    handle: &ScrollHandle,
) {
    let width = f32::from(bounds.size.width).max(1.0);
    let raw_frac = ((f32::from(mouse_x) - f32::from(bounds.origin.x)) / width).clamp(0.0, 1.0);
    let travel = (1.0 - thumb_frac).max(0.001);
    let scroll_frac = ((raw_frac - thumb_frac * 0.5) / travel).clamp(0.0, 1.0);
    let max_w = f32::from(handle.max_offset().width).max(0.0);
    let current = handle.offset();
    handle.set_offset(point(px(-(scroll_frac * max_w)), current.y));
}

#[allow(clippy::too_many_arguments)]
pub fn render_grid_section(
    section_id: &'static str,
    title: &'static str,
    viewport_width: Pixels,
    hover_state: &CardHoverState,
    on_hover_card: &HoverCardFn,
    status: SectionStatus<'_>,
    scale: f32,
) -> AnyElement {
    let vp_w_f = f32::from(viewport_width);
    let side_pad = if vp_w_f < 700.0 {
        16.0
    } else {
        sf(33.0, scale)
    };
    let avail_w = (vp_w_f - 2.0 * side_pad - 18.0).max(200.0);
    let gap = if vp_w_f < 700.0 {
        sf(14.0, scale)
    } else {
        sf(22.0, scale)
    };
    let target_w = sf(220.0, scale);
    let min_cols = if avail_w < 340.0 { 1.0 } else { 2.0 };
    let cols = ((avail_w + gap) / (target_w + gap))
        .floor()
        .clamp(min_cols, 7.0) as usize;
    let card_w = (avail_w - gap * ((cols - 1) as f32)) / (cols as f32);
    let card_size = px(card_w);

    let header = div()
        .w_full()
        .text_size(s(28.0, scale))
        .font_weight(FontWeight::BOLD)
        .text_color(theme::text_primary())
        .child(title);

    let body: AnyElement = match status {
        SectionStatus::Loading => div()
            .flex()
            .flex_row()
            .gap(px(gap))
            .children((0..cols).map(|i| {
                div()
                    .id(SharedString::from(format!("{section_id}-grid-skel-{i}")))
                    .flex_none()
                    .size(card_size)
                    .rounded(s(8.0, scale))
                    .bg(theme::glass_surface())
                    .border_1()
                    .border_color(theme::glass_border())
                    .flex()
                    .items_end()
                    .p(s(16.0, scale))
                    .child(
                        div()
                            .w(s(120.0, scale))
                            .h(s(14.0, scale))
                            .rounded(s(6.0, scale))
                            .bg(theme::active_pill()),
                    )
            }))
            .into_any_element(),
        SectionStatus::Empty(msg) => div()
            .w_full()
            .h(s(200.0, scale))
            .rounded(s(10.0, scale))
            .bg(theme::glass_surface())
            .border_1()
            .border_color(theme::glass_border())
            .flex()
            .items_center()
            .justify_center()
            .px(s(24.0, scale))
            .child(
                div()
                    .text_size(s(15.0, scale))
                    .text_color(theme::text_secondary())
                    .child(msg.to_string()),
            )
            .into_any_element(),
        SectionStatus::Error { message, on_retry } => div()
            .w_full()
            .h(s(200.0, scale))
            .rounded(s(10.0, scale))
            .bg(theme::glass_surface())
            .border_1()
            .border_color(theme::error_border())
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(s(12.0, scale))
            .px(s(24.0, scale))
            .child(
                div()
                    .text_size(s(15.0, scale))
                    .text_color(theme::text_primary())
                    .child(message.to_string()),
            )
            .child({
                let retry_id = format!("{section_id}-grid-retry");
                let btn = div()
                    .id(SharedString::from(retry_id.clone()))
                    .px(s(18.0, scale))
                    .py(s(8.0, scale))
                    .rounded(s(18.0, scale))
                    .cursor_pointer()
                    .text_size(s(14.0, scale))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::text_primary())
                    .on_click(move |_, _, cx| on_retry(cx))
                    .child("Retry");
                theme::apply_smooth_hover(
                    btn,
                    retry_id,
                    theme::active_pill(),
                    theme::glass_surface_hover(),
                )
            })
            .into_any_element(),
        SectionStatus::Ready(cards) => {
            if cards.is_empty() {
                div()
                    .w_full()
                    .h(s(180.0, scale))
                    .rounded(s(10.0, scale))
                    .bg(theme::glass_surface())
                    .border_1()
                    .border_color(theme::glass_border())
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .text_size(s(15.0, scale))
                            .text_color(theme::text_secondary())
                            .child("Nothing to show here yet."),
                    )
                    .into_any_element()
            } else {
                let mut rows: Vec<Vec<(usize, CarouselCardData)>> = Vec::new();
                for (idx, card) in cards.into_iter().enumerate() {
                    if idx % cols == 0 {
                        rows.push(Vec::with_capacity(cols));
                    }
                    if let Some(last) = rows.last_mut() {
                        last.push((idx, card));
                    }
                }
                div()
                    .flex()
                    .flex_col()
                    .gap(px(gap))
                    .w_full()
                    .children(rows.into_iter().map(|row| {
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(gap))
                            .w_full()
                            .children(row.into_iter().map(|(idx, card)| {
                                render_card_with_size(
                                    section_id,
                                    idx,
                                    card,
                                    hover_state,
                                    on_hover_card,
                                    card_size,
                                    scale,
                                )
                            }))
                    }))
                    .into_any_element()
            }
        }
    };

    div()
        .flex()
        .flex_col()
        .gap(s(18.0, scale))
        .w_full()
        .child(header)
        .child(body)
        .into_any_element()
}

pub fn render_carousel_section(
    section_id: &'static str,
    title: &'static str,
    scroll: &CarouselScrollState,
    hover_state: &CardHoverState,
    on_hover_card: &HoverCardFn,
    status: SectionStatus<'_>,
    scale: f32,
) -> AnyElement {
    let scroll_handle = &scroll.handle;
    let max_x = f32::from(scroll_handle.max_offset().width).max(0.0);
    let cur_x = (-f32::from(scroll_handle.offset().x)).clamp(0.0, max_x);
    let has_scrollable_cards =
        matches!(&status, SectionStatus::Ready(cards) if !cards.is_empty()) && max_x > 1.0;

    let can_prev = has_scrollable_cards && cur_x > 0.5;
    let can_next = has_scrollable_cards && cur_x < max_x - 0.5;
    let scroll_step = sf(556.0, scale);

    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .w_full()
        .child(
            div()
                .text_size(s(30.0, scale))
                .font_weight(FontWeight::BOLD)
                .text_color(theme::text_primary())
                .child(title),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(s(20.0, scale))
                .child(chevron_button(
                    SharedString::from(format!("{section_id}-prev")),
                    "icons/chevron-left.svg",
                    scroll_handle.clone(),
                    scroll_step,
                    can_prev,
                    scale,
                ))
                .child(chevron_button(
                    SharedString::from(format!("{section_id}-next")),
                    "icons/chevron-right.svg",
                    scroll_handle.clone(),
                    -scroll_step,
                    can_next,
                    scale,
                )),
        );

    let card_size = s(240.0, scale);
    let card_radius = s(8.0, scale);
    let card_gap = s(32.0, scale);

    let body: AnyElement = match status {
        SectionStatus::Loading => div()
            .flex()
            .flex_row()
            .gap(card_gap)
            .overflow_hidden()
            .children((0..5).map(|i| {
                div()
                    .id(SharedString::from(format!("{section_id}-skel-{i}")))
                    .flex_none()
                    .size(card_size)
                    .rounded(card_radius)
                    .bg(theme::glass_surface())
                    .border_1()
                    .border_color(theme::glass_border())
                    .flex()
                    .items_end()
                    .p(s(16.0, scale))
                    .child(
                        div()
                            .w(s(140.0, scale))
                            .h(s(16.0, scale))
                            .rounded(s(6.0, scale))
                            .bg(theme::active_pill()),
                    )
            }))
            .into_any_element(),
        SectionStatus::Empty(msg) => div()
            .w_full()
            .h(card_size)
            .rounded(s(10.0, scale))
            .bg(theme::glass_surface())
            .border_1()
            .border_color(theme::glass_border())
            .flex()
            .items_center()
            .justify_center()
            .px(s(24.0, scale))
            .child(
                div()
                    .text_size(s(16.0, scale))
                    .text_color(theme::text_secondary())
                    .child(msg.to_string()),
            )
            .into_any_element(),
        SectionStatus::Error { message, on_retry } => div()
            .w_full()
            .h(card_size)
            .rounded(s(10.0, scale))
            .bg(theme::glass_surface())
            .border_1()
            .border_color(theme::error_border())
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(s(12.0, scale))
            .px(s(24.0, scale))
            .child(
                div()
                    .text_size(s(15.0, scale))
                    .text_color(theme::text_primary())
                    .child(message.to_string()),
            )
            .child({
                let retry_id = format!("{section_id}-retry");
                let btn = div()
                    .id(SharedString::from(retry_id.clone()))
                    .px(s(18.0, scale))
                    .py(s(8.0, scale))
                    .rounded(s(18.0, scale))
                    .cursor_pointer()
                    .text_size(s(14.0, scale))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::text_primary())
                    .on_click(move |_, _, cx| on_retry(cx))
                    .child("Retry");
                theme::apply_smooth_hover(
                    btn,
                    retry_id,
                    theme::active_pill(),
                    theme::glass_surface_hover(),
                )
            })
            .into_any_element(),
        SectionStatus::Ready(cards) => {
            if cards.is_empty() {
                div()
                    .w_full()
                    .h(card_size)
                    .rounded(s(10.0, scale))
                    .bg(theme::glass_surface())
                    .border_1()
                    .border_color(theme::glass_border())
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .text_size(s(16.0, scale))
                            .text_color(theme::text_secondary())
                            .child("Nothing to show here yet."),
                    )
                    .into_any_element()
            } else {
                let thumb_frac = if max_x > 1.0 {
                    (900.0 / (900.0 + max_x)).clamp(0.18, 0.75)
                } else {
                    1.0
                };
                let thumb_left_frac = if max_x > 1.0 {
                    (cur_x / max_x) * (1.0 - thumb_frac)
                } else {
                    0.0
                };

                let bar_bounds_cell = scroll.bar_bounds.clone();
                let dragging_cell = scroll.dragging.clone();

                div()
                    .flex()
                    .flex_col()
                    .gap(s(12.0, scale))
                    .w_full()
                    .child(
                        div()
                            .id(SharedString::from(format!("{section_id}-strip")))
                            .track_scroll(scroll_handle)
                            .overflow_x_scroll()
                            .on_scroll_wheel({
                                let handle = scroll_handle.clone();
                                move |event, window, cx| {
                                    let delta = event.delta.pixel_delta(px(48.0));
                                    let horiz = if delta.x.abs() > px(0.5) {
                                        f32::from(delta.x)
                                    } else if event.modifiers.shift {
                                        f32::from(delta.y)
                                    } else {
                                        0.0
                                    };
                                    if horiz.abs() > 0.5 {
                                        let current = handle.offset();
                                        let max_w = f32::from(handle.max_offset().width).max(0.0);
                                        let next_x =
                                            (f32::from(current.x) + horiz).clamp(-max_w, 0.0);
                                        handle.set_offset(point(px(next_x), current.y));
                                        window.refresh();
                                        cx.stop_propagation();
                                    }
                                }
                            })
                            .flex()
                            .flex_row()
                            .gap(card_gap)
                            .w_full()
                            .children(cards.into_iter().enumerate().map(|(idx, card)| {
                                render_card(
                                    section_id,
                                    idx,
                                    card,
                                    hover_state,
                                    on_hover_card,
                                    scale,
                                )
                            })),
                    )
                    .when(max_x > 1.0, |col| {
                        col.child(
                            div()
                                .id(SharedString::from(format!("{section_id}-scrollbar")))
                                .w_full()
                                .h(s(14.0, scale))
                                .flex()
                                .items_center()
                                .relative()
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, {
                                    let bounds_cell = bar_bounds_cell.clone();
                                    let drag_cell = dragging_cell.clone();
                                    let handle = scroll_handle.clone();
                                    move |event, window, cx| {
                                        drag_cell.set(true);
                                        if let Some(bounds) = bounds_cell.get() {
                                            apply_scrollbar_drag(
                                                event.position.x,
                                                bounds,
                                                thumb_frac,
                                                &handle,
                                            );
                                            window.refresh();
                                        }
                                        cx.stop_propagation();
                                    }
                                })
                                .on_mouse_move({
                                    let bounds_cell = bar_bounds_cell.clone();
                                    let drag_cell = dragging_cell.clone();
                                    let handle = scroll_handle.clone();
                                    move |event, window, _| {
                                        if event.dragging()
                                            && drag_cell.get()
                                            && let Some(bounds) = bounds_cell.get()
                                        {
                                            apply_scrollbar_drag(
                                                event.position.x,
                                                bounds,
                                                thumb_frac,
                                                &handle,
                                            );
                                            window.refresh();
                                        }
                                    }
                                })
                                .on_mouse_up(MouseButton::Left, {
                                    let drag_cell = dragging_cell.clone();
                                    move |_, _, _| drag_cell.set(false)
                                })
                                .on_mouse_up_out(MouseButton::Left, {
                                    let drag_cell = dragging_cell.clone();
                                    move |_, _, _| drag_cell.set(false)
                                })
                                .child(
                                    div()
                                        .w_full()
                                        .h(s(6.0, scale))
                                        .rounded(s(3.0, scale))
                                        .bg(theme::scroll_track())
                                        .relative()
                                        .overflow_hidden()
                                        .child(
                                            div()
                                                .absolute()
                                                .top(px(0.0))
                                                .bottom(px(0.0))
                                                .left(relative(thumb_left_frac))
                                                .w(relative(thumb_frac))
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
                                ),
                        )
                    })
                    .into_any_element()
            }
        }
    };

    div()
        .flex()
        .flex_col()
        .gap(s(18.0, scale))
        .w_full()
        .child(header)
        .child(body)
        .into_any_element()
}

fn chevron_button(
    id: SharedString,
    icon_path: &'static str,
    scroll_handle: ScrollHandle,
    delta_x: f32,
    enabled: bool,
    scale: f32,
) -> impl IntoElement {
    let id_str = id.to_string();
    let scroll_key = format!("carousel-scroll-{id_str}");
    let btn = div()
        .id(id)
        .size(s(38.0, scale))
        .rounded(s(19.0, scale))
        .flex()
        .items_center()
        .justify_center()
        .when(enabled, |el| {
            let btn_with_click = el.cursor_pointer().on_click(move |_, window, _| {
                motion::smooth_scroll_x(&scroll_key, scroll_handle.clone(), delta_x, window);
            });
            theme::apply_smooth_hover(
                btn_with_click,
                id_str,
                theme::transparent(),
                theme::glass_surface_hover(),
            )
        });
    btn.child(
        svg()
            .path(icon_path)
            .size(s(32.0, scale))
            .text_color(if enabled {
                theme::text_primary()
            } else {
                theme::icon_disabled()
            }),
    )
}

fn render_card(
    section_id: &str,
    idx: usize,
    card: CarouselCardData,
    hover_state: &CardHoverState,
    on_hover_card: &HoverCardFn,
    scale: f32,
) -> impl IntoElement {
    render_card_with_size(
        section_id,
        idx,
        card,
        hover_state,
        on_hover_card,
        s(240.0, scale),
        scale,
    )
}

fn render_card_with_size(
    section_id: &str,
    idx: usize,
    card: CarouselCardData,
    _hover_state: &CardHoverState,
    _on_hover_card: &HoverCardFn,
    card_size: Pixels,
    scale: f32,
) -> impl IntoElement {
    let on_open = card.on_open;
    let on_toggle_save = card.on_toggle_save;
    let on_more: Option<Rc<dyn Fn(Point<Pixels>, &mut App) + 'static>> = card.on_more.map(Rc::from);
    let is_saved = card.is_saved.unwrap_or(false);
    let card_key = format!("{section_id}-card-{idx}-{}", card.id);
    let card_id = SharedString::from(card_key.clone());
    let card_radius = s(8.0, scale);

    let hover_t = motion::hover_progress(&card_key);
    let press_t = motion::press_progress(&card_key);
    let sleek = motion::current_settings().sleek_curves;
    let lift_y = if sleek {
        (-3.0 * hover_t + 1.5 * press_t) * scale
    } else {
        0.0
    };
    let border_c = motion::lerp_rgba(theme::glass_border(), theme::focus_ring(), hover_t);

    let key_hov = card_key.clone();
    let key_down = card_key.clone();
    let key_up = card_key.clone();
    let key_up_out = card_key;

    div()
        .id(card_id)
        .flex_none()
        .size(card_size)
        .rounded(card_radius)
        .bg(theme::glass_surface())
        .border_1()
        .border_color(border_c)
        .overflow_hidden()
        .relative()
        .top(px(lift_y))
        .cursor_pointer()
        .on_hover(move |hovered, window, _| {
            motion::set_hovered(&key_hov, *hovered, window);
            if !*hovered {
                motion::set_pressed(&key_hov, false, window);
            }
        })
        .on_mouse_down(MouseButton::Left, move |_, window, _| {
            motion::set_pressed(&key_down, true, window);
        })
        .on_mouse_up(MouseButton::Left, move |_, window, _| {
            motion::set_pressed(&key_up, false, window);
        })
        .on_mouse_up_out(MouseButton::Left, move |_, window, _| {
            motion::set_pressed(&key_up_out, false, window);
        })
        .when_some(on_more.clone(), |el, more_cb| {
            el.on_mouse_down(MouseButton::Right, move |event, _, cx| {
                cx.stop_propagation();
                more_cb(event.position, cx);
            })
        })
        .on_click(move |_, _, cx| on_open(cx))
        .when(card.collage_images.len() >= 2, |el| {
            el.child(render_cover_collage(&card.collage_images, card_radius))
        })
        .when(card.collage_images.len() < 2, |el| {
            el.when_some(card.image, |el, render_img| {
                el.child(
                    img(render_img)
                        .size_full()
                        .object_fit(ObjectFit::Cover)
                        .rounded(card_radius),
                )
            })
        })
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(relative(0.42))
                .bg(linear_gradient(
                    0.0,
                    linear_color_stop(rgba(0x0E0B18B8), 0.0),
                    linear_color_stop(rgba(0x0E0B1800), 1.0),
                )),
        )
        .when(hover_t > 0.004, |el| {
            el.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(relative(0.60))
                    .bg(theme::card_hover_black())
                    .opacity(hover_t),
            )
        })
        .when(sleek && press_t > 0.005, |el| {
            el.child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(motion::scale_alpha(rgba(0xFFFFFF1E), press_t)),
            )
        })
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .px(s(12.0, scale))
                .pb(s(10.0, scale))
                .pt(s(12.0, scale))
                .flex()
                .flex_row()
                .items_end()
                .justify_between()
                .gap(s(6.0, scale))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(0.0))
                        .child(
                            div()
                                .text_size(s(15.0, scale))
                                .line_height(relative(1.15))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text_primary())
                                .truncate()
                                .child(card.title),
                        )
                        .child(
                            div()
                                .text_size(s(13.0, scale))
                                .line_height(relative(1.15))
                                .text_color(theme::text_secondary())
                                .truncate()
                                .child(card.subtitle),
                        ),
                )
                .when(on_toggle_save.is_some() || on_more.is_some(), |row| {
                    row.child(
                        div()
                            .flex_none()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(s(4.0, scale))
                            .when_some(on_toggle_save, |actions, save_cb| {
                                let save_id = format!("{section_id}-save-{idx}");
                                let btn = div()
                                    .id(SharedString::from(save_id.clone()))
                                    .size(s(28.0, scale))
                                    .rounded(s(14.0, scale))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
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
                                    .on_click(move |_, _, cx| {
                                        cx.stop_propagation();
                                        save_cb(cx);
                                    })
                                    .child(
                                        svg()
                                            .path(if is_saved {
                                                "icons/save-filled.svg"
                                            } else {
                                                "icons/save.svg"
                                            })
                                            .size(s(16.0, scale))
                                            .text_color(theme::text_primary()),
                                    );
                                actions.child(theme::apply_smooth_button_bg(
                                    btn,
                                    save_id,
                                    is_saved,
                                    rgba(0x00000033),
                                    theme::active_pill(),
                                    theme::active_pill(),
                                ))
                            })
                            .when_some(on_more, |actions, more_cb| {
                                let more_id = format!("{section_id}-more-{idx}");
                                let btn = div()
                                    .id(SharedString::from(more_id.clone()))
                                    .size(s(28.0, scale))
                                    .rounded(s(14.0, scale))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .tooltip(move |_, cx| {
                                        theme::TooltipPill::build("More options", scale, cx)
                                    })
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(move |event, _, cx| {
                                        cx.stop_propagation();
                                        more_cb(event.position(), cx);
                                    })
                                    .child(
                                        svg()
                                            .path("icons/more.svg")
                                            .size(s(16.0, scale))
                                            .text_color(theme::text_primary()),
                                    );
                                actions.child(theme::apply_smooth_hover(
                                    btn,
                                    more_id,
                                    rgba(0x00000033),
                                    theme::active_pill(),
                                ))
                            }),
                    )
                }),
        )
}
