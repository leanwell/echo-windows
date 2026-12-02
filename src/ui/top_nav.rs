use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, Entity, ImageSource, InteractiveElement, IntoElement, ObjectFit, ParentElement, Resource,
    StatefulInteractiveElement, Styled, StyledImage as _, Window, div, img, px, svg,
};

use crate::models::Route;
use crate::state::EchoState;
use crate::ui::motion::{self, MotionProfile};
use crate::ui::text_input::SearchInput;
use crate::ui::theme::{self, s, sf};

#[allow(clippy::too_many_arguments)]
pub fn render_top_nav(
    state_entity: &Entity<EchoState>,
    search_input: &Entity<SearchInput>,
    settings_open: bool,
    frosted_opacity: f32,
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
    let search_t = motion::spring_initial(
        "nav-search-open",
        0.0,
        if search_open { 1.0 } else { 0.0 },
        MotionProfile::Panel,
    )
    .clamp(0.0, 1.0);
    let show_search_input = search_open || search_t > 0.01;
    let frosted_backdrop = state.frosted_backdrop.clone();
    let viewport = window.viewport_size();
    let vp_w = f32::from(viewport.width);
    let vp_h = f32::from(viewport.height);

    let is_compact = vp_w < 780.0;
    let is_narrow = vp_w < 600.0;
    let hide_logo = show_search_input && vp_w < 740.0;

    let nav_h = px(theme::top_nav_height_px(vp_h, scale));
    let nav_px = if is_narrow {
        s(12.0, scale)
    } else if is_compact {
        s(20.0, scale)
    } else {
        s(33.0, scale)
    };
    let tab_w = if is_narrow {
        sf(44.0, scale)
    } else if is_compact {
        sf(60.0, scale)
    } else {
        sf(84.0, scale)
    };
    let tab_gap = if is_narrow {
        sf(4.0, scale)
    } else {
        sf(8.0, scale)
    };
    let tab_h_base = if vp_h < 620.0 || is_narrow {
        38.0
    } else {
        44.0
    };
    let tab_h = s(tab_h_base, scale);
    let tab_r = s(tab_h_base * 0.5, scale);
    let logo_w = if is_compact {
        s(90.0, scale)
    } else {
        s(123.0, scale)
    };
    let logo_h = if is_compact {
        s(17.0, scale)
    } else {
        s(22.0, scale)
    };

    div()
        .w_full()
        .h(nav_h)
        .relative()
        .px(nav_px)
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(s(8.0, scale))
        .border_b_1()
        .border_color(theme::glass_rim_border())
        .child(theme::frosted_glass_layers(
            frosted_backdrop,
            viewport,
            false,
            frosted_opacity,
        ))
        .child(
            div()
                .relative()
                .when(!hide_logo, |el| el.flex_1().min_w_0())
                .when(hide_logo, |el| el.flex_none().w_0().overflow_hidden())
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
                                .h(logo_h)
                                .w(logo_w)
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
                    let pill_pos = motion::spring(
                        "nav-active-pill-idx",
                        active_idx as f32,
                        MotionProfile::Pill,
                    );
                    let pill_x = pill_pos * (tab_w + tab_gap);
                    row.child(
                        div()
                            .id("nav-active-pill")
                            .absolute()
                            .top_0()
                            .left(px(pill_x))
                            .w(px(tab_w))
                            .h(tab_h)
                            .rounded(tab_r)
                            .bg(theme::active_pill())
                            .border_1()
                            .border_color(theme::glass_rim_border()),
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
                .when(show_search_input, |el| {
                    let target_w = if hide_logo {
                        let tabs_total = 3.0 * tab_w + 2.0 * tab_gap;
                        let right_btns = sf(96.0, scale);
                        let side_pad = if is_narrow { sf(24.0, scale) } else { sf(40.0, scale) };
                        (vp_w - tabs_total - right_btns - side_pad - sf(24.0, scale))
                            .clamp(120.0, sf(320.0, scale))
                    } else {
                        ((vp_w - 3.0 * tab_w - 2.0 * tab_gap) * 0.5 - sf(140.0, scale))
                            .clamp(140.0, sf(320.0, scale))
                    };
                    el.child(
                        div()
                            .id("nav-search-slide")
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .justify_end()
                            .w(px(target_w * search_t))
                            .opacity(search_t)
                            .child(search_input.clone()),
                    )
                })
                .child({
                    let btn = div()
                        .id("nav-search-toggle")
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_none()
                        .size(s(38.0, scale))
                        .rounded(s(19.0, scale))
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
                        });
                    theme::apply_smooth_button_bg(
                        btn,
                        "nav-search-toggle",
                        search_open,
                        theme::transparent(),
                        theme::active_pill(),
                        theme::glass_surface_hover(),
                    )
                    .child(
                        svg()
                            .path("icons/search.svg")
                            .size(s(22.0, scale))
                            .text_color(theme::text_primary()),
                    )
                })
                .child({
                    let btn = div()
                        .id("nav-settings-toggle")
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_none()
                        .size(s(38.0, scale))
                        .rounded(s(19.0, scale))
                        .cursor_pointer()
                        .tooltip(move |_, cx| theme::TooltipPill::build("Settings", scale, cx))
                        .on_click(move |_, _, cx| on_toggle_settings(cx));
                    theme::apply_smooth_button_bg(
                        btn,
                        "nav-settings-toggle",
                        settings_open,
                        theme::transparent(),
                        theme::active_pill(),
                        theme::glass_surface_hover(),
                    )
                    .child(
                        svg()
                            .path("icons/settings.svg")
                            .size(s(20.0, scale))
                            .text_color(theme::text_primary()),
                    )
                }),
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
    let btn = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .w(px(tab_w))
        .h(tab_h)
        .rounded(tab_r)
        .cursor_pointer()
        .tooltip(move |_, cx| theme::TooltipPill::build(label, scale, cx))
        .on_click(move |_, _, cx| {
            state.update(cx, |s, cx| s.set_route(target.clone(), cx));
        });
    theme::with_smooth_hover(btn, id, theme::glass_surface_hover(), tab_r).child(
        svg()
            .path(icon_path)
            .size(s(24.0, scale))
            .text_color(theme::text_primary()),
    )
}
