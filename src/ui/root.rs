use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Animation, AnimationExt as _, AnyElement, App, AppContext as _, Bounds, ClipboardItem, Context,
    Corners, Entity, FocusHandle, Focusable, FontWeight, ImageSource, InteractiveElement,
    IntoElement, MouseButton, ObjectFit, ParentElement, Pixels, Point, Render, Resource,
    SharedString, StatefulInteractiveElement, Styled, StyledImage as _, Subscription, Task, Window,
    canvas, div, ease_out_quint, hsla, img, linear_color_stop, linear_gradient, point, px,
    relative, rgba,
};

use crate::actions::{
    CloseOverlay, FocusSearch, NextTrack, PrevTrack, SeekBackward, SeekForward, ToggleExpanded,
    ToggleMute, TogglePlayPause, VolumeDown, VolumeUp,
};
use crate::models::{ExpandedTab, LoadState, LyricsAlign, LyricsTheme, Route, SettingsTab};
use crate::state::EchoState;
use crate::ui::carousel::{
    CardHoverState, ContextMenuRequest, HoverCardFn, OpenContextMenuFn,
};
use crate::ui::dashboard::{DashboardScrollHandles, render_dashboard};
use crate::ui::expanded::{ExpandedScrollHandles, render_expanded};
use crate::ui::playback_bar::{PlaybackBarState, render_playback_bar};
use crate::ui::text_input::SearchInput;
use crate::ui::theme::{self, s, sf};
use crate::ui::top_nav::render_top_nav;

type SharedMenuAction = Rc<dyn Fn(&mut App) + 'static>;
type SharedSliderChange = Rc<dyn Fn(f32, &mut App) + 'static>;

pub struct ActiveContextMenuItem {
    pub label: SharedString,
    pub on_click: SharedMenuAction,
}

pub struct ActiveContextMenu {
    pub title: String,
    pub position: Point<Pixels>,
    pub items: Vec<ActiveContextMenuItem>,
}

impl From<ContextMenuRequest> for ActiveContextMenu {
    fn from(req: ContextMenuRequest) -> Self {
        Self {
            title: req.title,
            position: req.position,
            items: req
                .items
                .into_iter()
                .map(|item| ActiveContextMenuItem {
                    label: item.label,
                    on_click: Rc::from(item.on_click),
                })
                .collect(),
        }
    }
}

#[derive(Clone, Default)]
pub struct SliderDragState {
    active_id: Rc<Cell<Option<&'static str>>>,
    bounds: Rc<RefCell<HashMap<&'static str, Bounds<Pixels>>>>,
}

pub struct EchoApp {
    pub state: Entity<EchoState>,
    pub search_input: Entity<SearchInput>,
    pub focus_handle: FocusHandle,
    pub dashboard_scrolls: DashboardScrollHandles,
    pub expanded_scrolls: ExpandedScrollHandles,
    pub playback_bar: PlaybackBarState,
    pub card_hover: CardHoverState,
    pub copied_error: Option<String>,
    pub error_details_open: bool,
    pub last_error_banner: Option<String>,
    pub settings_open: bool,
    pub settings_tab: SettingsTab,
    pub slider_drag: SliderDragState,
    pub live_search_dismissed: bool,
    pub active_menu: Option<ActiveContextMenu>,
    last_nav_idx: usize,
    prev_nav_idx: usize,
    nav_anim_gen: u64,
    was_expanded: bool,
    last_expanded_tab: Option<ExpandedTab>,
    closing_expanded_tab: Option<ExpandedTab>,
    expanded_anim_gen: u64,
    _expanded_close_task: Option<Task<()>>,
    was_search_open: bool,
    search_closing: bool,
    search_anim_gen: u64,
    _search_close_task: Option<Task<()>>,
    exp_prev_tab: ExpandedTab,
    exp_tab_anim_gen: u64,
    last_dash_route: Route,
    route_anim_gen: u64,
    settings_anim_gen: u64,
    was_live_search: bool,
    live_search_anim_gen: u64,
    menu_anim_gen: u64,
    last_toast: Option<String>,
    toast_anim_gen: u64,
    marquee_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EchoApp {
    pub fn new(state: Entity<EchoState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window);
        let view_weak = cx.entity().downgrade();
        let initial_scale = state.read(cx).ui_scale;

        let search_input = cx.new(|cx| {
            let mut input = SearchInput::new(cx);
            input.ui_scale = initial_scale;

            let state_change = state.clone();
            let view_change = view_weak.clone();
            input.on_change = Some(Rc::new(move |query, _, cx| {
                let q = query.to_string();
                let _ = view_change.update(cx, |this, _| {
                    this.live_search_dismissed = false;
                    this.active_menu = None;
                });
                state_change.update(cx, |s, cx| s.request_live_search(q, cx));
            }));

            let state_submit = state.clone();
            let view_submit = view_weak.clone();
            let root_focus = focus_handle.clone();
            input.on_submit = Some(Rc::new(move |query, window, cx| {
                let q = query.to_string();
                let _ = view_submit.update(cx, |this, _| {
                    this.live_search_dismissed = true;
                    this.active_menu = None;
                });
                state_submit.update(cx, |s, cx| s.submit_search(q, cx));
                root_focus.focus(window);
            }));

            let state_esc = state.clone();
            let view_esc = view_weak.clone();
            let root_focus_esc = focus_handle.clone();
            input.on_escape = Some(Rc::new(move |window, cx| {
                let _ = view_esc.update(cx, |this, _| {
                    this.live_search_dismissed = true;
                    this.active_menu = None;
                });
                state_esc.update(cx, |s, cx| s.set_search_open(false, cx));
                root_focus_esc.focus(window);
            }));

            input
        });

        let state_obs = state.clone();
        let sub_state = cx.observe(&state, |_, _, cx| cx.notify());
        let sub_window = cx.observe_window_activation(window, move |_, window, cx| {
            let active = window.is_window_active();
            state_obs.update(cx, |s, cx| s.set_window_focused(active, cx));
        });

        Self {
            state,
            search_input,
            focus_handle,
            dashboard_scrolls: DashboardScrollHandles::new(),
            expanded_scrolls: ExpandedScrollHandles::new(),
            playback_bar: PlaybackBarState::new(),
            card_hover: CardHoverState::default(),
            copied_error: None,
            error_details_open: false,
            last_error_banner: None,
            settings_open: false,
            settings_tab: SettingsTab::General,
            slider_drag: SliderDragState::default(),
            live_search_dismissed: false,
            active_menu: None,
            last_nav_idx: 0,
            prev_nav_idx: 0,
            nav_anim_gen: 0,
            was_expanded: false,
            last_expanded_tab: None,
            closing_expanded_tab: None,
            expanded_anim_gen: 0,
            _expanded_close_task: None,
            was_search_open: false,
            search_closing: false,
            search_anim_gen: 0,
            _search_close_task: None,
            exp_prev_tab: ExpandedTab::UpNext,
            exp_tab_anim_gen: 0,
            last_dash_route: Route::Home,
            route_anim_gen: 0,
            settings_anim_gen: 0,
            was_live_search: false,
            live_search_anim_gen: 0,
            menu_anim_gen: 0,
            last_toast: None,
            toast_anim_gen: 0,
            marquee_task: None,
            _subscriptions: vec![sub_state, sub_window],
        }
    }
}

impl Focusable for EchoApp {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for EchoApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (
            route,
            prev_dashboard,
            palette,
            angle_deg,
            blurred_frames,
            cover_luminance,
            beat_pulse,
            shader_cfg,
            shader_transition_gen,
            expanded_fullscreen,
            error_banner,
            toast_message,
            scale,
            search_open,
            live_query,
            is_playing,
        ) = {
            let s = self.state.read(cx);
            (
                s.route.clone(),
                s.previous_dashboard_route.clone(),
                s.ambient_palette,
                s.ambient_angle_deg,
                s.active_cover_blurred_frames.clone(),
                s.active_cover_luminance,
                s.beat_pulse,
                s.shader_settings,
                s.shader_transition_gen,
                s.expanded_fullscreen,
                s.error_banner.clone(),
                s.toast_message.clone(),
                s.ui_scale,
                s.search_open,
                s.live_search_query.clone(),
                s.is_playing,
            )
        };

        let want_marquee = self.playback_bar.marquee_needed.get() && is_playing;
        if want_marquee && self.marquee_task.is_none() {
            let view_weak = cx.entity().downgrade();
            self.marquee_task = Some(cx.spawn(async move |_, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(33))
                        .await;
                    let keep_going = view_weak
                        .update(cx, |this, cx| {
                            let active = this.playback_bar.marquee_needed.get()
                                && this.state.read(cx).is_playing;
                            if active {
                                cx.notify();
                            } else {
                                this.marquee_task = None;
                            }
                            active
                        })
                        .unwrap_or(false);
                    if !keep_going {
                        break;
                    }
                }
            }));
        } else if !want_marquee {
            self.marquee_task = None;
        }

        if (self.search_input.read(cx).ui_scale - scale).abs() > 0.001 {
            self.search_input.update(cx, |input, _| {
                input.ui_scale = scale;
            });
        }

        let nav_route = match &route {
            Route::Expanded(_) => &prev_dashboard,
            other => other,
        };
        if nav_route != &self.last_dash_route {
            self.last_dash_route = nav_route.clone();
            self.route_anim_gen = self.route_anim_gen.wrapping_add(1);
        }
        if let Some(cur_nav_idx) = match nav_route {
            Route::Home => Some(0usize),
            Route::Discover => Some(1usize),
            Route::Saved => Some(2usize),
            _ => None,
        } && cur_nav_idx != self.last_nav_idx
        {
            self.prev_nav_idx = self.last_nav_idx;
            self.last_nav_idx = cur_nav_idx;
            self.nav_anim_gen = self.nav_anim_gen.wrapping_add(1);
        }

        let current_expanded = match route {
            Route::Expanded(tab) => Some(tab),
            _ => None,
        };
        let is_expanded = current_expanded.is_some();

        if !self.was_expanded && is_expanded {
            self.closing_expanded_tab = None;
            self._expanded_close_task = None;
            self.expanded_anim_gen = self.expanded_anim_gen.wrapping_add(1);
            self.was_expanded = true;
            if let Some(tab) = current_expanded {
                self.exp_prev_tab = tab;
                self.exp_tab_anim_gen = 0;
            }
            self.last_expanded_tab = current_expanded;
        } else if self.was_expanded && !is_expanded {
            self.closing_expanded_tab = self.last_expanded_tab.or(Some(ExpandedTab::UpNext));
            self.expanded_anim_gen = self.expanded_anim_gen.wrapping_add(1);
            self.was_expanded = false;
            let view_weak = cx.entity().downgrade();
            self._expanded_close_task = Some(cx.spawn(async move |_, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(290))
                    .await;
                let _ = view_weak.update(cx, |this, cx| {
                    if !this.was_expanded {
                        this.closing_expanded_tab = None;
                        cx.notify();
                    }
                });
            }));
        } else if let Some(tab) = current_expanded {
            if let Some(prev) = self.last_expanded_tab
                && prev != tab
            {
                self.exp_prev_tab = prev;
                self.exp_tab_anim_gen = self.exp_tab_anim_gen.wrapping_add(1);
            }
            self.last_expanded_tab = current_expanded;
        }

        let active_expanded_tab = current_expanded.or(self.closing_expanded_tab);

        if !self.was_search_open && search_open {
            self.search_closing = false;
            self._search_close_task = None;
            self.search_anim_gen = self.search_anim_gen.wrapping_add(1);
            self.was_search_open = true;
        } else if self.was_search_open && !search_open {
            self.search_closing = true;
            self.search_anim_gen = self.search_anim_gen.wrapping_add(1);
            self.was_search_open = false;
            let view_weak = cx.entity().downgrade();
            self._search_close_task = Some(cx.spawn(async move |_, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(230))
                    .await;
                let _ = view_weak.update(cx, |this, cx| {
                    if !this.was_search_open {
                        this.search_closing = false;
                        cx.notify();
                    }
                });
            }));
        }

        let is_full_search = matches!(route, Route::Search);
        let in_fullscreen = is_expanded && expanded_fullscreen;
        let (primary_c, secondary_c) = theme::palette_hsla(palette);
        let vp_h = f32::from(window.viewport_size().height).max(400.0);

        let view_handle = cx.entity().clone();
        let menu_handle = view_handle.clone();
        let open_menu_cb: OpenContextMenuFn = Rc::new(move |req, cx| {
            menu_handle.update(cx, |this, cx| {
                this.active_menu = Some(ActiveContextMenu::from(req));
                this.menu_anim_gen = this.menu_anim_gen.wrapping_add(1);
                cx.notify();
            });
        });

        let hover_handle = view_handle.clone();
        let hover_card_cb: HoverCardFn = Rc::new(move |hovered_id, cx| {
            hover_handle.update(cx, |this, cx| {
                if this.card_hover.set_hovered(hovered_id) {
                    cx.notify();
                }
            });
        });

        let expanded_notify_handle = view_handle.clone();
        let expanded_notify_cb: Rc<dyn Fn(&mut App) + 'static> = Rc::new(move |cx| {
            expanded_notify_handle.update(cx, |_, cx| cx.notify());
        });

        let dashboard_view = render_dashboard(
            &self.state,
            &self.dashboard_scrolls,
            &self.card_hover,
            &hover_card_cb,
            open_menu_cb.clone(),
            window,
            cx,
        );
        let expanded_view = active_expanded_tab.map(|tab| {
            render_expanded(
                &self.state,
                tab,
                self.exp_prev_tab,
                self.exp_tab_anim_gen,
                &mut self.expanded_scrolls,
                open_menu_cb,
                expanded_notify_cb,
                window,
                cx,
            )
        });

        let exp_gen = self.expanded_anim_gen;
        let opening_exp = is_expanded;
        let route_anim_gen = self.route_anim_gen;

        if error_banner != self.last_error_banner {
            self.last_error_banner = error_banner.clone();
            if error_banner.is_none() {
                self.error_details_open = false;
            }
        }

        let copy_handle = view_handle.clone();
        let dismiss_handle = view_handle.clone();
        let details_toggle_handle = view_handle.clone();
        let settings_toggle_handle = view_handle.clone();
        let volume_toggle_handle = view_handle.clone();
        let bar_notify_handle = view_handle.clone();
        let has_current_track = self.state.read(cx).current_track().is_some();
        let is_copied = error_banner
            .as_ref()
            .is_some_and(|msg| self.copied_error.as_ref() == Some(msg));

        let show_live_search = search_open
            && !self.live_search_dismissed
            && !is_expanded
            && !is_full_search
            && live_query.chars().count() >= 2;

        if show_live_search && !self.was_live_search {
            self.live_search_anim_gen = self.live_search_anim_gen.wrapping_add(1);
        }
        self.was_live_search = show_live_search;

        if toast_message != self.last_toast {
            if toast_message.is_some() {
                self.toast_anim_gen = self.toast_anim_gen.wrapping_add(1);
            }
            self.last_toast = toast_message.clone();
        }

        let live_search_overlay = if show_live_search {
            Some(render_live_search_dropdown(
                &self.state,
                &self.focus_handle,
                &view_handle,
                self.live_search_anim_gen,
                scale,
                cx,
            ))
        } else {
            None
        };

        let context_menu_overlay = self.active_menu.as_ref().map(|menu| {
            render_context_menu_overlay(menu, &view_handle, self.menu_anim_gen, scale, window)
        });

        let settings_overlay = if self.settings_open {
            Some(render_settings_modal(
                &self.state,
                &view_handle,
                self.settings_tab,
                &self.slider_drag,
                self.settings_anim_gen,
                scale,
                vp_h,
                cx,
            ))
        } else {
            None
        };

        let toast_overlay =
            toast_message.map(|msg| render_toast_banner(msg, self.toast_anim_gen, scale));

        let error_details_overlay = if self.error_details_open {
            error_banner.as_ref().map(|msg| {
                render_error_details_modal(
                    msg.clone(),
                    is_copied,
                    has_current_track,
                    &self.state,
                    &view_handle,
                    scale,
                )
            })
        } else {
            None
        };

        div()
            .id("echo-root")
            .key_context("EchoWorkspace")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &TogglePlayPause, _, cx| {
                this.state.update(cx, |s, cx| s.toggle_play_pause(cx));
            }))
            .on_action(cx.listener(|this, _: &NextTrack, _, cx| {
                this.state.update(cx, |s, cx| s.next_track(cx));
            }))
            .on_action(cx.listener(|this, _: &PrevTrack, _, cx| {
                this.state.update(cx, |s, cx| s.prev_track(cx));
            }))
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                this.live_search_dismissed = false;
                this.active_menu = None;
                this.state.update(cx, |s, cx| s.set_search_open(true, cx));
                this.search_input.read(cx).focus(window);
            }))
            .on_action(cx.listener(|this, _: &CloseOverlay, window, cx| {
                if this.active_menu.take().is_some() {
                    cx.notify();
                    return;
                }
                if this.error_details_open {
                    this.error_details_open = false;
                    cx.notify();
                    return;
                }
                if this.settings_open {
                    this.settings_open = false;
                    cx.notify();
                    return;
                }
                if this.playback_bar.volume_popover_open {
                    this.playback_bar.volume_popover_open = false;
                    this.playback_bar.volume_anim_gen =
                        this.playback_bar.volume_anim_gen.wrapping_add(1);
                    cx.notify();
                    return;
                }
                let (search_open, in_expanded, in_fs) = {
                    let s = this.state.read(cx);
                    (
                        s.search_open,
                        matches!(s.route, Route::Expanded(_)),
                        s.expanded_fullscreen,
                    )
                };
                if search_open {
                    this.live_search_dismissed = true;
                    this.state.update(cx, |s, cx| s.set_search_open(false, cx));
                    this.focus_handle.focus(window);
                } else if in_expanded && in_fs {
                    this.state
                        .update(cx, |s, cx| s.toggle_expanded_fullscreen(cx));
                } else if in_expanded {
                    this.state.update(cx, |s, cx| s.toggle_expanded(cx));
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleExpanded, _, cx| {
                this.state.update(cx, |s, cx| s.toggle_expanded(cx));
            }))
            .on_action(cx.listener(|this, _: &ToggleMute, _, cx| {
                this.state.update(cx, |s, cx| s.toggle_mute(cx));
            }))
            .on_action(cx.listener(|this, _: &SeekForward, _, cx| {
                this.state.update(cx, |s, cx| s.seek_relative(10, cx));
            }))
            .on_action(cx.listener(|this, _: &SeekBackward, _, cx| {
                this.state.update(cx, |s, cx| s.seek_relative(-10, cx));
            }))
            .on_action(cx.listener(|this, _: &VolumeUp, _, cx| {
                this.state.update(cx, |s, cx| {
                    let next = (s.volume + 0.05).min(1.0);
                    s.set_volume(next, cx);
                });
            }))
            .on_action(cx.listener(|this, _: &VolumeDown, _, cx| {
                this.state.update(cx, |s, cx| {
                    let next = (s.volume - 0.05).max(0.0);
                    s.set_volume(next, cx);
                });
            }))
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .font_family(theme::FONT_FAMILY)
            .text_color(theme::text_primary())
            .bg(rgba(0x161124FF))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .overflow_hidden()
                    .child(
                        img(ImageSource::Resource(Resource::Embedded(
                            "backdrop.png".into(),
                        )))
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                    )
                    .child(div().absolute().inset_0().bg(theme::dashboard_tint())),
            )
            .when(
                active_expanded_tab.is_some()
                    || (shader_cfg.enabled
                        && shader_cfg.show_on_browse_pages
                        && blurred_frames.is_some()),
                |el| {
                    let browse_shader =
                        shader_cfg.enabled && shader_cfg.show_on_browse_pages && blurred_frames.is_some();
                    let trans_ms = shader_cfg.transition_duration_ms.clamp(150, 2500) as u64;
                    let pulse_mult = if shader_cfg.audio_reactive {
                        1.0 + beat_pulse * (shader_cfg.scale_boost_pct / 100.0)
                    } else {
                        1.0
                    };
                    let dim_alpha = if shader_cfg.dim_bright_artwork && cover_luminance > 0.50 {
                        let excess = ((cover_luminance - 0.50) / 0.50).clamp(0.0, 1.0);
                        (excess * shader_cfg.dim_strength).clamp(0.0, 0.75)
                    } else {
                        0.0
                    };

                    let bg_layer = div()
                        .id("shader-backdrop-layer")
                        .absolute()
                        .inset_0()
                        .overflow_hidden()
                        .when(active_expanded_tab.is_some(), |layer| {
                            layer.bg(linear_gradient(
                                angle_deg,
                                linear_color_stop(primary_c, 0.0),
                                linear_color_stop(secondary_c, 1.0),
                            ))
                        })
                        .when(shader_cfg.enabled, |layer| {
                            layer.when_some(blurred_frames, |layer, frames| {
                                let total = frames.frame_count().max(1);
                                let frame_idx =
                                    ((angle_deg / 360.0) * (total as f32)).floor().max(0.0)
                                        as usize
                                        % total;
                                let shader_opacity = shader_cfg.opacity.clamp(0.05, 1.0);
                                layer.child(
                                    canvas(
                                        |_, _, _| {},
                                        move |bounds, _, window, _| {
                                            // Oversize past viewport bounds so rotated and beat-pulsed edges never flicker.
                                            let side = bounds.size.width.max(bounds.size.height)
                                                * 1.08
                                                * pulse_mult;
                                            let center = bounds.center();
                                            let cover_bounds = Bounds {
                                                origin: point(
                                                    center.x - side * 0.5,
                                                    center.y - side * 0.5,
                                                ),
                                                size: gpui::size(side, side),
                                            };
                                            let _ = window.paint_image(
                                                cover_bounds,
                                                Corners::default(),
                                                frames.clone(),
                                                frame_idx,
                                                false,
                                            );
                                        },
                                    )
                                    .size_full()
                                    .absolute()
                                    .inset_0()
                                    .opacity(shader_opacity)
                                    .with_animation(
                                        SharedString::from(format!(
                                            "shader-track-fade-{shader_transition_gen}"
                                        )),
                                        Animation::new(Duration::from_millis(trans_ms))
                                            .with_easing(ease_out_quint()),
                                        move |anim_el, delta| {
                                            anim_el.opacity(shader_opacity * delta)
                                        },
                                    ),
                                )
                            })
                        })
                        .when(dim_alpha > 0.01, |layer| {
                            layer.child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .bg(hsla(0.0, 0.0, 0.0, dim_alpha)),
                            )
                        });
                    let bg_el: AnyElement = if !browse_shader && active_expanded_tab.is_some() {
                        bg_layer
                            .with_animation(
                                SharedString::from(format!("expanded-bg-fade-{exp_gen}")),
                                Animation::new(Duration::from_millis(280))
                                    .with_easing(ease_out_quint()),
                                move |anim_el, delta| {
                                    let alpha = if opening_exp { delta } else { 1.0 - delta };
                                    anim_el.opacity(alpha)
                                },
                            )
                            .into_any_element()
                    } else {
                        bg_layer.into_any_element()
                    };
                    el.child(bg_el)
                },
            )
            .child(
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .flex_col()
                    .when(!in_fullscreen, |col| {
                        col.child(render_top_nav(
                            &self.state,
                            &self.search_input,
                            self.settings_open,
                            self.prev_nav_idx,
                            self.nav_anim_gen,
                            self.search_closing,
                            self.search_anim_gen,
                            move |cx| {
                                settings_toggle_handle.update(cx, |this, cx| {
                                    this.active_menu = None;
                                    this.settings_open = !this.settings_open;
                                    if this.settings_open {
                                        this.settings_anim_gen =
                                            this.settings_anim_gen.wrapping_add(1);
                                    }
                                    cx.notify();
                                });
                            },
                            window,
                            cx,
                        ))
                    })
                    .when_some(error_banner, |col, msg| {
                        let summary = summarize_error(&msg);
                        col.child(
                            div()
                                .mx(s(33.0, scale))
                                .mt(s(10.0, scale))
                                .px(s(14.0, scale))
                                .py(s(8.0, scale))
                                .rounded(s(10.0, scale))
                                .bg(theme::error_surface())
                                .border_1()
                                .border_color(theme::error_border())
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap(s(12.0, scale))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(s(13.0, scale))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme::text_primary())
                                        .truncate()
                                        .child(summary),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap(s(6.0, scale))
                                        .when(has_current_track, |row| {
                                            let st_retry = self.state.clone();
                                            let dh = copy_handle.clone();
                                            row.child(
                                                div()
                                                    .id("retry-error-banner")
                                                    .px(s(10.0, scale))
                                                    .py(s(4.0, scale))
                                                    .rounded(s(12.0, scale))
                                                    .bg(theme::active_pill())
                                                    .hover(|s_el| {
                                                        s_el.bg(theme::glass_surface_hover())
                                                    })
                                                    .cursor_pointer()
                                                    .text_size(s(12.0, scale))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme::text_primary())
                                                    .on_click(move |_, _, cx| {
                                                        dh.update(cx, |this, _| {
                                                            this.error_details_open = false;
                                                            this.copied_error = None;
                                                        });
                                                        st_retry.update(cx, |s, cx| {
                                                            s.retry_current_track(cx)
                                                        });
                                                    })
                                                    .child("Retry"),
                                            )
                                        })
                                        .child(
                                            div()
                                                .id("view-error-banner")
                                                .px(s(10.0, scale))
                                                .py(s(4.0, scale))
                                                .rounded(s(12.0, scale))
                                                .bg(theme::glass_surface())
                                                .hover(|s_el| s_el.bg(theme::active_pill()))
                                                .cursor_pointer()
                                                .text_size(s(12.0, scale))
                                                .text_color(theme::text_primary())
                                                .on_click(move |_, _, cx| {
                                                    details_toggle_handle.update(cx, |this, cx| {
                                                        this.error_details_open =
                                                            !this.error_details_open;
                                                        cx.notify();
                                                    });
                                                })
                                                .child("View error"),
                                        )
                                        .child(
                                            div()
                                                .id("dismiss-error-banner")
                                                .px(s(10.0, scale))
                                                .py(s(4.0, scale))
                                                .rounded(s(12.0, scale))
                                                .bg(theme::glass_surface())
                                                .hover(|s_el| s_el.bg(theme::active_pill()))
                                                .cursor_pointer()
                                                .text_size(s(12.0, scale))
                                                .text_color(theme::text_primary())
                                                .on_click({
                                                    let state = self.state.clone();
                                                    move |_, _, cx| {
                                                        dismiss_handle.update(cx, |this, _| {
                                                            this.copied_error = None;
                                                            this.error_details_open = false;
                                                        });
                                                        state.update(cx, |s, cx| {
                                                            s.dismiss_error(cx)
                                                        });
                                                    }
                                                })
                                                .child("Dismiss"),
                                        ),
                                ),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .w_full()
                            .relative()
                            .overflow_hidden()
                            .when(!is_expanded || self.closing_expanded_tab.is_some(), |el| {
                                el.child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "dash-route-{route_anim_gen}"
                                        )))
                                        .relative()
                                        .size_full()
                                        .flex()
                                        .flex_col()
                                        .child(dashboard_view)
                                        .with_animation(
                                            SharedString::from(format!(
                                                "dash-route-anim-{route_anim_gen}"
                                            )),
                                            Animation::new(Duration::from_millis(220))
                                                .with_easing(ease_out_quint()),
                                            move |anim_el, delta| {
                                                if route_anim_gen == 0 {
                                                    anim_el
                                                } else {
                                                    anim_el
                                                        .top(px(12.0 * (1.0 - delta)))
                                                        .opacity(0.25 + 0.75 * delta)
                                                }
                                            },
                                        ),
                                )
                            })
                            .when_some(expanded_view, |el, exp| {
                                let sheet = div()
                                    .id("expanded-slide-sheet")
                                    .absolute()
                                    .left_0()
                                    .right_0()
                                    .h_full()
                                    .flex()
                                    .flex_col()
                                    .child(exp)
                                    .with_animation(
                                        SharedString::from(format!("expanded-slide-{exp_gen}")),
                                        Animation::new(Duration::from_millis(280))
                                            .with_easing(ease_out_quint()),
                                        move |anim_el, delta| {
                                            let top_offset = if opening_exp {
                                                vp_h * (1.0 - delta)
                                            } else {
                                                vp_h * delta
                                            };
                                            anim_el.top(px(top_offset))
                                        },
                                    );
                                el.child(sheet)
                            }),
                    )
                    .when(!in_fullscreen, |col| {
                        col.child(render_playback_bar(
                            &self.state,
                            &mut self.playback_bar,
                            move |cx| {
                                volume_toggle_handle.update(cx, |this, cx| {
                                    this.playback_bar.volume_popover_open =
                                        !this.playback_bar.volume_popover_open;
                                    this.playback_bar.volume_anim_gen =
                                        this.playback_bar.volume_anim_gen.wrapping_add(1);
                                    cx.notify();
                                });
                            },
                            move |cx| {
                                bar_notify_handle.update(cx, |_, cx| cx.notify());
                            },
                            window,
                            cx,
                        ))
                    }),
            )
            .when_some(toast_overlay, |el, toast| el.child(toast))
            .when_some(live_search_overlay, |el, modal| el.child(modal))
            .when_some(context_menu_overlay, |el, menu| el.child(menu))
            .when_some(settings_overlay, |el, modal| el.child(modal))
            .when_some(error_details_overlay, |el, modal| el.child(modal))
    }
}

pub fn summarize_error(raw: &str) -> &'static str {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("stream")
        || lower.contains("decode")
        || lower.contains("io error")
        || lower.contains("http")
        || lower.contains("timeout")
        || lower.contains("timed out")
        || lower.contains("dns")
        || lower.contains("connect")
        || lower.contains("body")
        || lower.contains("network")
    {
        "Playback interrupted. Check your connection and try again."
    } else if lower.contains("lyric") {
        "Could not load lyrics right now."
    } else {
        "Playback error occurred. Try again or inspect details."
    }
}

fn render_error_details_modal(
    raw_error: String,
    is_copied: bool,
    has_current_track: bool,
    state_entity: &Entity<EchoState>,
    view_handle: &Entity<EchoApp>,
    scale: f32,
) -> AnyElement {
    let vh_backdrop = view_handle.clone();
    let vh_close = view_handle.clone();
    let vh_copy = view_handle.clone();
    let vh_retry = view_handle.clone();
    let st_retry = state_entity.clone();
    let raw_for_copy = raw_error.clone();

    div()
        .id("error-details-backdrop")
        .occlude()
        .absolute()
        .inset_0()
        .bg(rgba(0x09061299))
        .flex()
        .items_center()
        .justify_center()
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            cx.stop_propagation();
            vh_backdrop.update(cx, |this, cx| {
                this.error_details_open = false;
                cx.notify();
            });
        })
        .child(
            div()
                .id("error-details-card")
                .occlude()
                .w(s(480.0, scale))
                .max_w(s(560.0, scale))
                .p(s(20.0, scale))
                .rounded(s(14.0, scale))
                .bg(theme::popover_bg())
                .border_1()
                .border_color(theme::glass_rim_border())
                .shadow(vec![theme::glass_shadow(scale)])
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .flex()
                .flex_col()
                .gap(s(14.0, scale))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(s(18.0, scale))
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::text_primary())
                                .child("Error Details"),
                        )
                        .child(settings_pill("err-details-close", "Close", false, scale, move |cx| {
                            vh_close.update(cx, |this, cx| {
                                this.error_details_open = false;
                                cx.notify();
                            });
                        })),
                )
                .child(
                    div()
                        .w_full()
                        .p(s(12.0, scale))
                        .rounded(s(10.0, scale))
                        .bg(rgba(0x0A0812CC))
                        .border_1()
                        .border_color(theme::glass_border())
                        .text_size(s(12.0, scale))
                        .text_color(theme::text_secondary())
                        .child(raw_error),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_end()
                        .gap(s(8.0, scale))
                        .child(settings_pill(
                            "err-details-copy",
                            if is_copied { "Copied" } else { "Copy" },
                            is_copied,
                            scale,
                            move |cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    raw_for_copy.clone(),
                                ));
                                vh_copy.update(cx, |this, cx| {
                                    this.copied_error = Some(raw_for_copy.clone());
                                    cx.notify();
                                });
                            },
                        ))
                        .when(has_current_track, |row| {
                            row.child(settings_pill(
                                "err-details-retry",
                                "Retry",
                                true,
                                scale,
                                move |cx| {
                                    vh_retry.update(cx, |this, _| {
                                        this.error_details_open = false;
                                        this.copied_error = None;
                                    });
                                    st_retry.update(cx, |s, cx| s.retry_current_track(cx));
                                },
                            ))
                        }),
                ),
        )
        .into_any_element()
}

fn render_toast_banner(message: String, anim_gen: u64, scale: f32) -> AnyElement {
    let base_right = sf(33.0, scale);
    div()
        .id("echo-toast")
        .occlude()
        .absolute()
        .top(s(78.0, scale))
        .right(px(base_right))
        .px(s(16.0, scale))
        .py(s(10.0, scale))
        .rounded(s(12.0, scale))
        .bg(theme::popover_bg())
        .border_1()
        .border_color(theme::glass_rim_border())
        .shadow(vec![theme::glass_shadow(scale)])
        .flex()
        .flex_row()
        .items_center()
        .gap(s(10.0, scale))
        .child(
            div()
                .flex_none()
                .size(s(8.0, scale))
                .rounded(s(4.0, scale))
                .bg(theme::accent_seeker()),
        )
        .child(
            div()
                .text_size(s(13.0, scale))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::text_primary())
                .child(message),
        )
        .with_animation(
            SharedString::from(format!("toast-slide-{anim_gen}")),
            Animation::new(Duration::from_millis(220)).with_easing(ease_out_quint()),
            move |el, delta| {
                el.right(px(base_right - 22.0 * (1.0 - delta)))
                    .opacity(delta)
            },
        )
        .into_any_element()
}

fn render_live_search_dropdown(
    state_entity: &Entity<EchoState>,
    root_focus: &FocusHandle,
    view_handle: &Entity<EchoApp>,
    anim_gen: u64,
    scale: f32,
    cx: &App,
) -> AnyElement {
    let state = state_entity.read(cx);
    let query = state.live_search_query.clone();

    enum LiveHit {
        Song(crate::models::Track),
        Album(crate::models::AlbumItem),
        Artist(crate::models::ArtistItem),
    }

    let body: AnyElement = match &state.live_search_results {
        LoadState::Idle => div().into_any_element(),
        LoadState::Loading => div()
            .px(s(14.0, scale))
            .py(s(14.0, scale))
            .text_size(s(13.0, scale))
            .text_color(theme::text_secondary())
            .child("Searching...")
            .into_any_element(),
        LoadState::Error(msg) => div()
            .px(s(14.0, scale))
            .py(s(12.0, scale))
            .text_size(s(13.0, scale))
            .text_color(theme::error_border())
            .child(msg.clone())
            .into_any_element(),
        LoadState::Loaded(res) => {
            let mut hits: Vec<LiveHit> = Vec::new();
            let mut used_songs = 0usize;
            for t in res.songs.iter().take(2) {
                hits.push(LiveHit::Song(t.clone()));
                used_songs += 1;
            }
            if let Some(alb) = res.albums.iter().find(|a| !a.is_playlist) {
                hits.push(LiveHit::Album(alb.clone()));
            }
            if let Some(pl) = res.albums.iter().find(|a| a.is_playlist) {
                hits.push(LiveHit::Album(pl.clone()));
            }
            if let Some(artist) = res.artists.first() {
                hits.push(LiveHit::Artist(artist.clone()));
            }
            for t in res.songs.iter().skip(used_songs) {
                if hits.len() >= 6 {
                    break;
                }
                hits.push(LiveHit::Song(t.clone()));
            }

            if hits.is_empty() {
                div()
                    .px(s(14.0, scale))
                    .py(s(14.0, scale))
                    .text_size(s(13.0, scale))
                    .text_color(theme::text_secondary())
                    .child(format!("No quick matches for \"{query}\"."))
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .flex_col()
                    .gap(s(4.0, scale))
                    .p(s(8.0, scale))
                    .children(hits.into_iter().enumerate().map(|(row_idx, hit)| {
                        let (title, subtitle, thumb_url) = match &hit {
                            LiveHit::Song(t) => (
                                t.title.clone(),
                                format!("{}  Song", t.artist),
                                t.thumbnail_url.clone(),
                            ),
                            LiveHit::Album(a) => (
                                a.title.clone(),
                                format!(
                                    "{}  {}",
                                    a.subtitle,
                                    if a.is_playlist { "Playlist" } else { "Album" }
                                ),
                                a.thumbnail_url.clone(),
                            ),
                            LiveHit::Artist(a) => {
                                (a.name.clone(), "Artist".to_string(), a.thumbnail_url.clone())
                            }
                        };
                        let key_id = match &hit {
                            LiveHit::Song(t) => format!("live-hit-{row_idx}-{}", t.id),
                            LiveHit::Album(a) => format!("live-hit-{row_idx}-{}", a.id),
                            LiveHit::Artist(a) => format!("live-hit-{row_idx}-{}", a.id),
                        };
                        let cover = thumb_url.as_deref().and_then(|u| state.get_image(u));
                        let state_click = state_entity.clone();
                        let view_click = view_handle.clone();
                        let focus_click = root_focus.clone();

                        div()
                            .id(SharedString::from(key_id))
                            .px(s(10.0, scale))
                            .py(s(8.0, scale))
                            .rounded(s(8.0, scale))
                            .hover(|s_el| s_el.bg(theme::glass_surface_hover()))
                            .cursor_pointer()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(s(10.0, scale))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                view_click.update(cx, |this, _| {
                                    this.live_search_dismissed = true;
                                });
                                match &hit {
                                    LiveHit::Song(track) => {
                                        let single = track.clone();
                                        state_click.update(cx, |s, cx| {
                                            s.play_track_with_radio(single, cx);
                                        });
                                    }
                                    LiveHit::Album(album) => {
                                        let alb = album.clone();
                                        state_click.update(cx, |s, cx| s.open_collection(alb, cx));
                                    }
                                    LiveHit::Artist(artist) => {
                                        let art = artist.clone();
                                        state_click.update(cx, |s, cx| s.open_artist(art, cx));
                                    }
                                }
                                focus_click.focus(window);
                            })
                            .child(
                                div()
                                    .flex_none()
                                    .size(s(38.0, scale))
                                    .rounded(s(6.0, scale))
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
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(0.0))
                                    .child(
                                        div()
                                            .text_size(s(14.0, scale))
                                            .line_height(relative(1.15))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::text_primary())
                                            .truncate()
                                            .child(title),
                                    )
                                    .child(
                                        div()
                                            .text_size(s(12.0, scale))
                                            .line_height(relative(1.15))
                                            .text_color(theme::text_secondary())
                                            .truncate()
                                            .child(subtitle),
                                    ),
                            )
                    }))
                    .into_any_element()
            }
        }
    };

    let view_dismiss = view_handle.clone();
    let view_all = view_handle.clone();
    let state_all = state_entity.clone();
    let focus_all = root_focus.clone();
    let query_for_all = query.clone();

    let base_top = sf(64.0, scale);
    div()
        .id("live-search-dropdown")
        .occlude()
        .absolute()
        .top(px(base_top))
        .right(s(90.0, scale))
        .w(s(400.0, scale))
        .rounded(s(12.0, scale))
        .bg(theme::popover_bg())
        .border_1()
        .border_color(theme::glass_rim_border())
        .shadow(vec![theme::glass_shadow(scale)])
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down_out(move |_, _, cx| {
            view_dismiss.update(cx, |this, cx| {
                this.live_search_dismissed = true;
                cx.notify();
            });
        })
        .flex()
        .flex_col()
        .child(body)
        .child(
            div()
                .id("live-search-see-all")
                .border_t_1()
                .border_color(theme::glass_border())
                .px(s(14.0, scale))
                .py(s(10.0, scale))
                .hover(|s_el| s_el.bg(theme::glass_surface_hover()))
                .cursor_pointer()
                .text_size(s(13.0, scale))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text_primary())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    view_all.update(cx, |this, _| {
                        this.live_search_dismissed = true;
                    });
                    let q = query_for_all.clone();
                    state_all.update(cx, |s, cx| s.submit_search(q, cx));
                    focus_all.focus(window);
                })
                .child(format!("See all results for \"{query}\"")),
        )
        .with_animation(
            SharedString::from(format!("live-search-slide-{anim_gen}")),
            Animation::new(Duration::from_millis(200)).with_easing(ease_out_quint()),
            move |el, delta| {
                el.top(px(base_top - 10.0 * (1.0 - delta)))
                    .opacity(delta)
            },
        )
        .into_any_element()
}

fn render_context_menu_overlay(
    menu: &ActiveContextMenu,
    view_handle: &Entity<EchoApp>,
    anim_gen: u64,
    scale: f32,
    window: &Window,
) -> AnyElement {
    let vp = window.viewport_size();
    let menu_w = 196.0 * scale;
    let menu_h = (36.0 + (menu.items.len() as f32) * 38.0) * scale;
    let left_px = (f32::from(menu.position.x) - menu_w + 16.0 * scale)
        .clamp(12.0, (f32::from(vp.width) - menu_w - 12.0).max(12.0));
    let top_px = (f32::from(menu.position.y) - menu_h - 8.0 * scale)
        .clamp(12.0, (f32::from(vp.height) - menu_h - 12.0).max(12.0));

    let view_out = view_handle.clone();

    div()
        .id("card-context-menu")
        .occlude()
        .absolute()
        .left(px(left_px))
        .top(px(top_px))
        .w(px(menu_w))
        .p(s(6.0, scale))
        .rounded(s(10.0, scale))
        .bg(theme::popover_bg())
        .border_1()
        .border_color(theme::glass_rim_border())
        .shadow(vec![theme::glass_shadow(scale)])
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down_out(move |_, _, cx| {
            view_out.update(cx, |this, cx| {
                this.active_menu = None;
                cx.notify();
            });
        })
        .flex()
        .flex_col()
        .gap(s(2.0, scale))
        .child(
            div()
                .px(s(10.0, scale))
                .py(s(4.0, scale))
                .text_size(s(11.0, scale))
                .text_color(theme::text_muted())
                .truncate()
                .child(menu.title.clone()),
        )
        .children(menu.items.iter().enumerate().map(|(idx, item)| {
            let cb = item.on_click.clone();
            let view_item = view_handle.clone();
            div()
                .id(SharedString::from(format!("context-menu-item-{idx}")))
                .px(s(10.0, scale))
                .py(s(8.0, scale))
                .rounded(s(6.0, scale))
                .hover(|s_el| s_el.bg(theme::glass_surface_hover()))
                .cursor_pointer()
                .text_size(s(13.0, scale))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::text_primary())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    view_item.update(cx, |this, _| {
                        this.active_menu = None;
                    });
                    cb(cx);
                })
                .child(item.label.clone())
        }))
        .with_animation(
            SharedString::from(format!("context-menu-slide-{anim_gen}")),
            Animation::new(Duration::from_millis(180)).with_easing(ease_out_quint()),
            move |el, delta| el.top(px(top_px + 8.0 * (1.0 - delta))).opacity(delta),
        )
        .into_any_element()
}

fn settings_pill(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    active: bool,
    scale: f32,
    on_click: impl Fn(&mut App) + 'static,
) -> AnyElement {
    div()
        .id(id.into())
        .px(s(12.0, scale))
        .py(s(6.0, scale))
        .rounded(s(14.0, scale))
        .bg(if active {
            theme::active_pill()
        } else {
            theme::glass_surface()
        })
        .border_1()
        .border_color(if active {
            theme::focus_ring()
        } else {
            theme::glass_border()
        })
        .hover(|s_el| s_el.bg(theme::glass_surface_hover()))
        .cursor_pointer()
        .text_size(s(12.0, scale))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(theme::text_primary())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            on_click(cx);
        })
        .child(label.into())
        .into_any_element()
}

fn settings_switch(
    id: &'static str,
    on: bool,
    scale: f32,
    on_toggle: impl Fn(&mut App) + 'static,
) -> AnyElement {
    let track_w = sf(40.0, scale);
    let track_h = sf(22.0, scale);
    let dot_d = sf(16.0, scale);
    let pad = (track_h - dot_d) * 0.5;
    let dot_left = if on { track_w - dot_d - pad } else { pad };

    div()
        .id(id)
        .flex_none()
        .w(px(track_w))
        .h(px(track_h))
        .rounded(px(track_h * 0.5))
        .bg(if on {
            theme::accent_seeker()
        } else {
            rgba(0xFFFFFF2A)
        })
        .border_1()
        .border_color(if on {
            theme::focus_ring()
        } else {
            theme::glass_border()
        })
        .relative()
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            on_toggle(cx);
        })
        .child(
            div()
                .absolute()
                .top(px(pad - 1.0))
                .left(px(dot_left))
                .size(px(dot_d))
                .rounded(px(dot_d * 0.5))
                .bg(theme::text_primary()),
        )
        .into_any_element()
}

fn settings_toggle_row(
    id: &'static str,
    title: &'static str,
    subtitle: &'static str,
    on: bool,
    scale: f32,
    on_toggle: impl Fn(&mut App) + 'static,
) -> AnyElement {
    div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(s(12.0, scale))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(s(2.0, scale))
                .child(
                    div()
                        .text_size(s(13.0, scale))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text_primary())
                        .child(title),
                )
                .child(
                    div()
                        .text_size(s(11.0, scale))
                        .text_color(theme::text_muted())
                        .child(subtitle),
                ),
        )
        .child(settings_switch(id, on, scale, on_toggle))
        .into_any_element()
}

fn settings_slider_row(
    id: &'static str,
    label: &'static str,
    value_label: String,
    norm: f32,
    drag: &SliderDragState,
    scale: f32,
    on_change: SharedSliderChange,
) -> AnyElement {
    let frac = norm.clamp(0.0, 1.0);
    let active_down = drag.active_id.clone();
    let bounds_down = drag.bounds.clone();
    let cb_down = on_change.clone();

    let active_move = drag.active_id.clone();
    let bounds_move = drag.bounds.clone();
    let cb_move = on_change;

    let active_up = drag.active_id.clone();
    let active_out = drag.active_id.clone();
    let bounds_canvas = drag.bounds.clone();

    let hit_frac = |pos_x: Pixels, bounds: Bounds<Pixels>| -> f32 {
        let w = f32::from(bounds.size.width).max(1.0);
        ((f32::from(pos_x) - f32::from(bounds.origin.x)) / w).clamp(0.0, 1.0)
    };

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(s(5.0, scale))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(s(13.0, scale))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text_primary())
                        .child(label),
                )
                .child(
                    div()
                        .text_size(s(12.0, scale))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_secondary())
                        .child(value_label),
                ),
        )
        .child(
            div()
                .id(id)
                .w_full()
                .h(s(18.0, scale))
                .relative()
                .flex()
                .items_center()
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |event, _, cx| {
                    cx.stop_propagation();
                    active_down.set(Some(id));
                    if let Some(bounds) = bounds_down.borrow().get(id).copied() {
                        cb_down(hit_frac(event.position.x, bounds), cx);
                    }
                })
                .on_mouse_move(move |event, _, cx| {
                    if event.dragging()
                        && active_move.get() == Some(id)
                        && let Some(bounds) = bounds_move.borrow().get(id).copied()
                    {
                        cb_move(hit_frac(event.position.x, bounds), cx);
                    }
                })
                .on_mouse_up(MouseButton::Left, move |_, _, _| {
                    if active_up.get() == Some(id) {
                        active_up.set(None);
                    }
                })
                .on_mouse_up_out(MouseButton::Left, move |_, _, _| {
                    if active_out.get() == Some(id) {
                        active_out.set(None);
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
                                .w(relative(frac))
                                .bg(theme::accent_seeker()),
                        ),
                )
                .child(
                    div()
                        .absolute()
                        .left(relative(frac))
                        .ml(s(-7.0, scale))
                        .size(s(14.0, scale))
                        .rounded(s(7.0, scale))
                        .bg(theme::text_primary())
                        .border_1()
                        .border_color(theme::accent_seeker()),
                )
                .child(
                    canvas(
                        move |bounds, _, _| {
                            bounds_canvas.borrow_mut().insert(id, bounds);
                        },
                        |_, _, _, _| {},
                    )
                    .size_full()
                    .absolute()
                    .inset_0(),
                ),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_settings_modal(
    state_entity: &Entity<EchoState>,
    view_handle: &Entity<EchoApp>,
    active_tab: SettingsTab,
    slider_drag: &SliderDragState,
    anim_gen: u64,
    scale: f32,
    vp_h: f32,
    cx: &App,
) -> AnyElement {
    let view_close = view_handle.clone();
    let view_backdrop = view_handle.clone();
    let (
        lyrics_cfg,
        shader,
        crossfade_enabled,
        crossfade_intensity,
        current_track,
        cover_image,
        audio_level,
        beat_pulse,
    ) = {
        let s = state_entity.read(cx);
        let cur = s.current_track().cloned();
        let img = s.active_cover_hi.clone().or_else(|| {
            cur.as_ref()
                .and_then(|t| t.thumbnail_url.as_deref())
                .and_then(|u| s.get_image(u))
        });
        (
            s.lyrics_settings.clone(),
            s.shader_settings,
            s.crossfade_enabled,
            s.crossfade_intensity,
            cur,
            img,
            s.audio_level,
            s.beat_pulse,
        )
    };

    let base_top = sf(64.0, scale);
    let max_card_h = (vp_h - sf(175.0, scale)).clamp(300.0, sf(650.0, scale));

    let tab_body: AnyElement = match active_tab {
        SettingsTab::General => div()
            .flex()
            .flex_col()
            .gap(s(12.0, scale))
            .child(settings_toggle_row(
                "shader-audio-reactive",
                "Audio reactive",
                "Pulse background speed and scale in time with the music.",
                shader.audio_reactive,
                scale,
                {
                    let st = state_entity.clone();
                    move |cx| {
                        st.update(cx, |s, cx| {
                            s.update_shader_settings(false, |c| c.audio_reactive = !c.audio_reactive, cx)
                        });
                    }
                },
            ))
            .child(settings_toggle_row(
                "shader-browse-pages",
                "Show on browse pages",
                "Extend shader background to Home, Discover, Saved, and Search.",
                shader.show_on_browse_pages,
                scale,
                {
                    let st = state_entity.clone();
                    move |cx| {
                        st.update(cx, |s, cx| {
                            s.update_shader_settings(
                                false,
                                |c| c.show_on_browse_pages = !c.show_on_browse_pages,
                                cx,
                            )
                        });
                    }
                },
            ))
            .child(settings_toggle_row(
                "shader-pause-inactive",
                "Pause when inactive",
                "Stop animating shader frames while Echo is unfocused.",
                shader.pause_when_inactive,
                scale,
                {
                    let st = state_entity.clone();
                    move |cx| {
                        st.update(cx, |s, cx| {
                            s.update_shader_settings(
                                false,
                                |c| c.pause_when_inactive = !c.pause_when_inactive,
                                cx,
                            )
                        });
                    }
                },
            ))
            .into_any_element(),
        SettingsTab::Look => div()
            .flex()
            .flex_col()
            .gap(s(12.0, scale))
            .child(settings_slider_row(
                "slider-opacity",
                "Opacity",
                format!("{:.2}", shader.opacity),
                (shader.opacity - 0.10) / 0.90,
                slider_drag,
                scale,
                {
                    let st = state_entity.clone();
                    Rc::new(move |frac, cx| {
                        let val = 0.10 + frac * 0.90;
                        st.update(cx, |s, cx| {
                            s.update_shader_settings(false, |c| c.opacity = val, cx)
                        });
                    })
                },
            ))
            .child(settings_slider_row(
                "slider-warp",
                "Warp intensity",
                format!("{:.2}", shader.warp_intensity),
                shader.warp_intensity,
                slider_drag,
                scale,
                {
                    let st = state_entity.clone();
                    Rc::new(move |frac, cx| {
                        st.update(cx, |s, cx| {
                            s.update_shader_settings(true, |c| c.warp_intensity = frac, cx)
                        });
                    })
                },
            ))
            .child(settings_slider_row(
                "slider-blur",
                "Blur passes",
                format!("{}", shader.blur_passes),
                (shader.blur_passes.saturating_sub(1) as f32) / 15.0,
                slider_drag,
                scale,
                {
                    let st = state_entity.clone();
                    Rc::new(move |frac, cx| {
                        let val = (1.0 + frac * 15.0).round() as u32;
                        st.update(cx, |s, cx| {
                            s.update_shader_settings(true, |c| c.blur_passes = val.clamp(1, 16), cx)
                        });
                    })
                },
            ))
            .child(settings_slider_row(
                "slider-sat",
                "Saturation",
                format!("{:.2}", shader.saturation),
                (shader.saturation - 0.50) / 1.50,
                slider_drag,
                scale,
                {
                    let st = state_entity.clone();
                    Rc::new(move |frac, cx| {
                        let val = 0.50 + frac * 1.50;
                        st.update(cx, |s, cx| {
                            s.update_shader_settings(true, |c| c.saturation = val, cx)
                        });
                    })
                },
            ))
            .child(settings_slider_row(
                "slider-dither",
                "Dithering",
                format!("{:.3}", shader.dithering),
                shader.dithering / 0.024,
                slider_drag,
                scale,
                {
                    let st = state_entity.clone();
                    Rc::new(move |frac, cx| {
                        let val = frac * 0.024;
                        st.update(cx, |s, cx| {
                            s.update_shader_settings(true, |c| c.dithering = val, cx)
                        });
                    })
                },
            ))
            .child(settings_toggle_row(
                "shader-dim-bright",
                "Dim bright artwork",
                "Darken white and very bright covers so lyrics stay readable.",
                shader.dim_bright_artwork,
                scale,
                {
                    let st = state_entity.clone();
                    move |cx| {
                        st.update(cx, |s, cx| {
                            s.update_shader_settings(
                                false,
                                |c| c.dim_bright_artwork = !c.dim_bright_artwork,
                                cx,
                            )
                        });
                    }
                },
            ))
            .when(shader.dim_bright_artwork, |col| {
                col.child(settings_slider_row(
                    "slider-dim-strength",
                    "Dim strength",
                    format!("{}%", (shader.dim_strength * 100.0).round() as u32),
                    shader.dim_strength / 0.70,
                    slider_drag,
                    scale,
                    {
                        let st = state_entity.clone();
                        Rc::new(move |frac, cx| {
                            let val = frac * 0.70;
                            st.update(cx, |s, cx| {
                                s.update_shader_settings(false, |c| c.dim_strength = val, cx)
                            });
                        })
                    },
                ))
            })
            .into_any_element(),
        SettingsTab::Motion => div()
            .flex()
            .flex_col()
            .gap(s(14.0, scale))
            .child(settings_slider_row(
                "slider-anim-speed",
                "Animation speed",
                format!("{:.2}x", shader.animation_speed),
                shader.animation_speed / 2.50,
                slider_drag,
                scale,
                {
                    let st = state_entity.clone();
                    Rc::new(move |frac, cx| {
                        let val = frac * 2.50;
                        st.update(cx, |s, cx| {
                            s.update_shader_settings(false, |c| c.animation_speed = val, cx)
                        });
                    })
                },
            ))
            .child(settings_slider_row(
                "slider-trans-ms",
                "Transition duration",
                format!("{}ms", shader.transition_duration_ms),
                (shader.transition_duration_ms.saturating_sub(200) as f32) / 1800.0,
                slider_drag,
                scale,
                {
                    let st = state_entity.clone();
                    Rc::new(move |frac, cx| {
                        let val = ((200.0 + frac * 1800.0) / 50.0).round() as u32 * 50;
                        st.update(cx, |s, cx| {
                            s.update_shader_settings(
                                false,
                                |c| c.transition_duration_ms = val.clamp(200, 2000),
                                cx,
                            )
                        });
                    })
                },
            ))
            .into_any_element(),
        SettingsTab::Audio => div()
            .flex()
            .flex_col()
            .gap(s(12.0, scale))
            .child(settings_toggle_row(
                "shader-audio-tab-toggle",
                "Audio reactive",
                "Pulse the shader background in time with the music.",
                shader.audio_reactive,
                scale,
                {
                    let st = state_entity.clone();
                    move |cx| {
                        st.update(cx, |s, cx| {
                            s.update_shader_settings(false, |c| c.audio_reactive = !c.audio_reactive, cx)
                        });
                    }
                },
            ))
            .child(
                div()
                    .w_full()
                    .p(s(10.0, scale))
                    .rounded(s(10.0, scale))
                    .bg(theme::glass_surface())
                    .border_1()
                    .border_color(theme::glass_border())
                    .flex()
                    .flex_col()
                    .gap(s(6.0, scale))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(s(11.0, scale))
                                    .text_color(theme::text_secondary())
                                    .child(format!("Live signal: {:.2}", audio_level)),
                            )
                            .child(
                                div()
                                    .px(s(8.0, scale))
                                    .py(s(2.0, scale))
                                    .rounded(s(8.0, scale))
                                    .bg(if beat_pulse > 0.12 {
                                        theme::accent_seeker()
                                    } else {
                                        theme::scroll_track()
                                    })
                                    .text_size(s(10.0, scale))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::text_primary())
                                    .child(if beat_pulse > 0.12 { "BEAT" } else { "IDLE" }),
                            ),
                    )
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
                                    .h_full()
                                    .w(relative(audio_level.clamp(0.0, 1.0)))
                                    .bg(theme::accent_seeker()),
                            ),
                    ),
            )
            .child(settings_slider_row(
                "slider-beat-thresh",
                "Beat threshold",
                format!("{:.3}", shader.beat_threshold),
                (shader.beat_threshold - 0.10) / 0.90,
                slider_drag,
                scale,
                {
                    let st = state_entity.clone();
                    Rc::new(move |frac, cx| {
                        let val = 0.10 + frac * 0.90;
                        st.update(cx, |s, cx| {
                            s.update_shader_settings(false, |c| c.beat_threshold = val, cx)
                        });
                    })
                },
            ))
            .child(settings_slider_row(
                "slider-speed-mult",
                "Speed multiplier",
                format!("{:.1}x", shader.speed_multiplier),
                (shader.speed_multiplier - 1.0) / 7.0,
                slider_drag,
                scale,
                {
                    let st = state_entity.clone();
                    Rc::new(move |frac, cx| {
                        let val = 1.0 + frac * 7.0;
                        st.update(cx, |s, cx| {
                            s.update_shader_settings(false, |c| c.speed_multiplier = val, cx)
                        });
                    })
                },
            ))
            .child(settings_slider_row(
                "slider-scale-boost",
                "Scale boost",
                format!("{:.1}%", shader.scale_boost_pct),
                shader.scale_boost_pct / 10.0,
                slider_drag,
                scale,
                {
                    let st = state_entity.clone();
                    Rc::new(move |frac, cx| {
                        let val = frac * 10.0;
                        st.update(cx, |s, cx| {
                            s.update_shader_settings(false, |c| c.scale_boost_pct = val, cx)
                        });
                    })
                },
            ))
            .child(div().w_full().h(px(1.0)).bg(theme::glass_border()))
            .child(settings_toggle_row(
                "audio-crossfade-toggle",
                "Crossfade songs",
                "Smoothly blend the end of each song into the next track.",
                crossfade_enabled,
                scale,
                {
                    let st = state_entity.clone();
                    move |cx| {
                        st.update(cx, |s, cx| {
                            let next = !s.crossfade_enabled;
                            let intensity = s.crossfade_intensity;
                            s.set_crossfade(next, intensity, cx);
                        });
                    }
                },
            ))
            .when(crossfade_enabled, |col| {
                let secs = 1.0 + crossfade_intensity.clamp(0.10, 1.00) * 11.0;
                col.child(settings_slider_row(
                    "slider-crossfade-intensity",
                    "Crossfade intensity",
                    format!(
                        "{}% ({secs:.1}s)",
                        (crossfade_intensity * 100.0).round() as u32
                    ),
                    (crossfade_intensity - 0.10) / 0.90,
                    slider_drag,
                    scale,
                    {
                        let st = state_entity.clone();
                        Rc::new(move |frac, cx| {
                            let val = 0.10 + frac * 0.90;
                            st.update(cx, |s, cx| {
                                let enabled = s.crossfade_enabled;
                                s.set_crossfade(enabled, val, cx);
                            });
                        })
                    },
                ))
            })
            .into_any_element(),
        SettingsTab::Lyrics => render_settings_lyrics_tab(state_entity, lyrics_cfg, scale),
        SettingsTab::Display => div()
            .flex()
            .flex_col()
            .gap(s(12.0, scale))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(s(14.0, scale))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text_primary())
                            .child("UI Scale"),
                    )
                    .child(
                        div()
                            .text_size(s(12.0, scale))
                            .text_color(theme::text_secondary())
                            .child(format!("{}%", (scale * 100.0).round() as u32)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(s(6.0, scale))
                    .children(theme::UI_SCALE_PRESETS.iter().copied().map(|preset| {
                        let active = (scale - preset).abs() < 0.01;
                        let pct = (preset * 100.0).round() as u32;
                        let state_click = state_entity.clone();
                        settings_pill(
                            format!("settings-scale-{pct}"),
                            format!("{pct}%"),
                            active,
                            scale,
                            move |cx| {
                                state_click.update(cx, |s, cx| s.set_ui_scale(preset, cx));
                            },
                        )
                    })),
            )
            .child(
                div()
                    .text_size(s(12.0, scale))
                    .text_color(theme::text_muted())
                    .child("Applied live across navigation, cards, lyrics, and controls."),
            )
            .into_any_element(),
    };

    div()
        .id("settings-modal-backdrop")
        .absolute()
        .inset_0()
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            cx.stop_propagation();
            view_backdrop.update(cx, |this, cx| {
                this.settings_open = false;
                cx.notify();
            });
        })
        .child(
            div()
                .id("settings-modal-card")
                .occlude()
                .absolute()
                .top(px(base_top))
                .right(s(33.0, scale))
                .w(s(430.0, scale))
                .max_h(px(max_card_h))
                .p(s(18.0, scale))
                .rounded(s(14.0, scale))
                .bg(theme::popover_bg())
                .border_1()
                .border_color(theme::glass_rim_border())
                .shadow(vec![theme::glass_shadow(scale)])
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .flex()
                .flex_col()
                .gap(s(14.0, scale))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(s(18.0, scale))
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::text_primary())
                                .child("Shaders & Settings"),
                        )
                        .child(
                            div()
                                .id("settings-close-btn")
                                .px(s(11.0, scale))
                                .py(s(5.0, scale))
                                .rounded(s(14.0, scale))
                                .bg(theme::glass_surface())
                                .border_1()
                                .border_color(theme::glass_border())
                                .hover(|s_el| s_el.bg(theme::glass_surface_hover()))
                                .cursor_pointer()
                                .text_size(s(12.0, scale))
                                .text_color(theme::text_secondary())
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    view_close.update(cx, |this, cx| {
                                        this.settings_open = false;
                                        cx.notify();
                                    });
                                })
                                .child("Close"),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .p(s(10.0, scale))
                        .rounded(s(12.0, scale))
                        .bg(theme::glass_surface())
                        .border_1()
                        .border_color(theme::glass_border())
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(s(10.0, scale))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(s(10.0, scale))
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .flex_none()
                                        .size(s(38.0, scale))
                                        .rounded(s(8.0, scale))
                                        .bg(theme::active_pill())
                                        .overflow_hidden()
                                        .when_some(cover_image, |el, r| {
                                            el.child(img(r).size_full().object_fit(ObjectFit::Cover))
                                        }),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .child(
                                            div()
                                                .text_size(s(13.0, scale))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(theme::text_primary())
                                                .truncate()
                                                .child(
                                                    current_track
                                                        .as_ref()
                                                        .map(|t| t.title.clone())
                                                        .unwrap_or_else(|| {
                                                            "No track playing".to_string()
                                                        }),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_size(s(11.0, scale))
                                                .text_color(theme::text_secondary())
                                                .truncate()
                                                .child(
                                                    current_track
                                                        .as_ref()
                                                        .map(|t| t.artist.clone())
                                                        .unwrap_or_else(|| {
                                                            "Ambient background shader".to_string()
                                                        }),
                                                ),
                                        ),
                                ),
                        )
                        .child(settings_switch(
                            "shader-master-toggle",
                            shader.enabled,
                            scale,
                            {
                                let st = state_entity.clone();
                                move |cx| {
                                    st.update(cx, |s, cx| {
                                        s.update_shader_settings(
                                            false,
                                            |c| c.enabled = !c.enabled,
                                            cx,
                                        )
                                    });
                                }
                            },
                        )),
                )
                .child(
                    div()
                        .w_full()
                        .p(s(4.0, scale))
                        .rounded(s(10.0, scale))
                        .bg(theme::glass_surface())
                        .border_1()
                        .border_color(theme::glass_border())
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(s(4.0, scale))
                        .children(
                            [
                                (SettingsTab::General, "General"),
                                (SettingsTab::Look, "Look"),
                                (SettingsTab::Motion, "Motion"),
                                (SettingsTab::Audio, "Audio"),
                                (SettingsTab::Lyrics, "Lyrics"),
                                (SettingsTab::Display, "Display"),
                            ]
                            .into_iter()
                            .map(|(tab, label)| {
                                let active = active_tab == tab;
                                let vh = view_handle.clone();
                                div()
                                    .id(SharedString::from(format!("settings-tab-{label}")))
                                    .flex_1()
                                    .py(s(6.0, scale))
                                    .rounded(s(8.0, scale))
                                    .bg(if active {
                                        theme::active_pill()
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .hover(|el| el.bg(theme::glass_surface_hover()))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(s(11.0, scale))
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(if active {
                                        theme::text_primary()
                                    } else {
                                        theme::text_secondary()
                                    })
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                    .on_click(move |_, _, cx| {
                                        cx.stop_propagation();
                                        vh.update(cx, |this, cx| {
                                            this.settings_tab = tab;
                                            cx.notify();
                                        });
                                    })
                                    .child(label)
                            }),
                        ),
                )
                .child(
                    div()
                        .id("settings-tab-scroll")
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_y_scroll()
                        .on_scroll_wheel(|_, window, _| {
                            window.refresh();
                        })
                        .child(tab_body),
                )
                .child(
                    div()
                        .w_full()
                        .pt(s(10.0, scale))
                        .border_t_1()
                        .border_color(theme::glass_border())
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(s(8.0, scale))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap(s(6.0, scale))
                                .child(settings_pill("settings-import", "Import", false, scale, {
                                    let st = state_entity.clone();
                                    move |cx| {
                                        let text = cx
                                            .read_from_clipboard()
                                            .and_then(|item| item.text())
                                            .unwrap_or_default();
                                        st.update(cx, |s, cx| {
                                            s.import_preferences_json(&text, cx);
                                        });
                                    }
                                }))
                                .child(settings_pill("settings-export", "Export", false, scale, {
                                    let st = state_entity.clone();
                                    move |cx| {
                                        let json = st.read(cx).export_preferences_json();
                                        cx.write_to_clipboard(ClipboardItem::new_string(json));
                                        st.update(cx, |s, cx| {
                                            s.show_toast("Exported settings JSON to clipboard", cx);
                                        });
                                    }
                                })),
                        )
                        .child(settings_pill("settings-reset", "Reset", false, scale, {
                            let st = state_entity.clone();
                            move |cx| {
                                st.update(cx, |s, cx| s.reset_shader_settings(cx));
                            }
                        })),
                )
                .with_animation(
                    SharedString::from(format!("settings-card-slide-{anim_gen}")),
                    Animation::new(Duration::from_millis(200)).with_easing(ease_out_quint()),
                    move |el, delta| el.top(px(base_top - 12.0 * (1.0 - delta))).opacity(delta),
                ),
        )
        .into_any_element()
}

fn render_settings_lyrics_tab(
    state_entity: &Entity<EchoState>,
    cfg: crate::models::LyricsSettings,
    scale: f32,
) -> AnyElement {
    let source_len = cfg.source_order.len();
    let langs = [
        ("en", "EN"),
        ("es", "ES"),
        ("ja", "JA"),
        ("ko", "KO"),
        ("fr", "FR"),
        ("de", "DE"),
        ("pt", "PT"),
        ("tl", "TL"),
    ];

    div()
        .flex()
        .flex_col()
        .gap(s(12.0, scale))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(s(14.0, scale))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_primary())
                        .child("Better Lyrics"),
                )
                .child(settings_pill(
                    "lyrics-refresh-now",
                    "Refresh lyrics",
                    false,
                    scale,
                    {
                        let st = state_entity.clone();
                        move |cx| st.update(cx, |s, cx| s.retry_lyrics(cx))
                    },
                )),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(s(6.0, scale))
                .child(
                    div()
                        .text_size(s(12.0, scale))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_secondary())
                        .child("Featured themes"),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(s(6.0, scale))
                        .children(LyricsTheme::all().into_iter().map(|t| {
                            let active = cfg.theme == t;
                            let st = state_entity.clone();
                            div()
                                .id(SharedString::from(format!(
                                    "lyrics-theme-{}",
                                    t.display_name()
                                )))
                                .w(s(182.0, scale))
                                .px(s(10.0, scale))
                                .py(s(8.0, scale))
                                .rounded(s(10.0, scale))
                                .bg(if active {
                                    theme::active_pill()
                                } else {
                                    theme::glass_surface()
                                })
                                .border_1()
                                .border_color(if active {
                                    theme::focus_ring()
                                } else {
                                    theme::glass_border()
                                })
                                .hover(|el| el.bg(theme::glass_surface_hover()))
                                .cursor_pointer()
                                .flex()
                                .flex_col()
                                .gap(s(2.0, scale))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    st.update(cx, |s, cx| s.apply_lyrics_theme(t, cx));
                                })
                                .child(
                                    div()
                                        .text_size(s(12.0, scale))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::text_primary())
                                        .truncate()
                                        .child(t.display_name()),
                                )
                                .child(
                                    div()
                                        .text_size(s(10.0, scale))
                                        .text_color(theme::text_muted())
                                        .truncate()
                                        .child(t.author()),
                                )
                        })),
                ),
        )
        .child(div().w_full().h(px(1.0)).bg(theme::glass_border()))
        .child(settings_toggle_row(
            "lyrics-stylized-anim",
            "Show stylized animations",
            "Smooth karaoke sweep, line fade, and scale transitions.",
            cfg.stylized_animations,
            scale,
            {
                let st = state_entity.clone();
                move |cx| {
                    st.update(cx, |s, cx| {
                        s.update_lyrics_settings(
                            |c| c.stylized_animations = !c.stylized_animations,
                            cx,
                        )
                    });
                }
            },
        ))
        .child(settings_toggle_row(
            "lyrics-glow-toggle",
            "Glow effect",
            "Soft luminous bloom behind sung lyric words.",
            cfg.glow,
            scale,
            {
                let st = state_entity.clone();
                move |cx| {
                    st.update(cx, |s, cx| {
                        s.update_lyrics_settings(|c| c.glow = !c.glow, cx)
                    });
                }
            },
        ))
        .child(settings_toggle_row(
            "lyrics-letter-wave",
            "Letter wave",
            "Subtle low-amplitude wave gliding across active sung words.",
            cfg.letter_wave,
            scale,
            {
                let st = state_entity.clone();
                move |cx| {
                    st.update(cx, |s, cx| {
                        s.update_lyrics_settings(|c| c.letter_wave = !c.letter_wave, cx)
                    });
                }
            },
        ))
        .child(settings_toggle_row(
            "lyrics-autoscroll-unsynced",
            "Auto-scroll unsynced lyrics",
            "Gently advance plain lyrics across the track duration.",
            cfg.auto_scroll_unsynced,
            scale,
            {
                let st = state_entity.clone();
                move |cx| {
                    st.update(cx, |s, cx| {
                        s.update_lyrics_settings(
                            |c| c.auto_scroll_unsynced = !c.auto_scroll_unsynced,
                            cx,
                        )
                    });
                }
            },
        ))
        .child(div().w_full().h(px(1.0)).bg(theme::glass_border()))
        .child(settings_toggle_row(
            "lyrics-translate-toggle",
            "Translate song lyrics",
            "Show translated lines below original lyrics.",
            cfg.translate_lyrics,
            scale,
            {
                let st = state_entity.clone();
                move |cx| {
                    st.update(cx, |s, cx| {
                        s.update_lyrics_settings(
                            |c| c.translate_lyrics = !c.translate_lyrics,
                            cx,
                        )
                    });
                }
            },
        ))
        .when(cfg.translate_lyrics, |col| {
            col.child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(s(6.0, scale))
                    .children(langs.into_iter().map(|(code, label)| {
                        let st = state_entity.clone();
                        settings_pill(
                            format!("lyrics-lang-{code}"),
                            label,
                            cfg.translation_lang == code,
                            scale,
                            move |cx| {
                                st.update(cx, |s, cx| {
                                    s.update_lyrics_settings(
                                        |c| c.translation_lang = code.to_string(),
                                        cx,
                                    )
                                });
                            },
                        )
                    })),
            )
        })
        .child(settings_toggle_row(
            "lyrics-romanize-toggle",
            "Romanize lyrics",
            "Display phonetic romanization under non-Latin lyrics.",
            cfg.romanize_lyrics,
            scale,
            {
                let st = state_entity.clone();
                move |cx| {
                    st.update(cx, |s, cx| {
                        s.update_lyrics_settings(|c| c.romanize_lyrics = !c.romanize_lyrics, cx)
                    });
                }
            },
        ))
        .child(div().w_full().h(px(1.0)).bg(theme::glass_border()))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(s(13.0, scale))
                                        .text_color(theme::text_secondary())
                                        .child("Alignment"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .gap(s(6.0, scale))
                                        .child(settings_pill(
                                            "lyrics-align-left",
                                            "Left",
                                            cfg.align == LyricsAlign::Left,
                                            scale,
                                            {
                                                let st = state_entity.clone();
                                                move |cx| {
                                                    st.update(cx, |s, cx| {
                                                        s.update_lyrics_settings(
                                                            |c| c.align = LyricsAlign::Left,
                                                            cx,
                                                        )
                                                    });
                                                }
                                            },
                                        ))
                                        .child(settings_pill(
                                            "lyrics-align-center",
                                            "Center",
                                            cfg.align == LyricsAlign::Center,
                                            scale,
                                            {
                                                let st = state_entity.clone();
                                                move |cx| {
                                                    st.update(cx, |s, cx| {
                                                        s.update_lyrics_settings(
                                                            |c| c.align = LyricsAlign::Center,
                                                            cx,
                                                        )
                                                    });
                                                }
                                            },
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(s(13.0, scale))
                                        .text_color(theme::text_secondary())
                                        .child("Text Size"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .gap(s(6.0, scale))
                                        .children(
                                            [
                                                ("S", 24.0f32),
                                                ("M", 32.0f32),
                                                ("L", 40.0f32),
                                                ("XL", 48.0f32),
                                            ]
                                            .into_iter()
                                            .map(|(label, size)| {
                                                let st = state_entity.clone();
                                                settings_pill(
                                                    format!("lyrics-size-{label}"),
                                                    label,
                                                    (cfg.font_size - size).abs() < 1.0,
                                                    scale,
                                                    move |cx| {
                                                        st.update(cx, |s, cx| {
                                                            s.update_lyrics_settings(
                                                                |c| c.font_size = size,
                                                                cx,
                                                            )
                                                        });
                                                    },
                                                )
                                            }),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(s(13.0, scale))
                                        .text_color(theme::text_secondary())
                                        .child("Line Spacing"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .gap(s(6.0, scale))
                                        .children(
                                            [
                                                ("Tight", 14.0f32),
                                                ("Normal", 24.0f32),
                                                ("Relaxed", 34.0f32),
                                            ]
                                            .into_iter()
                                            .map(|(label, gap)| {
                                                let st = state_entity.clone();
                                                settings_pill(
                                                    format!("lyrics-gap-{label}"),
                                                    label,
                                                    (cfg.line_gap - gap).abs() < 1.0,
                                                    scale,
                                                    move |cx| {
                                                        st.update(cx, |s, cx| {
                                                            s.update_lyrics_settings(
                                                                |c| c.line_gap = gap,
                                                                cx,
                                                            )
                                                        });
                                                    },
                                                )
                                            }),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(s(13.0, scale))
                                        .text_color(theme::text_secondary())
                                        .child("Word-by-Word Highlight"),
                                )
                                .child(settings_pill(
                                    "lyrics-word-sync",
                                    if cfg.word_sync { "On" } else { "Off" },
                                    cfg.word_sync,
                                    scale,
                                    {
                                        let st = state_entity.clone();
                                        move |cx| {
                                            st.update(cx, |s, cx| {
                                                s.update_lyrics_settings(
                                                    |c| c.word_sync = !c.word_sync,
                                                    cx,
                                                )
                                            });
                                        }
                                    },
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(s(13.0, scale))
                                        .text_color(theme::text_secondary())
                                        .child("Focus Fade"),
                                )
                                .child(settings_pill(
                                    "lyrics-focus-fade",
                                    if cfg.focus_fade { "On" } else { "Off" },
                                    cfg.focus_fade,
                                    scale,
                                    {
                                        let st = state_entity.clone();
                                        move |cx| {
                                            st.update(cx, |s, cx| {
                                                s.update_lyrics_settings(
                                                    |c| c.focus_fade = !c.focus_fade,
                                                    cx,
                                                )
                                            });
                                        }
                                    },
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(s(13.0, scale))
                                        .text_color(theme::text_secondary())
                                        .child("Background Vocals"),
                                )
                                .child(settings_pill(
                                    "lyrics-bg-vocals",
                                    if cfg.show_background_vocals {
                                        "On"
                                    } else {
                                        "Off"
                                    },
                                    cfg.show_background_vocals,
                                    scale,
                                    {
                                        let st = state_entity.clone();
                                        move |cx| {
                                            st.update(cx, |s, cx| {
                                                s.update_lyrics_settings(
                                                    |c| {
                                                        c.show_background_vocals =
                                                            !c.show_background_vocals
                                                    },
                                                    cx,
                                                )
                                            });
                                        }
                                    },
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(s(13.0, scale))
                                        .text_color(theme::text_secondary())
                                        .child("Timing Offset"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap(s(6.0, scale))
                                        .child(settings_pill(
                                            "lyrics-offset-minus",
                                            "-0.25s",
                                            false,
                                            scale,
                                            {
                                                let st = state_entity.clone();
                                                move |cx| {
                                                    st.update(cx, |s, cx| {
                                                        s.update_lyrics_settings(
                                                            |c| {
                                                                c.offset_ms =
                                                                    (c.offset_ms - 250)
                                                                        .max(-2000)
                                                            },
                                                            cx,
                                                        )
                                                    });
                                                }
                                            },
                                        ))
                                        .child(
                                            div()
                                                .min_w(s(54.0, scale))
                                                .text_center()
                                                .text_size(s(12.0, scale))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(theme::text_primary())
                                                .child(format!(
                                                    "{:+.2}s",
                                                    cfg.offset_ms as f32 / 1000.0
                                                )),
                                        )
                                        .child(settings_pill(
                                            "lyrics-offset-plus",
                                            "+0.25s",
                                            false,
                                            scale,
                                            {
                                                let st = state_entity.clone();
                                                move |cx| {
                                                    st.update(cx, |s, cx| {
                                                        s.update_lyrics_settings(
                                                            |c| {
                                                                c.offset_ms =
                                                                    (c.offset_ms + 250)
                                                                        .min(2000)
                                                            },
                                                            cx,
                                                        )
                                                    });
                                                }
                                            },
                                        ))
                                        .when(cfg.offset_ms != 0, |row| {
                                            let st = state_entity.clone();
                                            row.child(settings_pill(
                                                "lyrics-offset-reset",
                                                "0s",
                                                false,
                                                scale,
                                                move |cx| {
                                                    st.update(cx, |s, cx| {
                                                        s.update_lyrics_settings(
                                                            |c| c.offset_ms = 0,
                                                            cx,
                                                        )
                                                    });
                                                },
                                            ))
                                        }),
                                ),
                        )
        .child(div().w_full().h(px(1.0)).bg(theme::glass_border()))
        .child(
            div()
                .text_size(s(13.0, scale))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text_primary())
                .child("Lyric source preference"),
        )
        .children(cfg.source_order.iter().enumerate().map(|(idx, pref)| {
            let src = pref.source;
            let enabled = pref.enabled;
            let st_toggle = state_entity.clone();
            let st_up = state_entity.clone();
            let st_down = state_entity.clone();

            div()
                .id(SharedString::from(format!("lyrics-src-row-{idx}")))
                .w_full()
                .px(s(10.0, scale))
                .py(s(8.0, scale))
                .rounded(s(10.0, scale))
                .bg(theme::glass_surface())
                .border_1()
                .border_color(theme::glass_border())
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(s(8.0, scale))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(s(8.0, scale))
                        .child(settings_switch(
                            match src {
                                crate::models::LyricsSource::BetterLyricsUnison => "src-en-unison",
                                crate::models::LyricsSource::BetterLyricsApi => "src-en-api",
                                crate::models::LyricsSource::Lrclib => "src-en-lrclib",
                            },
                            enabled,
                            scale,
                            move |cx| {
                                st_toggle.update(cx, |s, cx| {
                                    s.update_lyrics_settings(
                                        |c| {
                                            if let Some(item) = c.source_order.get_mut(idx) {
                                                item.enabled = !item.enabled;
                                            }
                                        },
                                        cx,
                                    )
                                });
                            },
                        ))
                        .child(
                            div()
                                .text_size(s(12.0, scale))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_primary())
                                .truncate()
                                .child(src.display_name()),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(s(4.0, scale))
                        .child(
                            div()
                                .px(s(6.0, scale))
                                .py(s(2.0, scale))
                                .rounded(s(6.0, scale))
                                .bg(theme::active_pill())
                                .text_size(s(10.0, scale))
                                .text_color(theme::text_secondary())
                                .child(src.kind_badge()),
                        )
                        .when(idx > 0, |row| {
                            row.child(settings_pill(
                                format!("src-up-{idx}"),
                                "Up",
                                false,
                                scale,
                                move |cx| {
                                    st_up.update(cx, |s, cx| {
                                        s.update_lyrics_settings(
                                            |c| {
                                                if idx > 0 && idx < c.source_order.len() {
                                                    c.source_order.swap(idx, idx - 1);
                                                }
                                            },
                                            cx,
                                        )
                                    });
                                },
                            ))
                        })
                        .when(idx + 1 < source_len, |row| {
                            row.child(settings_pill(
                                format!("src-down-{idx}"),
                                "Dn",
                                false,
                                scale,
                                move |cx| {
                                    st_down.update(cx, |s, cx| {
                                        s.update_lyrics_settings(
                                            |c| {
                                                if idx + 1 < c.source_order.len() {
                                                    c.source_order.swap(idx, idx + 1);
                                                }
                                            },
                                            cx,
                                        )
                                    });
                                },
                            ))
                        }),
                )
        }))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::summarize_error;

    #[test]
    fn summarize_error_maps_messages() {
        assert_eq!(
            summarize_error("audio decode error: An IO error occurred while reading the stream."),
            "Playback interrupted. Check your connection and try again."
        );
        assert_eq!(
            summarize_error("lyrics request failed: HTTP 502"),
            "Playback interrupted. Check your connection and try again."
        );
        assert_eq!(
            summarize_error("lyric parse failure"),
            "Could not load lyrics right now."
        );
        assert_eq!(
            summarize_error("unexpected state"),
            "Playback error occurred. Try again or inspect details."
        );
    }
}
