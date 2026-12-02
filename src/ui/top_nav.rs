use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Animation, AnimationExt as _, App, Entity, ImageSource, InteractiveElement, IntoElement,
    ObjectFit, ParentElement, Resource, SharedString, StatefulInteractiveElement, Styled,
    StyledImage as _, Window, div, ease_out_quint, img, px, svg,
};

use crate::models::Route;
use crate::state::EchoState;
use crate::ui::text_input::SearchInput;
use crate::ui::theme::{self, s, sf};

#[allow(clippy::too_many_arguments)]
pub fn render_top_nav(
    state_entity: &Entity<EchoState>,
    search_input: &Entity<SearchInput>,
    settings_open: bool,
    nav_prev_idx: usize,
    nav_anim_gen: u64,
    search_closing: bool,
    search_anim_gen: u64,
    on_toggle_settings: impl Fn(&mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let state = state_entity.read(cx);
    let scale = state.ui_scale;
    let active_route = match &state.route {
        Route::Expanded(_) => &state.previous_dashboard_route,
        other => other,
    };
    let active_tab_idx = match active_route {
        Route::Home => Some(0usize),
        Route::Discover => Some(1usize),
        Route::Saved => Some(2usize),
        _ => None,
    };
    let search_open = state.search_open;
    let frosted_backdrop = state.frosted_backdrop.clone();
    let shader_visible = state.shader_visible();
    let viewport = window.viewport_size();

    let tab_w = sf(84.0, scale);
    let tab_gap = sf(8.0, scale);
    let tab_h = s(44.0, scale);
    let tab_r = s(22.0, scale);

    div()
        .w_full()
        .h(s(67.0, scale))
        .relative()
        .px(s(33.0, scale))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .border_b_1()
        .border_color(theme::glass_rim_border())
        .shadow(vec![theme::subtle_nav_shadow(scale)])
        .child(theme::frosted_glass_layers(
            frosted_backdrop,
            viewport,
            false,
            shader_visible,
        ))
        .child(
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_row()
                .items_center()
                .child(
                    div()
                        .id("brand-logo-home")
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .on_click({
                            let state = state_entity.clone();
                            move |_, _, cx| {
                                state.update(cx, |s, cx| s.set_route(Route::Home, cx));
                            }
                        })
                        .child(
                            img(ImageSource::Resource(Resource::Embedded("logo.png".into())))
                                .h(s(22.0, scale))
                                .w(s(123.0, scale))
                                .object_fit(ObjectFit::Contain),
                        ),
                ),
        )
        .child(
            div()
                .flex_none()
                .relative()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(tab_gap))
                .when_some(active_tab_idx, |row, active_idx| {
                    let from_x = (nav_prev_idx.min(2) as f32) * (tab_w + tab_gap);
                    let to_x = (active_idx as f32) * (tab_w + tab_gap);
                    row.child(
                        div()
                            .id("nav-active-pill")
                            .absolute()
                            .top_0()
                            .w(px(tab_w))
                            .h(tab_h)
                            .rounded(tab_r)
                            .bg(theme::active_pill())
                            .border_1()
                            .border_color(theme::glass_rim_border())
                            .with_animation(
                                SharedString::from(format!("nav-pill-slide-{nav_anim_gen}")),
                                Animation::new(Duration::from_millis(240))
                                    .with_easing(ease_out_quint()),
                                move |el, delta| {
                                    let x = from_x + (to_x - from_x) * delta;
                                    el.left(px(x))
                                },
                            ),
                    )
                })
                .child(nav_tab_button(
                    "nav-home",
                    "icons/home.svg",
                    "Home",
                    scale,
                    tab_w,
                    tab_h,
                    tab_r,
                    state_entity.clone(),
                    Route::Home,
                ))
                .child(nav_tab_button(
                    "nav-discover",
                    "icons/discover.svg",
                    "Discover",
                    scale,
                    tab_w,
                    tab_h,
                    tab_r,
                    state_entity.clone(),
                    Route::Discover,
                ))
                .child(nav_tab_button(
                    "nav-saved",
                    "icons/saved.svg",
                    "Saved",
                    scale,
                    tab_w,
                    tab_h,
                    tab_r,
                    state_entity.clone(),
                    Route::Saved,
                )),
        )
        .child(
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_row()
                .items_center()
                .justify_end()
                .gap(s(10.0, scale))
                .when(search_open || search_closing, |el| {
                    let target_w = sf(320.0, scale);
                    let opening = search_open;
                    el.child(
                        div()
                            .id("nav-search-slide")
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .justify_end()
                            .child(search_input.clone())
                            .with_animation(
                                SharedString::from(format!("search-open-{search_anim_gen}")),
                                Animation::new(Duration::from_millis(220))
                                    .with_easing(ease_out_quint()),
                                move |anim_el, delta| {
                                    let t = if opening { delta } else { 1.0 - delta };
                                    anim_el.w(px(target_w * t)).opacity(t)
                                },
                            ),
                    )
                })
                .child(
                    div()
                        .id("nav-search-toggle")
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_none()
                        .size(s(38.0, scale))
                        .rounded(s(19.0, scale))
                        .when(search_open, |el| el.bg(theme::active_pill()))
                        .hover(|s_el| s_el.bg(theme::glass_surface_hover()))
                        .cursor_pointer()
                        .tooltip(move |_, cx| theme::TooltipPill::build("Search", scale, cx))
                        .on_click({
                            let state = state_entity.clone();
                            let input = search_input.clone();
                            move |_, window, cx| {
                                let currently_open = state.read(cx).search_open;
                                if currently_open {
                                    let q = input.read(cx).value.clone();
                                    if !q.trim().is_empty() {
                                        state.update(cx, |s, cx| s.submit_search(q, cx));
                                    } else {
                                        state.update(cx, |s, cx| s.set_search_open(false, cx));
                                    }
                                } else {
                                    state.update(cx, |s, cx| s.set_search_open(true, cx));
                                    input.read(cx).focus(window);
                                }
                            }
                        })
                        .child(
                            svg()
                                .path("icons/search.svg")
                                .size(s(22.0, scale))
                                .text_color(theme::text_primary()),
                        ),
                )
                .child(
                    div()
                        .id("nav-settings-toggle")
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_none()
                        .size(s(38.0, scale))
                        .rounded(s(19.0, scale))
                        .when(settings_open, |el| el.bg(theme::active_pill()))
                        .hover(|s_el| s_el.bg(theme::glass_surface_hover()))
                        .cursor_pointer()
                        .tooltip(move |_, cx| theme::TooltipPill::build("Settings", scale, cx))
                        .on_click(move |_, _, cx| on_toggle_settings(cx))
                        .child(
                            svg()
                                .path("icons/settings.svg")
                                .size(s(20.0, scale))
                                .text_color(theme::text_primary()),
                        ),
                ),
        )
}

#[allow(clippy::too_many_arguments)]
fn nav_tab_button(
    id: &'static str,
    icon_path: &'static str,
    label: &'static str,
    scale: f32,
    tab_w: f32,
    tab_h: gpui::Pixels,
    tab_r: gpui::Pixels,
    state: Entity<EchoState>,
    target: Route,
) -> impl IntoElement {
    div()
        .id(id)
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .w(px(tab_w))
        .h(tab_h)
        .rounded(tab_r)
        .hover(|s_el| s_el.bg(theme::glass_surface_hover()))
        .cursor_pointer()
        .tooltip(move |_, cx| theme::TooltipPill::build(label, scale, cx))
        .on_click(move |_, _, cx| {
            state.update(cx, |s, cx| s.set_route(target.clone(), cx));
        })
        .child(
            svg()
                .path(icon_path)
                .size(s(24.0, scale))
                .text_color(theme::text_primary()),
        )
}
