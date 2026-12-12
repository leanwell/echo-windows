use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Animation, AnimationExt as _, AnyElement, App, AppContext as _, Bounds, ClipboardItem, Context,
    Corners, Entity, FocusHandle, Focusable, FontWeight, Hsla, ImageSource, InteractiveElement,
    IntoElement, MouseButton, ObjectFit, ParentElement, Pixels, Point, Render, RenderImage,
    Resource, ScrollHandle, SharedString, Stateful, StatefulInteractiveElement, Styled,
    StyledImage as _, Subscription, Task, Window, canvas, div, ease_out_quint, hsla, img,
    linear_color_stop, linear_gradient, point, px, relative, rgba, svg,
};

use crate::actions::{
    CloseOverlay, FocusSearch, NextTrack, PrevTrack, SeekBackward, SeekForward, ToggleExpanded,
    ToggleGameMode, ToggleMute, TogglePlayPause, VolumeDown, VolumeUp,
};
use crate::models::{
    AmbientPalette, EQ_BAND_LABELS, EqPreset, EqSettings, ExpandedTab, KaraokeDspFallback,
    KaraokeMethod, KaraokeRuntimeStatus, KaraokeSettings, LoadState, LyricsAlign, LyricsTheme,
    MotionSettings, PlaylistModalRequest, Route, SettingsTab, ShaderSettings, Track,
};
use crate::state::{EchoState, TOAST_DURATION_MS};
use crate::ui::carousel::{
    CardHoverState, ContextMenuItem, ContextMenuRequest, HoverCardFn, OpenContextMenuFn,
    append_playlist_menu_items,
};
use crate::ui::dashboard::{DashboardScrollHandles, render_dashboard};
use crate::ui::expanded::{ExpandedScrollHandles, render_expanded};
use crate::ui::game_mode::{GameModeTab, render_game_mode};
use crate::ui::motion::{self, MotionProfile};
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

pub struct PlaylistModalState {
    pub editing_id: Option<String>,
    pub initial_track: Option<Track>,
    pub name_input: Entity<SearchInput>,
    pub cover_url: Option<String>,
}

pub struct EchoApp {
    pub state: Entity<EchoState>,
    pub search_input: Entity<SearchInput>,
    pub lyrics_title_input: Entity<SearchInput>,
    pub lyrics_artist_input: Entity<SearchInput>,
    pub ytm_search_input: Entity<SearchInput>,
    pub focus_handle: FocusHandle,
    pub dashboard_scrolls: DashboardScrollHandles,
    pub expanded_scrolls: ExpandedScrollHandles,
    pub playback_bar: PlaybackBarState,
    pub game_mode_tab: GameModeTab,
    pub game_mode_scroll: ScrollHandle,
    pub game_mode_seeker_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub card_hover: CardHoverState,
    pub copied_error: Option<String>,
    pub error_details_open: bool,
    pub last_error_banner: Option<String>,
    pub settings_open: bool,
    pub settings_tab: SettingsTab,
    pub playlist_modal: Option<PlaylistModalState>,
    pub slider_drag: SliderDragState,
    pub live_search_dismissed: bool,
    pub active_menu: Option<ActiveContextMenu>,
    closing_menu: Option<ActiveContextMenu>,
    last_expanded_tab: Option<ExpandedTab>,
    exp_prev_tab: ExpandedTab,
    last_dash_route: Route,
    volume_tip_seq: u64,
    _volume_tip_task: Option<Task<()>>,
    volume_hide_seq: u64,
    _volume_hide_task: Option<Task<()>>,
    last_toast: Option<String>,
    closing_toast: Option<String>,
    toast_anim_gen: u64,
    last_os_fullscreen: bool,
    fullscreen_cursor_hidden: bool,
    fullscreen_cursor_seq: u64,
    _fullscreen_cursor_task: Option<Task<()>>,
    last_lyrics_prefill_track_id: Option<String>,
    marquee_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EchoApp {
    fn schedule_fullscreen_cursor_hide(&mut self, cx: &mut Context<Self>) {
        self.fullscreen_cursor_seq = self.fullscreen_cursor_seq.wrapping_add(1);
        let seq = self.fullscreen_cursor_seq;
        let view_weak = cx.entity().downgrade();
        self._fullscreen_cursor_task = Some(cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(2500))
                .await;
            let _ = view_weak.update(cx, |this, cx| {
                if this.fullscreen_cursor_seq == seq && this.last_os_fullscreen {
                    this.fullscreen_cursor_hidden = true;
                    cx.notify();
                }
            });
        }));
    }

    fn on_fullscreen_mouse_activity(&mut self, cx: &mut Context<Self>) {
        if !self.last_os_fullscreen {
            return;
        }
        if self.fullscreen_cursor_hidden {
            self.fullscreen_cursor_hidden = false;
            cx.notify();
        }
        self.schedule_fullscreen_cursor_hide(cx);
    }

    fn set_settings_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.settings_open != open {
            self.settings_open = open;
            if open && self.settings_tab == SettingsTab::General {
                self.state.update(cx, |s, cx| s.refresh_temp_storage_stats(cx));
            }
            cx.notify();
        }
    }

    fn close_menu(&mut self, cx: &mut Context<Self>) {
        if let Some(menu) = self.active_menu.take() {
            self.closing_menu = Some(menu);
            cx.notify();
        }
    }

    fn submit_playlist_modal(&mut self, cx: &mut Context<Self>) {
        let Some(modal) = self.playlist_modal.take() else {
            return;
        };
        let name = modal.name_input.read(cx).value.clone();
        let cover_url = modal.cover_url;
        if let Some(id) = modal.editing_id {
            self.state.update(cx, |s, cx| {
                s.update_custom_playlist(&id, name, cover_url, cx);
            });
        } else {
            self.state.update(cx, |s, cx| {
                s.create_custom_playlist(name, cover_url, modal.initial_track, cx);
            });
        }
        cx.notify();
    }

    fn pick_playlist_cover(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select Playlist Cover".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(path) = paths.into_iter().next()
            {
                let path_str = path.to_string_lossy().into_owned();
                let _ = this.update(cx, |app, cx| {
                    if let Some(modal) = app.playlist_modal.as_mut() {
                        modal.cover_url = Some(path_str.clone());
                    }
                    app.state.update(cx, |s, cx| s.ensure_image(&path_str, 320, cx));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn toggle_volume_popover(&mut self, cx: &mut Context<Self>) {
        self.volume_hide_seq = self.volume_hide_seq.wrapping_add(1);
        self._volume_hide_task = None;
        self.playback_bar.volume_popover_open = !self.playback_bar.volume_popover_open;
        cx.notify();
    }

    fn handle_volume_hover_change(&mut self, active: bool, cx: &mut Context<Self>) {
        self.volume_hide_seq = self.volume_hide_seq.wrapping_add(1);
        let any_active = active
            || self.playback_bar.volume_btn_hovered.get()
            || self.playback_bar.volume_slider_hovered.get()
            || self.playback_bar.volume_dragging.get()
            || self.playback_bar.volume_btn_focused.get();
        if any_active {
            self._volume_hide_task = None;
            if !self.playback_bar.volume_popover_open {
                self.playback_bar.volume_popover_open = true;
                cx.notify();
            }
            return;
        }
        let seq = self.volume_hide_seq;
        let view_weak = cx.entity().downgrade();
        self._volume_hide_task = Some(cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(450))
                .await;
            let _ = view_weak.update(cx, |this, cx| {
                let still_inactive = this.volume_hide_seq == seq
                    && !this.playback_bar.volume_btn_hovered.get()
                    && !this.playback_bar.volume_slider_hovered.get()
                    && !this.playback_bar.volume_dragging.get()
                    && !this.playback_bar.volume_btn_focused.get();
                if still_inactive && this.playback_bar.volume_popover_open {
                    this.playback_bar.volume_popover_open = false;
                    cx.notify();
                }
            });
        }));
    }

    fn trigger_volume_tip(&mut self, cx: &mut Context<Self>) {
        let was_visible = self.playback_bar.volume_tip_visible.get();
        let was_fading = self.playback_bar.volume_tip_fading.get();
        self.playback_bar.volume_tip_visible.set(true);
        self.playback_bar.volume_tip_fading.set(false);
        if !was_visible || was_fading {
            let next_gen = self.playback_bar.volume_tip_anim_gen.get().wrapping_add(1);
            self.playback_bar.volume_tip_anim_gen.set(next_gen);
        }
        self.volume_tip_seq = self.volume_tip_seq.wrapping_add(1);
        let seq = self.volume_tip_seq;
        let view_weak = cx.entity().downgrade();
        self._volume_tip_task = Some(cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(950))
                .await;
            let should_fade = view_weak
                .update(cx, |this, cx| {
                    if this.volume_tip_seq == seq && !this.playback_bar.volume_dragging.get() {
                        this.playback_bar.volume_tip_fading.set(true);
                        let next_gen = this.playback_bar.volume_tip_anim_gen.get().wrapping_add(1);
                        this.playback_bar.volume_tip_anim_gen.set(next_gen);
                        cx.notify();
                        true
                    } else {
                        false
                    }
                })
                .unwrap_or(false);
            if !should_fade {
                return;
            }
            cx.background_executor()
                .timer(Duration::from_millis(240))
                .await;
            let _ = view_weak.update(cx, |this, cx| {
                if this.volume_tip_seq == seq && !this.playback_bar.volume_dragging.get() {
                    this.playback_bar.volume_tip_visible.set(false);
                    this.playback_bar.volume_tip_fading.set(false);
                    cx.notify();
                }
            });
        }));
    }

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

            let view_click = view_weak.clone();
            input.on_click = Some(Rc::new(move |_, cx| {
                let _ = view_click.update(cx, |this, cx| {
                    this.live_search_dismissed = false;
                    this.active_menu = None;
                    cx.notify();
                });
            }));

            input
        });

        let lyrics_title_input = cx.new(|cx| {
            let mut input = SearchInput::new(cx);
            input.placeholder = "Song title...".into();
            input.ui_scale = initial_scale;
            input.compact = true;
            input
        });
        let lyrics_artist_input = cx.new(|cx| {
            let mut input = SearchInput::new(cx);
            input.placeholder = "Artist...".into();
            input.ui_scale = initial_scale;
            input.compact = true;
            input
        });
        let ytm_search_input = cx.new(|cx| {
            let mut input = SearchInput::new(cx);
            input.placeholder = "Search instrumental (e.g. low key, piano)...".into();
            input.ui_scale = initial_scale;
            input.compact = true;
            let state_ytm_submit = state.clone();
            input.on_submit = Some(Rc::new(move |query, _, cx| {
                let q = query.trim().to_string();
                state_ytm_submit.update(cx, |s, cx| {
                    s.browse_ytm_instrumentals(Some(q), cx);
                });
            }));
            input
        });

        let mut expanded_scrolls = ExpandedScrollHandles::new();
        expanded_scrolls.lyrics_title_input = Some(lyrics_title_input.clone());
        expanded_scrolls.lyrics_artist_input = Some(lyrics_artist_input.clone());
        expanded_scrolls.ytm_search_input = Some(ytm_search_input.clone());
        let view_karaoke_settings = view_weak.clone();
        expanded_scrolls.on_open_karaoke_settings = Some(Rc::new(move |cx| {
            let _ = view_karaoke_settings.update(cx, |this, cx| {
                this.settings_tab = SettingsTab::Karaoke;
                this.settings_open = true;
                cx.notify();
            });
        }));

        let native_hwnd = match raw_window_handle::HasWindowHandle::window_handle(window) {
            Ok(handle) => match handle.as_raw() {
                raw_window_handle::RawWindowHandle::Win32(win32) => win32.hwnd.get(),
                _ => 0,
            },
            Err(_) => 0,
        };
        state.update(cx, |s, _| {
            s.attach_native_window(native_hwnd);
        });

        let state_obs = state.clone();
        let sub_state = cx.observe(&state, |_, _, cx| cx.notify());
        let sub_window = cx.observe_window_activation(window, move |_, window, cx| {
            let active = window.is_window_active();
            let minimized = !crate::state::is_hwnd_visible_and_not_minimized(native_hwnd);
            state_obs.update(cx, |s, cx| {
                s.set_window_focused(active, cx);
                s.set_window_minimized(minimized, cx);
            });
        });
        let state_bounds = state.clone();
        let sub_bounds = cx.observe_window_bounds(window, move |_, _, cx| {
            let minimized = !crate::state::is_hwnd_visible_and_not_minimized(native_hwnd);
            state_bounds.update(cx, |s, cx| {
                s.set_window_minimized(minimized, cx);
            });
        });

        Self {
            state,
            search_input,
            lyrics_title_input,
            lyrics_artist_input,
            ytm_search_input,
            focus_handle,
            dashboard_scrolls: DashboardScrollHandles::new(),
            expanded_scrolls,
            playback_bar: PlaybackBarState::new(cx.focus_handle().tab_stop(true)),
            game_mode_tab: GameModeTab::Queue,
            game_mode_scroll: ScrollHandle::new(),
            game_mode_seeker_bounds: Rc::new(Cell::new(None)),
            card_hover: CardHoverState::default(),
            copied_error: None,
            error_details_open: false,
            last_error_banner: None,
            settings_open: false,
            settings_tab: SettingsTab::General,
            playlist_modal: None,
            slider_drag: SliderDragState::default(),
            live_search_dismissed: false,
            active_menu: None,
            closing_menu: None,
            last_expanded_tab: None,
            exp_prev_tab: ExpandedTab::UpNext,
            last_dash_route: Route::Home,
            volume_tip_seq: 0,
            _volume_tip_task: None,
            volume_hide_seq: 0,
            _volume_hide_task: None,
            last_toast: None,
            closing_toast: None,
            toast_anim_gen: 0,
            last_os_fullscreen: false,
            fullscreen_cursor_hidden: false,
            fullscreen_cursor_seq: 0,
            _fullscreen_cursor_task: None,
            last_lyrics_prefill_track_id: None,
            marquee_task: None,
            _subscriptions: vec![sub_state, sub_window, sub_bounds],
        }
    }
}

impl Drop for EchoApp {
    fn drop(&mut self) {
        set_fullscreen_keep_awake(false);
    }
}

#[cfg(windows)]
fn set_fullscreen_keep_awake(awake: bool) {
    use windows_sys::Win32::System::Power::{
        ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
    };
    let flags = if awake {
        ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED
    } else {
        ES_CONTINUOUS
    };
    unsafe {
        SetThreadExecutionState(flags);
    }
}

#[cfg(not(windows))]
fn set_fullscreen_keep_awake(_awake: bool) {}

impl Focusable for EchoApp {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EchoApp {
    fn attach_workspace_actions(
        &self,
        root: Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
        root.key_context("EchoWorkspace")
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
                if this.state.read(cx).game_mode {
                    this.game_mode_tab = GameModeTab::Search;
                    this.search_input.read(cx).focus(window);
                    cx.notify();
                    return;
                }
                this.live_search_dismissed = false;
                this.active_menu = None;
                this.state.update(cx, |s, cx| s.set_search_open(true, cx));
                this.search_input.read(cx).focus(window);
            }))
            .on_action(cx.listener(|this, _: &CloseOverlay, window, cx| {
                if this.state.read(cx).game_mode {
                    if this.error_details_open {
                        this.error_details_open = false;
                        cx.notify();
                        return;
                    }
                    this.focus_handle.focus(window);
                    return;
                }
                if this.active_menu.is_some() {
                    this.close_menu(cx);
                    return;
                }
                if this.error_details_open {
                    this.error_details_open = false;
                    cx.notify();
                    return;
                }
                if this.settings_open {
                    this.set_settings_open(false, cx);
                    return;
                }
                if this.playback_bar.volume_popover_open {
                    this.toggle_volume_popover(cx);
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
                if !this.state.read(cx).game_mode {
                    this.state.update(cx, |s, cx| s.toggle_expanded(cx));
                }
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
                let in_game_mode = this.state.read(cx).game_mode;
                this.state.update(cx, |s, cx| {
                    let next = (s.volume + 0.05).min(1.0);
                    s.set_volume(next, cx);
                });
                if !in_game_mode {
                    this.trigger_volume_tip(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &VolumeDown, _, cx| {
                let in_game_mode = this.state.read(cx).game_mode;
                this.state.update(cx, |s, cx| {
                    let next = (s.volume - 0.05).max(0.0);
                    s.set_volume(next, cx);
                });
                if !in_game_mode {
                    this.trigger_volume_tip(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleGameMode, window, cx| {
                this.state.update(cx, |s, cx| s.toggle_game_mode(cx));
                this.settings_open = false;
                this.active_menu = None;
                this.live_search_dismissed = true;
                this.focus_handle.focus(window);
                cx.notify();
            }))
    }
}

impl Render for EchoApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let to_drop = self.state.update(cx, |s, _| s.drain_ready_atlas_drops());
        for img in to_drop {
            let _ = window.drop_image(img);
        }
        if self
            .state
            .update(cx, |s, _| s.take_pending_working_set_trim())
        {
            crate::services::power::trim_working_set();
        }

        if self.state.read(cx).game_mode {
            self.marquee_task = None;
            if self.last_os_fullscreen {
                self.last_os_fullscreen = false;
                set_fullscreen_keep_awake(false);
                self.fullscreen_cursor_hidden = false;
                self.fullscreen_cursor_seq = self.fullscreen_cursor_seq.wrapping_add(1);
                self._fullscreen_cursor_task = None;
                if window.is_fullscreen() {
                    window.toggle_fullscreen();
                }
            }

            let (scale, error_banner, has_current_track) = {
                let s = self.state.read(cx);
                (s.ui_scale, s.error_banner.clone(), s.current_track().is_some())
            };
            if (self.search_input.read(cx).ui_scale - scale).abs() > 0.001 {
                self.search_input.update(cx, |input, _| {
                    input.ui_scale = scale;
                });
            }
            if error_banner != self.last_error_banner {
                self.last_error_banner = error_banner.clone();
                if error_banner.is_none() {
                    self.error_details_open = false;
                }
            }

            let view_handle = cx.entity().clone();
            let game_mode_view = render_game_mode(
                &self.state,
                self.game_mode_tab,
                &self.game_mode_scroll,
                &self.game_mode_seeker_bounds,
                &self.search_input,
                move |tab, cx| {
                    view_handle.update(cx, |this, cx| {
                        this.game_mode_tab = tab;
                        cx.notify();
                    });
                },
                cx,
            );

            let root = self
                .attach_workspace_actions(div().id("echo-game-mode-root"), cx)
                .size_full()
                .flex()
                .flex_col()
                .bg(rgba(0x000000FF))
                .font_family(theme::FONT_FAMILY)
                .text_color(rgba(0xFFFFFFFF))
                .when_some(error_banner, |col, msg| {
                    let summary = summarize_error(&msg);
                    let st_retry = self.state.clone();
                    let st_dismiss = self.state.clone();
                    col.child(
                        div()
                            .w_full()
                            .px(s(20.0, scale))
                            .py(s(8.0, scale))
                            .bg(rgba(0x14080AFF))
                            .border_b_1()
                            .border_color(rgba(0x55222AFF))
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(s(10.0, scale))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(s(12.5, scale))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgba(0xFFFFFFFF))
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
                                        row.child(
                                            div()
                                                .id("gm-retry-error")
                                                .px(s(8.0, scale))
                                                .py(s(4.0, scale))
                                                .rounded(s(4.0, scale))
                                                .bg(rgba(0x141414FF))
                                                .border_1()
                                                .border_color(rgba(0x242424FF))
                                                .cursor_pointer()
                                                .text_size(s(11.5, scale))
                                                .text_color(rgba(0xFFFFFFFF))
                                                .hover(|el| el.bg(rgba(0x1C1C1CFF)))
                                                .on_click(move |_, _, cx| {
                                                    st_retry.update(cx, |s, cx| {
                                                        s.retry_current_track(cx);
                                                    });
                                                })
                                                .child("Retry"),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id("gm-dismiss-error")
                                            .px(s(8.0, scale))
                                            .py(s(4.0, scale))
                                            .rounded(s(4.0, scale))
                                            .bg(rgba(0x141414FF))
                                            .border_1()
                                            .border_color(rgba(0x242424FF))
                                            .cursor_pointer()
                                            .text_size(s(11.5, scale))
                                            .text_color(rgba(0x9A9A9AFF))
                                            .hover(|el| el.bg(rgba(0x1C1C1CFF)))
                                            .on_click(move |_, _, cx| {
                                                st_dismiss.update(cx, |s, cx| {
                                                    s.dismiss_error(cx);
                                                });
                                            })
                                            .child("Dismiss"),
                                    ),
                            ),
                    )
                })
                .child(div().flex_1().min_h_0().w_full().child(game_mode_view));

            return root.into_any_element();
        }

        let (
            route,
            prev_dashboard,
            palette,
            angle_deg,
            blurred_frames,
            prev_blurred_frames,
            cover_luminance,
            beat_pulse,
            shader_cfg,
            motion_cfg,
            shader_transition_gen,
            ambient_timer_active,
            expanded_fullscreen,
            error_banner,
            toast_message,
            scale,
            search_open,
            live_query,
            search_history,
        ) = {
            let s = self.state.read(cx);
            (
                s.route.clone(),
                s.previous_dashboard_route.clone(),
                s.ambient_palette,
                s.ambient_angle_deg,
                s.active_cover_blurred_frames.clone(),
                s.prev_cover_blurred_frames.clone(),
                s.active_cover_luminance,
                s.beat_pulse,
                s.shader_settings,
                s.motion_settings,
                s.shader_transition_gen,
                s.ambient_timer_active(),
                s.expanded_fullscreen,
                s.error_banner.clone(),
                s.toast_message.clone(),
                s.ui_scale,
                s.search_open,
                s.live_search_query.clone(),
                s.search_history.clone(),
            )
        };

        let volume_btn_focused = self.playback_bar.volume_focus_handle.is_focused(window);
        if self.playback_bar.volume_btn_focused.replace(volume_btn_focused) != volume_btn_focused {
            self.handle_volume_hover_change(volume_btn_focused, cx);
        }

        motion::tick_frame(motion_cfg);

        if (self.search_input.read(cx).ui_scale - scale).abs() > 0.001 {
            self.search_input.update(cx, |input, _| {
                input.ui_scale = scale;
            });
        }
        if (self.lyrics_title_input.read(cx).ui_scale - scale).abs() > 0.001 {
            self.lyrics_title_input.update(cx, |input, _| {
                input.ui_scale = scale;
            });
        }
        if (self.lyrics_artist_input.read(cx).ui_scale - scale).abs() > 0.001 {
            self.lyrics_artist_input.update(cx, |input, _| {
                input.ui_scale = scale;
            });
        }
        if (self.ytm_search_input.read(cx).ui_scale - scale).abs() > 0.001 {
            self.ytm_search_input.update(cx, |input, _| {
                input.ui_scale = scale;
            });
        }

        let current_track_prefill = self
            .state
            .read(cx)
            .current_track()
            .map(|t| (t.id.clone(), t.title.clone(), t.artist.clone()));
        let current_track_id_opt = current_track_prefill.as_ref().map(|(id, _, _)| id.clone());
        if self.last_lyrics_prefill_track_id != current_track_id_opt {
            self.last_lyrics_prefill_track_id = current_track_id_opt;
            self.expanded_scrolls.lyrics_picker_open.set(false);
            self.expanded_scrolls.karaoke_popover_open.set(false);
            if let Some((_, raw_title, raw_artist)) = current_track_prefill {
                let clean_t = raw_title
                    .split('(')
                    .next()
                    .unwrap_or(&raw_title)
                    .split('[')
                    .next()
                    .unwrap_or(&raw_title)
                    .trim()
                    .to_string();
                let clean_a = raw_artist
                    .split(',')
                    .next()
                    .unwrap_or(&raw_artist)
                    .trim()
                    .to_string();
                self.lyrics_title_input
                    .update(cx, |input, cx| input.set_text(clean_t, cx));
                self.lyrics_artist_input
                    .update(cx, |input, cx| input.set_text(clean_a, cx));
            }
        }

        let any_marquee = self.playback_bar.marquee_needed.get()
            || (self.state.read(cx).expanded_fullscreen
                && self.expanded_scrolls.fs_marquee_needed.get());
        let window_minimized = self.state.read(cx).window_minimized;
        let want_marquee = any_marquee && !ambient_timer_active && !window_minimized;
        if want_marquee && self.marquee_task.is_none() {
            let view_weak = cx.entity().downgrade();
            self.marquee_task = Some(cx.spawn(async move |_, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(33))
                        .await;
                    let keep_going = view_weak
                        .update(cx, |this, cx| {
                            let st = this.state.read(cx);
                            let needed = this.playback_bar.marquee_needed.get()
                                || (st.expanded_fullscreen
                                    && this.expanded_scrolls.fs_marquee_needed.get());
                            let active =
                                needed && !st.ambient_timer_active() && !st.window_minimized;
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

        let nav_route = match &route {
            Route::Expanded(_) => &prev_dashboard,
            other => other,
        };
        if nav_route != &self.last_dash_route {
            self.last_dash_route = nav_route.clone();
            motion::trigger_from("dash-route-enter", 0.0, 1.0, MotionProfile::Route);
        }
        let route_t = motion::spring("dash-route-enter", 1.0, MotionProfile::Route).clamp(0.0, 1.0);

        let current_expanded = match route {
            Route::Expanded(tab) => Some(tab),
            _ => None,
        };
        let is_expanded = current_expanded.is_some();
        if let Some(tab) = current_expanded {
            if let Some(prev) = self.last_expanded_tab
                && prev != tab
            {
                self.exp_prev_tab = prev;
                motion::trigger_from("expanded-tab-enter", 0.0, 1.0, MotionProfile::Route);
            }
            self.last_expanded_tab = Some(tab);
        }

        let exp_t = motion::spring_initial(
            "expanded-sheet-open",
            0.0,
            if is_expanded { 1.0 } else { 0.0 },
            MotionProfile::Sheet,
        )
        .clamp(0.0, 1.0);
        let active_expanded_tab = if is_expanded || exp_t > 0.01 {
            current_expanded.or(self.last_expanded_tab)
        } else {
            None
        };

        let is_full_search = matches!(route, Route::Search);
        let in_fullscreen = is_expanded && expanded_fullscreen;
        if in_fullscreen != self.last_os_fullscreen {
            self.last_os_fullscreen = in_fullscreen;
            set_fullscreen_keep_awake(in_fullscreen);
            if in_fullscreen {
                self.fullscreen_cursor_hidden = false;
                self.schedule_fullscreen_cursor_hide(cx);
            } else {
                self.fullscreen_cursor_hidden = false;
                self.fullscreen_cursor_seq = self.fullscreen_cursor_seq.wrapping_add(1);
                self._fullscreen_cursor_task = None;
            }
            if window.is_fullscreen() != in_fullscreen {
                window.toggle_fullscreen();
            }
        }
        let (primary_c, secondary_c) = theme::palette_hsla(palette);
        let vp_size = window.viewport_size();
        let vp_w = f32::from(vp_size.width).max(360.0);
        let vp_h = f32::from(vp_size.height).max(400.0);
        let nav_h_px = if in_fullscreen {
            0.0
        } else {
            theme::top_nav_height_px(vp_h, scale)
        };
        let bar_h_px = if in_fullscreen {
            0.0
        } else {
            theme::playback_bar_height_px(vp_h, scale)
        };
        let sheet_travel_h = (vp_h - nav_h_px - bar_h_px).max(240.0);
        let browse_shader = shader_cfg.enabled
            && shader_cfg.show_on_browse_pages
            && (blurred_frames.is_some() || prev_blurred_frames.is_some());
        let bar_frosted_opacity = if browse_shader {
            0.0
        } else {
            (1.0 - exp_t).clamp(0.0, 1.0)
        };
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

        let view_handle = cx.entity().clone();
        let menu_handle = view_handle.clone();
        let open_menu_cb: OpenContextMenuFn = Rc::new(move |req, cx| {
            menu_handle.update(cx, |this, cx| {
                this.closing_menu = None;
                this.active_menu = Some(ActiveContextMenu::from(req));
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

        let show_dashboard = !is_expanded || exp_t < 0.99;
        let dashboard_view = if show_dashboard {
            render_dashboard(
                &self.state,
                &self.dashboard_scrolls,
                &self.card_hover,
                &hover_card_cb,
                open_menu_cb.clone(),
                window,
                cx,
            )
        } else {
            div().into_any_element()
        };
        let expanded_view = active_expanded_tab.map(|tab| {
            render_expanded(
                &self.state,
                tab,
                self.exp_prev_tab,
                &mut self.expanded_scrolls,
                open_menu_cb.clone(),
                expanded_notify_cb,
                window,
                cx,
            )
        });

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
        let volume_hover_handle = view_handle.clone();
        let volume_adjust_handle = view_handle.clone();
        let bar_notify_handle = view_handle.clone();
        let has_current_track = self.state.read(cx).current_track().is_some();
        let is_copied = error_banner
            .as_ref()
            .is_some_and(|msg| self.copied_error.as_ref() == Some(msg));

        let show_live_search = search_open
            && !self.live_search_dismissed
            && !in_fullscreen
            && !is_full_search
            && (live_query.chars().count() >= 2 || !search_history.is_empty());

        let live_search_t = motion::spring_initial(
            "live-search-open",
            0.0,
            if show_live_search { 1.0 } else { 0.0 },
            MotionProfile::Panel,
        )
        .clamp(0.0, 1.0);

        if toast_message != self.last_toast {
            if let Some(ref msg) = toast_message {
                self.toast_anim_gen = self.toast_anim_gen.wrapping_add(1);
                self.closing_toast = Some(msg.clone());
            } else if let Some(prev) = self.last_toast.take() {
                self.closing_toast = Some(prev);
            }
            self.last_toast = toast_message.clone();
        }
        let toast_t = motion::spring_initial(
            "toast-open",
            0.0,
            if toast_message.is_some() { 1.0 } else { 0.0 },
            MotionProfile::Panel,
        )
        .clamp(0.0, 1.0);
        if toast_message.is_none() && toast_t <= 0.01 {
            self.closing_toast = None;
        }

        let live_search_overlay = if show_live_search || live_search_t > 0.01 {
            Some(render_live_search_dropdown(
                &self.state,
                &self.focus_handle,
                &view_handle,
                live_search_t,
                palette,
                angle_deg,
                scale,
                vp_w,
                vp_h,
                open_menu_cb,
                cx,
            ))
        } else {
            None
        };

        let menu_t = motion::spring_initial(
            "context-menu-open",
            0.0,
            if self.active_menu.is_some() { 1.0 } else { 0.0 },
            MotionProfile::Panel,
        )
        .clamp(0.0, 1.0);
        if self.active_menu.is_none() && menu_t <= 0.01 {
            self.closing_menu = None;
        }
        let context_menu_overlay = self
            .active_menu
            .as_ref()
            .or_else(|| (menu_t > 0.01).then_some(self.closing_menu.as_ref()).flatten())
            .map(|menu| {
                render_context_menu_overlay(
                    menu,
                    &view_handle,
                    palette,
                    angle_deg,
                    menu_t,
                    scale,
                    window,
                )
            });

        if let Some(req) = self.state.update(cx, |s, _| s.playlist_modal_request.take()) {
            let (editing_id, initial_track, initial_name, cover_url) = match req {
                PlaylistModalRequest::Create { initial_track } => {
                    (None, initial_track, String::new(), None)
                }
                PlaylistModalRequest::Edit {
                    playlist_id,
                    name,
                    cover_url,
                } => (Some(playlist_id), None, name, cover_url),
            };
            if let Some(url) = &cover_url {
                self.state.update(cx, |s, cx| s.ensure_image(url, 320, cx));
            }
            let view_for_submit = cx.entity().clone();
            let view_for_escape = cx.entity().clone();
            let name_input = cx.new(|cx| {
                let mut input = SearchInput::new(cx);
                input.placeholder = "Playlist name...".into();
                input.ui_scale = scale;
                input.set_text(initial_name, cx);
                input.on_submit = Some(Rc::new(move |_, _, cx| {
                    view_for_submit.update(cx, |app, cx| app.submit_playlist_modal(cx));
                }));
                input.on_escape = Some(Rc::new(move |_, cx| {
                    view_for_escape.update(cx, |app, cx| {
                        app.playlist_modal = None;
                        cx.notify();
                    });
                }));
                input
            });
            name_input.read(cx).focus(window);
            self.playlist_modal = Some(PlaylistModalState {
                editing_id,
                initial_track,
                name_input,
                cover_url,
            });
        }

        let settings_t = motion::spring_initial(
            "settings-modal-open",
            0.0,
            if self.settings_open { 1.0 } else { 0.0 },
            MotionProfile::Panel,
        )
        .clamp(0.0, 1.0);
        let settings_overlay = if self.settings_open || settings_t > 0.01 {
            Some(render_settings_modal(
                &self.state,
                &view_handle,
                self.settings_tab,
                &self.slider_drag,
                settings_t,
                palette,
                angle_deg,
                scale,
                vp_w,
                vp_h,
                cx,
            ))
        } else {
            None
        };

        let playlist_modal_overlay = self.playlist_modal.as_ref().map(|modal| {
            render_playlist_modal(
                &self.state,
                &view_handle,
                modal,
                palette,
                angle_deg,
                scale,
                vp_w,
                vp_h,
                cx,
            )
        });

        let toast_overlay = toast_message
            .as_ref()
            .or_else(|| (toast_t > 0.01).then_some(self.closing_toast.as_ref()).flatten())
            .map(|msg| {
                render_toast_banner(
                    msg.clone(),
                    self.toast_anim_gen,
                    toast_t,
                    palette,
                    angle_deg,
                    scale,
                    vp_w,
                    vp_h,
                )
            });

        let error_modal_t = motion::spring_initial(
            "error-modal-open",
            0.0,
            if self.error_details_open && error_banner.is_some() {
                1.0
            } else {
                0.0
            },
            MotionProfile::Panel,
        )
        .clamp(0.0, 1.0);
        let error_details_overlay = if (self.error_details_open || error_modal_t > 0.01)
            && error_banner.is_some()
        {
            error_banner.as_ref().map(|msg| {
                render_error_details_modal(
                    msg.clone(),
                    is_copied,
                    has_current_track,
                    &self.state,
                    &view_handle,
                    error_modal_t,
                    scale,
                )
            })
        } else {
            None
        };

        self.attach_workspace_actions(div().id("echo-root"), cx)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .on_mouse_move(cx.listener(|this, _, _, cx| {
                this.on_fullscreen_mouse_activity(cx);
            }))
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
            .when(active_expanded_tab.is_some() || browse_shader, |el| {
                let bg_opacity = if browse_shader { 1.0 } else { exp_t };
                el.child(render_expanded_backdrop_layer(
                    "shader-backdrop-layer".into(),
                    "shader-track",
                    active_expanded_tab.is_some(),
                    false,
                    primary_c,
                    secondary_c,
                    angle_deg,
                    &blurred_frames,
                    &prev_blurred_frames,
                    shader_cfg,
                    shader_transition_gen,
                    pulse_mult,
                    dim_alpha,
                    bg_opacity,
                ))
            })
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
                            bar_frosted_opacity,
                            move |cx| {
                                settings_toggle_handle.update(cx, |this, cx| {
                                    this.close_menu(cx);
                                    let next = !this.settings_open;
                                    this.set_settings_open(next, cx);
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
                                            let btn = div()
                                                .id("retry-error-banner")
                                                .px(s(10.0, scale))
                                                .py(s(4.0, scale))
                                                .rounded(s(12.0, scale))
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
                                                .child("Retry");
                                            row.child(theme::apply_smooth_hover(
                                                btn,
                                                "retry-error-banner",
                                                theme::active_pill(),
                                                theme::glass_surface_hover(),
                                            ))
                                        })
                                        .child({
                                            let btn = div()
                                                .id("view-error-banner")
                                                .px(s(10.0, scale))
                                                .py(s(4.0, scale))
                                                .rounded(s(12.0, scale))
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
                                                .child("View error");
                                            theme::apply_smooth_hover(
                                                btn,
                                                "view-error-banner",
                                                theme::glass_surface(),
                                                theme::active_pill(),
                                            )
                                        })
                                        .child({
                                            let state = self.state.clone();
                                            let btn = div()
                                                .id("dismiss-error-banner")
                                                .px(s(10.0, scale))
                                                .py(s(4.0, scale))
                                                .rounded(s(12.0, scale))
                                                .cursor_pointer()
                                                .text_size(s(12.0, scale))
                                                .text_color(theme::text_primary())
                                                .on_click(move |_, _, cx| {
                                                    dismiss_handle.update(cx, |this, _| {
                                                        this.copied_error = None;
                                                        this.error_details_open = false;
                                                    });
                                                    state.update(cx, |s, cx| {
                                                        s.dismiss_error(cx)
                                                    });
                                                })
                                                .child("Dismiss");
                                            theme::apply_smooth_hover(
                                                btn,
                                                "dismiss-error-banner",
                                                theme::glass_surface(),
                                                theme::active_pill(),
                                            )
                                        }),
                                ),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .w_full()
                            .relative()
                            .overflow_hidden()
                            .when(show_dashboard, |el| {
                                let dash_opacity =
                                    (route_t * (1.0 - 0.35 * exp_t)).clamp(0.0, 1.0);
                                el.child(
                                    div()
                                        .id("dash-route-container")
                                        .relative()
                                        .size_full()
                                        .flex()
                                        .flex_col()
                                        .top(px(18.0 * (1.0 - route_t)))
                                        .opacity(dash_opacity)
                                        .child(dashboard_view),
                                )
                            })
                            .when_some(expanded_view, |el, exp| {
                                let top_offset = sheet_travel_h * (1.0 - exp_t);
                                let sheet = div()
                                    .id("expanded-slide-sheet")
                                    .absolute()
                                    .left_0()
                                    .right_0()
                                    .top(px(top_offset))
                                    .h_full()
                                    .overflow_hidden()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .absolute()
                                            .left_0()
                                            .top(px(-nav_h_px))
                                            .w(px(vp_w))
                                            .h(px(vp_h))
                                            .child(render_expanded_backdrop_layer(
                                                "expanded-sheet-backdrop".into(),
                                                "sheet-shader-track",
                                                true,
                                                true,
                                                primary_c,
                                                secondary_c,
                                                angle_deg,
                                                &blurred_frames,
                                                &prev_blurred_frames,
                                                shader_cfg,
                                                shader_transition_gen,
                                                pulse_mult,
                                                dim_alpha,
                                                1.0,
                                            )),
                                    )
                                    .when(exp_t < 0.995, |s_el| {
                                        s_el.border_t_1().border_color(theme::glass_rim_border())
                                    })
                                    .child(exp);
                                el.child(sheet)
                            }),
                    )
                    .when(!in_fullscreen, |col| {
                        col.child(render_playback_bar(
                            &self.state,
                            &mut self.playback_bar,
                            bar_frosted_opacity,
                            move |cx| {
                                volume_toggle_handle.update(cx, |this, cx| {
                                    this.toggle_volume_popover(cx);
                                });
                            },
                            move |active, cx| {
                                volume_hover_handle.update(cx, |this, cx| {
                                    this.handle_volume_hover_change(active, cx);
                                });
                            },
                            move |cx| {
                                volume_adjust_handle.update(cx, |this, cx| {
                                    this.trigger_volume_tip(cx);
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
            .when_some(playlist_modal_overlay, |el, modal| el.child(modal))
            .when_some(error_details_overlay, |el, modal| el.child(modal))
            .when(in_fullscreen && self.fullscreen_cursor_hidden, |el| {
                el.child(
                    canvas(
                        |_, _, _| {},
                        |_, _, window, _| {
                            window.set_window_cursor_style(gpui::CursorStyle::None);
                        },
                    )
                    .size_0(),
                )
            })
            .map(|el| {
                motion::schedule_if_active(window);
                el
            })
            .into_any_element()
    }
}

#[allow(clippy::too_many_arguments)]
fn render_expanded_backdrop_layer(
    id: SharedString,
    track_wrap_prefix: &'static str,
    with_gradient: bool,
    with_solid_base: bool,
    primary_c: Hsla,
    secondary_c: Hsla,
    angle_deg: f32,
    blurred_frames: &Option<Arc<RenderImage>>,
    prev_blurred_frames: &Option<Arc<RenderImage>>,
    shader_cfg: ShaderSettings,
    shader_transition_gen: u64,
    pulse_mult: f32,
    dim_alpha: f32,
    opacity: f32,
) -> AnyElement {
    let trans_ms = shader_cfg.transition_duration_ms.clamp(150, 2500) as u64;
    let mut layer = div()
        .id(id)
        .absolute()
        .inset_0()
        .overflow_hidden()
        .when(with_solid_base, |el| el.bg(rgba(0x161124FF)));

    if with_gradient {
        layer = layer.child(
            div()
                .absolute()
                .inset_0()
                .bg(linear_gradient(
                    angle_deg,
                    linear_color_stop(primary_c, 0.0),
                    linear_color_stop(secondary_c, 1.0),
                )),
        );
    }

    layer = layer
        .when(shader_cfg.enabled, |layer| {
            let shader_opacity = shader_cfg.opacity.clamp(0.05, 1.0);
            layer
                .when_some(prev_blurred_frames.clone(), |layer, prev| {
                    layer.child(
                        div()
                            .absolute()
                            .inset_0()
                            .opacity(shader_opacity)
                            .child(render_shader_canvas(prev, angle_deg, pulse_mult)),
                    )
                })
                .when_some(blurred_frames.clone(), |layer, frames| {
                    layer.child(
                        div()
                            .id(SharedString::from(format!(
                                "{track_wrap_prefix}-wrap-{shader_transition_gen}"
                            )))
                            .absolute()
                            .inset_0()
                            .opacity(shader_opacity)
                            .child(render_shader_canvas(frames, angle_deg, pulse_mult))
                            .with_animation(
                                SharedString::from(format!(
                                    "{track_wrap_prefix}-fade-{shader_transition_gen}"
                                )),
                                Animation::new(Duration::from_millis(trans_ms))
                                    .with_easing(ease_out_quint()),
                                move |anim_el, delta| anim_el.opacity(shader_opacity * delta),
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

    if opacity < 0.999 {
        layer.opacity(opacity.clamp(0.0, 1.0)).into_any_element()
    } else {
        layer.into_any_element()
    }
}

fn render_shader_canvas(frames: Arc<RenderImage>, angle_deg: f32, pulse_mult: f32) -> AnyElement {
    let total = frames.frame_count().max(1);
    let frame_idx =
        ((angle_deg / 360.0) * (total as f32)).floor().max(0.0) as usize % total;
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            // Oversize past viewport bounds so rotated and beat-pulsed edges never flicker.
            let side = bounds.size.width.max(bounds.size.height) * 1.08 * pulse_mult;
            let center = bounds.center();
            let cover_bounds = Bounds {
                origin: point(center.x - side * 0.5, center.y - side * 0.5),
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
    .into_any_element()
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
    open_t: f32,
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
        .bg(motion::scale_alpha(rgba(0x09061299), open_t))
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
                .relative()
                .top(px(14.0 * (1.0 - open_t)))
                .opacity(open_t)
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

#[allow(clippy::too_many_arguments)]
fn render_toast_banner(
    message: String,
    anim_gen: u64,
    open_t: f32,
    palette: AmbientPalette,
    angle_deg: f32,
    scale: f32,
    vp_w: f32,
    vp_h: f32,
) -> AnyElement {
    let base_right = if vp_w < 680.0 {
        12.0
    } else {
        sf(33.0, scale)
    };
    let top_y = if vp_h < 620.0 {
        sf(64.0, scale)
    } else {
        sf(78.0, scale)
    };
    let max_w = (vp_w - 24.0).clamp(220.0, sf(380.0, scale));
    let corner_r = s(12.0, scale);

    div()
        .id("echo-toast")
        .occlude()
        .absolute()
        .top(px(top_y))
        .right(px(base_right - 24.0 * (1.0 - open_t)))
        .opacity(open_t)
        .max_w(px(max_w))
        .rounded(corner_r)
        .overflow_hidden()
        .border_1()
        .border_color(theme::glass_rim_border())
        .shadow(vec![theme::glass_shadow(scale)])
        .flex()
        .flex_col()
        .child(theme::floating_glass_layers(palette, angle_deg, corner_r))
        .child(
            div()
                .relative()
                .w_full()
                .px(s(14.0, scale))
                .py(s(10.0, scale))
                .flex()
                .flex_row()
                .items_center()
                .gap(s(10.0, scale))
                .child(
                    div()
                        .flex_none()
                        .size(s(22.0, scale))
                        .rounded(s(11.0, scale))
                        .bg(theme::active_pill())
                        .border_1()
                        .border_color(theme::glass_rim_border())
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            svg()
                                .path("icons/check.svg")
                                .size(s(13.0, scale))
                                .text_color(theme::text_primary()),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(s(13.0, scale))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text_primary())
                        .child(message),
                ),
        )
        .child(
            div()
                .relative()
                .w_full()
                .h(s(3.0, scale))
                .bg(theme::scroll_track())
                .child(
                    div()
                        .h_full()
                        .bg(theme::accent_seeker())
                        .with_animation(
                            SharedString::from(format!("toast-timer-{anim_gen}")),
                            Animation::new(Duration::from_millis(TOAST_DURATION_MS)),
                            move |el, delta| el.w(relative((1.0 - delta).clamp(0.0, 1.0))),
                        ),
                ),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_live_search_dropdown(
    state_entity: &Entity<EchoState>,
    root_focus: &FocusHandle,
    view_handle: &Entity<EchoApp>,
    open_t: f32,
    palette: AmbientPalette,
    angle_deg: f32,
    scale: f32,
    vp_w: f32,
    vp_h: f32,
    on_open_menu: OpenContextMenuFn,
    cx: &App,
) -> AnyElement {
    let state = state_entity.read(cx);
    let query = state.live_search_query.clone();
    let show_history = query.chars().count() < 2;

    enum LiveHit {
        Song(crate::models::Track),
        Video(crate::models::Track),
        Album(crate::models::AlbumItem),
        Artist(crate::models::ArtistItem),
    }

    let body: AnyElement = if show_history {
        let history: Vec<String> = state.search_history.iter().take(6).cloned().collect();
        if history.is_empty() {
            div()
                .px(s(14.0, scale))
                .py(s(14.0, scale))
                .text_size(s(13.0, scale))
                .text_color(theme::text_secondary())
                .child("Type to search songs, albums, and artists.")
                .into_any_element()
        } else {
            let state_clear = state_entity.clone();
            div()
                .flex()
                .flex_col()
                .gap(s(4.0, scale))
                .p(s(8.0, scale))
                .child(
                    div()
                        .px(s(8.0, scale))
                        .py(s(4.0, scale))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(s(11.0, scale))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text_muted())
                                .child("Recent Searches"),
                        )
                        .child({
                            let btn = div()
                                .id("live-history-clear")
                                .px(s(8.0, scale))
                                .py(s(2.0, scale))
                                .rounded(s(8.0, scale))
                                .cursor_pointer()
                                .text_size(s(11.0, scale))
                                .text_color(theme::text_secondary())
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    state_clear.update(cx, |s, cx| s.clear_search_history(cx));
                                })
                                .child("Clear");
                            theme::apply_smooth_hover(
                                btn,
                                "live-history-clear",
                                theme::transparent(),
                                theme::glass_surface_hover(),
                            )
                        }),
                )
                .children(history.into_iter().enumerate().map(|(row_idx, item_q)| {
                    let item_click = item_q.clone();
                    let item_remove = item_q.clone();
                    let view_click = view_handle.clone();
                    let state_click = state_entity.clone();
                    let focus_click = root_focus.clone();
                    let state_remove = state_entity.clone();
                    let row_id = format!("live-history-row-{row_idx}");
                    let row = div()
                        .id(SharedString::from(row_id.clone()))
                        .px(s(10.0, scale))
                        .py(s(8.0, scale))
                        .rounded(s(8.0, scale))
                        .cursor_pointer()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(s(10.0, scale))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            let q_for_input = item_click.clone();
                            view_click.update(cx, |this, cx| {
                                this.live_search_dismissed = true;
                                this.search_input.update(cx, |inp, cx| {
                                    inp.set_text(q_for_input, cx);
                                });
                            });
                            let q_submit = item_click.clone();
                            state_click.update(cx, |s, cx| s.submit_search(q_submit, cx));
                            focus_click.focus(window);
                        });
                    theme::with_smooth_hover(
                        row,
                        row_id,
                        theme::glass_surface_hover(),
                        s(8.0, scale),
                    )
                        .child(
                            div()
                                .flex_none()
                                .size(s(26.0, scale))
                                .rounded(s(13.0, scale))
                                .bg(theme::glass_surface())
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    svg()
                                        .path("icons/search.svg")
                                        .size(s(13.0, scale))
                                        .text_color(theme::text_secondary()),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(s(13.0, scale))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_primary())
                                .truncate()
                                .child(item_q),
                        )
                        .child({
                            let del_id = format!("live-history-del-{row_idx}");
                            let btn = div()
                                .id(SharedString::from(del_id.clone()))
                                .flex_none()
                                .size(s(24.0, scale))
                                .rounded(s(12.0, scale))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .text_size(s(11.0, scale))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text_muted())
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    let q_del = item_remove.clone();
                                    state_remove.update(cx, |s, cx| {
                                        s.remove_search_history(&q_del, cx);
                                    });
                                })
                                .child("x");
                            theme::apply_smooth_hover(
                                btn,
                                del_id,
                                theme::transparent(),
                                theme::active_pill(),
                            )
                        })
                }))
                .into_any_element()
        }
    } else {
        match &state.live_search_results {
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
                let video_slots = if used_songs < 2 { 3 - used_songs } else { 2 };
                let mut used_videos = 0usize;
                for v in res.videos.iter().take(video_slots) {
                    if hits.len() >= 6 {
                        break;
                    }
                    hits.push(LiveHit::Video(v.clone()));
                    used_videos += 1;
                }
                if hits.len() < 6
                    && let Some(alb) = res.albums.iter().find(|a| !a.is_playlist)
                {
                    hits.push(LiveHit::Album(alb.clone()));
                }
                if hits.len() < 6
                    && let Some(pl) = res.albums.iter().find(|a| a.is_playlist)
                {
                    hits.push(LiveHit::Album(pl.clone()));
                }
                if hits.len() < 6
                    && let Some(artist) = res.artists.first()
                {
                    hits.push(LiveHit::Artist(artist.clone()));
                }
                for t in res.songs.iter().skip(used_songs) {
                    if hits.len() >= 6 {
                        break;
                    }
                    hits.push(LiveHit::Song(t.clone()));
                }
                for v in res.videos.iter().skip(used_videos) {
                    if hits.len() >= 6 {
                        break;
                    }
                    hits.push(LiveHit::Video(v.clone()));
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
                                LiveHit::Video(v) => (
                                    v.title.clone(),
                                    format!("{}  ·  Video", v.artist),
                                    v.thumbnail_url.clone(),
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
                                LiveHit::Video(v) => format!("live-hit-{row_idx}-{}", v.id),
                                LiveHit::Album(a) => format!("live-hit-{row_idx}-{}", a.id),
                                LiveHit::Artist(a) => format!("live-hit-{row_idx}-{}", a.id),
                            };
                            let cover = thumb_url.as_deref().and_then(|u| state.get_image(u));
                            let state_click = state_entity.clone();
                            let state_menu = state_entity.clone();
                            let view_click = view_handle.clone();
                            let focus_click = root_focus.clone();
                            let menu_cb = on_open_menu.clone();
                            let menu_title = title.clone();
                            let query_for_hit = query.clone();
                            let hit_for_click = match &hit {
                                LiveHit::Song(t) => LiveHit::Song(t.clone()),
                                LiveHit::Video(v) => LiveHit::Video(v.clone()),
                                LiveHit::Album(a) => LiveHit::Album(a.clone()),
                                LiveHit::Artist(a) => LiveHit::Artist(a.clone()),
                            };
                            let is_track_saved = match &hit {
                                LiveHit::Song(t) | LiveHit::Video(t) => {
                                    state.saved_track_ids.contains(&t.id)
                                }
                                _ => false,
                            };
                            let is_album_saved = match &hit {
                                LiveHit::Album(a) => state.saved_album_ids.contains(&a.id),
                                _ => false,
                            };

                            let open_hit_menu: Rc<dyn Fn(Point<Pixels>, &mut App) + 'static> =
                                Rc::new(move |position, cx| {
                                    let mut items = Vec::new();
                                    match &hit {
                                        LiveHit::Song(track) | LiveHit::Video(track) => {
                                            let st_q = state_menu.clone();
                                            let tr_q = track.clone();
                                            items.push(ContextMenuItem {
                                                label: "Add to Queue".into(),
                                                on_click: Box::new(move |cx| {
                                                    st_q.update(cx, |s, cx| {
                                                        s.enqueue_track(tr_q.clone(), cx);
                                                    });
                                                }),
                                            });
                                            let st_s = state_menu.clone();
                                            let tr_s = track.clone();
                                            items.push(ContextMenuItem {
                                                label: if is_track_saved {
                                                    "Remove from Saved".into()
                                                } else {
                                                    "Save Song".into()
                                                },
                                                on_click: Box::new(move |cx| {
                                                    st_s.update(cx, |s, cx| {
                                                        s.toggle_save_track(tr_s.clone(), cx);
                                                    });
                                                }),
                                            });
                                            append_playlist_menu_items(&mut items, &state_menu, track, cx);
                                        }
                                        LiveHit::Album(album) => {
                                            let st_p = state_menu.clone();
                                            let alb_p = album.clone();
                                            items.push(ContextMenuItem {
                                                label: "Play".into(),
                                                on_click: Box::new(move |cx| {
                                                    st_p.update(cx, |s, cx| {
                                                        s.play_collection(alb_p.clone(), cx);
                                                    });
                                                }),
                                            });
                                            let st_q = state_menu.clone();
                                            let alb_q = album.clone();
                                            items.push(ContextMenuItem {
                                                label: "Add to Queue".into(),
                                                on_click: Box::new(move |cx| {
                                                    st_q.update(cx, |s, cx| {
                                                        s.enqueue_collection(alb_q.clone(), cx);
                                                    });
                                                }),
                                            });
                                            let st_s = state_menu.clone();
                                            let alb_s = album.clone();
                                            items.push(ContextMenuItem {
                                                label: if is_album_saved {
                                                    "Remove from Saved".into()
                                                } else if album.is_playlist {
                                                    "Save Playlist".into()
                                                } else {
                                                    "Save Album".into()
                                                },
                                                on_click: Box::new(move |cx| {
                                                    st_s.update(cx, |s, cx| {
                                                        s.toggle_save_album(alb_s.clone(), cx);
                                                    });
                                                }),
                                            });
                                        }
                                        LiveHit::Artist(artist) => {
                                            let st_a = state_menu.clone();
                                            let art_a = artist.clone();
                                            items.push(ContextMenuItem {
                                                label: "Open Artist".into(),
                                                on_click: Box::new(move |cx| {
                                                    st_a.update(cx, |s, cx| {
                                                        s.open_artist(art_a.clone(), cx);
                                                    });
                                                }),
                                            });
                                        }
                                    }
                                    menu_cb(
                                        ContextMenuRequest {
                                            title: menu_title.clone(),
                                            position,
                                            items,
                                        },
                                        cx,
                                    );
                                });
                            let open_hit_menu_row = open_hit_menu.clone();

                            let row = div()
                                .id(SharedString::from(key_id.clone()))
                                .px(s(10.0, scale))
                                .py(s(8.0, scale))
                                .rounded(s(8.0, scale))
                                .cursor_pointer()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(s(10.0, scale))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_mouse_down(MouseButton::Right, move |event, _, cx| {
                                    cx.stop_propagation();
                                    open_hit_menu_row(event.position, cx);
                                })
                                .on_click(move |_, window, cx| {
                                    cx.stop_propagation();
                                    view_click.update(cx, |this, _| {
                                        this.live_search_dismissed = true;
                                    });
                                    let q_rec = query_for_hit.clone();
                                    match &hit_for_click {
                                        LiveHit::Song(track) | LiveHit::Video(track) => {
                                            let single = track.clone();
                                            state_click.update(cx, |s, cx| {
                                                s.record_search_history(&q_rec);
                                                s.play_track_with_radio(single, cx);
                                            });
                                        }
                                        LiveHit::Album(album) => {
                                            let alb = album.clone();
                                            state_click.update(cx, |s, cx| {
                                                s.record_search_history(&q_rec);
                                                s.open_collection(alb, cx);
                                            });
                                        }
                                        LiveHit::Artist(artist) => {
                                            let art = artist.clone();
                                            state_click.update(cx, |s, cx| {
                                                s.record_search_history(&q_rec);
                                                s.open_artist(art, cx);
                                            });
                                        }
                                    }
                                    focus_click.focus(window);
                                });
                            theme::with_smooth_hover(
                                row,
                                key_id,
                                theme::glass_surface_hover(),
                                s(8.0, scale),
                            )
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
                                .child({
                                    let more_id = format!("live-hit-more-{row_idx}");
                                    let btn = div()
                                        .id(SharedString::from(more_id.clone()))
                                        .flex_none()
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
                                        });
                                    theme::apply_smooth_hover(
                                        btn,
                                        more_id,
                                        theme::transparent(),
                                        theme::active_pill(),
                                    )
                                        .on_click(move |event, _, cx| {
                                            cx.stop_propagation();
                                            open_hit_menu(event.position(), cx);
                                        })
                                        .child(
                                            svg()
                                                .path("icons/more.svg")
                                                .size(s(16.0, scale))
                                                .text_color(theme::text_secondary()),
                                        )
                                })
                        }))
                        .into_any_element()
                }
            }
        }
    };

    let view_dismiss = view_handle.clone();
    let view_all = view_handle.clone();
    let state_all = state_entity.clone();
    let focus_all = root_focus.clone();
    let query_for_all = query.clone();

    let base_top = if vp_h < 620.0 {
        sf(56.0, scale)
    } else {
        sf(64.0, scale)
    };
    let right_x = if vp_w < 680.0 {
        12.0
    } else {
        sf(90.0, scale)
    };
    let card_w = (vp_w - 24.0).clamp(240.0, sf(400.0, scale));
    let max_body_h = (vp_h - base_top - 120.0).clamp(160.0, sf(360.0, scale));
    let corner_r = s(12.0, scale);
    div()
        .id("live-search-dropdown")
        .occlude()
        .absolute()
        .top(px(base_top - 12.0 * (1.0 - open_t)))
        .right(px(right_x))
        .opacity(open_t)
        .w(px(card_w))
        .rounded(corner_r)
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
        .child(theme::floating_glass_layers(palette, angle_deg, corner_r))
        .child(
            div()
                .id("live-search-scroll-body")
                .relative()
                .max_h(px(max_body_h))
                .overflow_y_scroll()
                .child(body),
        )
        .when(!show_history, |el| {
            let btn = div()
                .id("live-search-see-all")
                .relative()
                .border_t_1()
                .border_color(theme::glass_border())
                .px(s(14.0, scale))
                .py(s(10.0, scale))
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
                .child(format!("See all results for \"{query}\""));
            el.child(theme::apply_smooth_hover(
                btn,
                "live-search-see-all",
                theme::transparent(),
                theme::glass_surface_hover(),
            ))
        })
        .into_any_element()
}

fn render_context_menu_overlay(
    menu: &ActiveContextMenu,
    view_handle: &Entity<EchoApp>,
    palette: AmbientPalette,
    angle_deg: f32,
    open_t: f32,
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
    let corner_r = s(10.0, scale);

    div()
        .id("card-context-menu")
        .occlude()
        .absolute()
        .left(px(left_px))
        .top(px(top_px + 10.0 * (1.0 - open_t)))
        .opacity(open_t)
        .w(px(menu_w))
        .rounded(corner_r)
        .border_1()
        .border_color(theme::glass_rim_border())
        .shadow(vec![theme::glass_shadow(scale)])
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down_out(move |_, _, cx| {
            view_out.update(cx, |this, cx| {
                this.close_menu(cx);
            });
        })
        .child(theme::floating_glass_layers(palette, angle_deg, corner_r))
        .child(
            div()
                .relative()
                .p(s(6.0, scale))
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
                    let item_id = format!("context-menu-item-{idx}");
                    let row = div()
                        .id(SharedString::from(item_id.clone()))
                        .px(s(10.0, scale))
                        .py(s(8.0, scale))
                        .rounded(s(6.0, scale))
                        .cursor_pointer()
                        .text_size(s(13.0, scale))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text_primary())
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            view_item.update(cx, |this, cx| {
                                this.close_menu(cx);
                            });
                            cb(cx);
                        });
                    theme::with_smooth_hover(row, item_id, theme::glass_surface_hover(), s(6.0, scale))
                        .child(item.label.clone())
                })),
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
    let id_str: SharedString = id.into();
    let active_t = motion::transition_delayed(
        &format!("{}-active", id_str.as_ref()),
        active,
        45.0,
        220.0,
    );
    let border_c = motion::lerp_rgba(theme::glass_border(), theme::focus_ring(), active_t);
    let pill = div()
        .id(id_str.clone())
        .px(s(12.0, scale))
        .py(s(6.0, scale))
        .rounded(s(14.0, scale))
        .border_1()
        .border_color(border_c)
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
        });
    theme::apply_smooth_button_bg(
        pill,
        id_str.as_ref(),
        active,
        theme::glass_surface(),
        theme::active_pill(),
        theme::glass_surface_hover(),
    )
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
    let on_t = motion::spring(
        format!("switch-{id}"),
        if on { 1.0 } else { 0.0 },
        MotionProfile::Pill,
    );
    let dot_left = pad + (track_w - dot_d - pad * 2.0) * on_t.clamp(-0.08, 1.08);
    let track_bg = motion::lerp_rgba(rgba(0xFFFFFF2A), theme::accent_seeker(), on_t);
    let border_c = motion::lerp_rgba(theme::glass_border(), theme::focus_ring(), on_t);

    div()
        .id(id)
        .flex_none()
        .w(px(track_w))
        .h(px(track_h))
        .rounded(px(track_h * 0.5))
        .bg(track_bg)
        .border_1()
        .border_color(border_c)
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

fn settings_seekbar_color_panel(
    shader: ShaderSettings,
    drag: &SliderDragState,
    scale: f32,
    state_entity: Entity<EchoState>,
) -> AnyElement {
    const PANEL_ID: &str = "seekbar-color-panel";
    let custom_u32 = shader.seekbar_custom_color;
    let custom_rgba = rgba(custom_u32);
    let custom_hsla = gpui::Hsla::from(custom_rgba);
    let sel_x = custom_hsla.h.clamp(0.0, 1.0);
    let sel_y = ((0.92 - custom_hsla.l) / 0.80).clamp(0.0, 1.0);
    let hex_label = format!("#{:06X}", custom_u32 >> 8);
    let is_default = custom_u32 == theme::DEFAULT_SEEKBAR_COLOR;
    let album_art_active = shader.enabled && shader.seekbar_match_album_art;

    let hit_xy = |pos: gpui::Point<Pixels>, bounds: Bounds<Pixels>| -> (f32, f32) {
        let w = f32::from(bounds.size.width).max(1.0);
        let h = f32::from(bounds.size.height).max(1.0);
        let x = ((f32::from(pos.x) - f32::from(bounds.origin.x)) / w).clamp(0.0, 1.0);
        let y = ((f32::from(pos.y) - f32::from(bounds.origin.y)) / h).clamp(0.0, 1.0);
        (x, y)
    };

    let apply_xy = {
        let st = state_entity.clone();
        Rc::new(move |x: f32, y: f32, cx: &mut App| {
            let hue = x.clamp(0.0, 1.0);
            let light = (0.92 - y * 0.80).clamp(0.12, 0.92);
            let picked = theme::rgba_to_u32(gpui::Rgba::from(gpui::hsla(hue, 0.92, light, 1.0)));
            st.update(cx, |s, cx| {
                s.update_shader_settings(false, |c| c.seekbar_custom_color = picked, cx)
            });
        })
    };

    let active_down = drag.active_id.clone();
    let bounds_down = drag.bounds.clone();
    let cb_down = apply_xy.clone();

    let active_move = drag.active_id.clone();
    let bounds_move = drag.bounds.clone();
    let cb_move = apply_xy;

    let active_up = drag.active_id.clone();
    let active_out = drag.active_id.clone();
    let bounds_canvas = drag.bounds.clone();

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(s(6.0, scale))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(s(8.0, scale))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(s(2.0, scale))
                        .child(
                            div()
                                .text_size(s(13.0, scale))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_primary())
                                .child("Seekbar color"),
                        )
                        .when(album_art_active, |col| {
                            col.child(
                                div()
                                    .text_size(s(11.0, scale))
                                    .text_color(theme::text_muted())
                                    .child("Used when shader or album art match is off."),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(s(6.0, scale))
                        .child(
                            div()
                                .size(s(18.0, scale))
                                .rounded(s(9.0, scale))
                                .bg(custom_rgba)
                                .border_1()
                                .border_color(theme::glass_rim_border()),
                        )
                        .child(
                            div()
                                .text_size(s(12.0, scale))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text_secondary())
                                .child(hex_label),
                        )
                        .when(!is_default, |row| {
                            let st = state_entity.clone();
                            row.child(settings_pill(
                                "seekbar-color-reset",
                                "Reset",
                                false,
                                scale,
                                move |cx| {
                                    st.update(cx, |s, cx| {
                                        s.update_shader_settings(
                                            false,
                                            |c| c.seekbar_custom_color = theme::DEFAULT_SEEKBAR_COLOR,
                                            cx,
                                        )
                                    });
                                },
                            ))
                        }),
                ),
        )
        .child(
            div()
                .id(PANEL_ID)
                .w_full()
                .h(s(112.0, scale))
                .rounded(s(10.0, scale))
                .overflow_hidden()
                .border_1()
                .border_color(theme::glass_border())
                .cursor_pointer()
                .relative()
                .when(album_art_active, |el| el.opacity(0.65))
                .on_mouse_down(MouseButton::Left, move |event, _, cx| {
                    cx.stop_propagation();
                    active_down.set(Some(PANEL_ID));
                    if let Some(bounds) = bounds_down.borrow().get(PANEL_ID).copied() {
                        let (x, y) = hit_xy(event.position, bounds);
                        cb_down(x, y, cx);
                    }
                })
                .on_mouse_move(move |event, _, cx| {
                    if event.dragging()
                        && active_move.get() == Some(PANEL_ID)
                        && let Some(bounds) = bounds_move.borrow().get(PANEL_ID).copied()
                    {
                        let (x, y) = hit_xy(event.position, bounds);
                        cb_move(x, y, cx);
                    }
                })
                .on_mouse_up(MouseButton::Left, move |_, _, _| {
                    if active_up.get() == Some(PANEL_ID) {
                        active_up.set(None);
                    }
                })
                .on_mouse_up_out(MouseButton::Left, move |_, _, _| {
                    if active_out.get() == Some(PANEL_ID) {
                        active_out.set(None);
                    }
                })
                .child(
                    canvas(
                        move |bounds, _, _| {
                            bounds_canvas.borrow_mut().insert(PANEL_ID, bounds);
                            bounds
                        },
                        move |bounds, _, window, _| {
                            const COLS: usize = 36;
                            const ROWS: usize = 16;
                            let w = f32::from(bounds.size.width).max(1.0);
                            let h = f32::from(bounds.size.height).max(1.0);
                            let cell_w = w / COLS as f32;
                            let cell_h = h / ROWS as f32;

                            for row in 0..ROWS {
                                let y_frac = (row as f32 + 0.5) / ROWS as f32;
                                let light = (0.92 - y_frac * 0.80).clamp(0.12, 0.92);
                                let y0 = f32::from(bounds.origin.y) + row as f32 * cell_h;
                                for col in 0..COLS {
                                    let hue = (col as f32 + 0.5) / COLS as f32;
                                    let x0 = f32::from(bounds.origin.x) + col as f32 * cell_w;
                                    let quad = Bounds {
                                        origin: gpui::point(px(x0), px(y0)),
                                        size: gpui::size(px(cell_w + 0.75), px(cell_h + 0.75)),
                                    };
                                    window.paint_quad(gpui::fill(
                                        quad,
                                        gpui::hsla(hue, 0.92, light, 1.0),
                                    ));
                                }
                            }
                        },
                    )
                    .size_full()
                    .absolute()
                    .inset_0(),
                )
                .child(
                    div()
                        .absolute()
                        .left(relative(sel_x))
                        .top(relative(sel_y))
                        .ml(theme::so(-7.0, scale))
                        .mt(theme::so(-7.0, scale))
                        .size(s(14.0, scale))
                        .rounded(s(7.0, scale))
                        .bg(custom_rgba)
                        .border_2()
                        .border_color(gpui::white()),
                ),
        )
        .into_any_element()
}

fn settings_tab_index(tab: SettingsTab) -> usize {
    match tab {
        SettingsTab::General => 0,
        SettingsTab::Look => 1,
        SettingsTab::Motion => 2,
        SettingsTab::Audio => 3,
        SettingsTab::Equalizer => 4,
        SettingsTab::Karaoke => 5,
        SettingsTab::Lyrics => 6,
        SettingsTab::Display => 7,
        SettingsTab::About => 8,
    }
}

fn render_settings_equalizer_tab(
    state_entity: &Entity<EchoState>,
    eq_cfg: EqSettings,
    slider_drag: &SliderDragState,
    scale: f32,
) -> AnyElement {
    let mut col = div()
        .flex()
        .flex_col()
        .gap(s(12.0, scale))
        .child(settings_toggle_row(
            "eq-enable-toggle",
            "Enable 10-band Equalizer",
            "Real-time stereo biquad EQ applied across playback.",
            eq_cfg.enabled,
            scale,
            {
                let st = state_entity.clone();
                move |cx| {
                    st.update(cx, |s, cx| {
                        s.update_eq_settings(|c| c.enabled = !c.enabled, cx);
                    });
                }
            },
        ))
        .child(
            div()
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
                                .text_size(s(12.0, scale))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text_primary())
                                .child("Presets"),
                        )
                        .child(settings_pill(
                            "eq-reset-flat",
                            "Reset Flat",
                            false,
                            scale,
                            {
                                let st = state_entity.clone();
                                move |cx| {
                                    st.update(cx, |s, cx| s.apply_eq_preset(EqPreset::Flat, cx));
                                }
                            },
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(s(6.0, scale))
                        .children(EqPreset::all_presets().into_iter().map(|preset| {
                            let active = eq_cfg.preset == preset;
                            let st = state_entity.clone();
                            settings_pill(
                                SharedString::from(format!("eq-preset-{:?}", preset)),
                                preset.display_name(),
                                active,
                                scale,
                                move |cx| {
                                    st.update(cx, |s, cx| s.apply_eq_preset(preset, cx));
                                },
                            )
                        }))
                        .when(eq_cfg.preset == EqPreset::Custom, |row| {
                            row.child(settings_pill(
                                "eq-preset-custom",
                                "Custom",
                                true,
                                scale,
                                |_| {},
                            ))
                        }),
                ),
        )
        .child(div().w_full().h(px(1.0)).bg(theme::glass_border()));

    for (idx, label) in EQ_BAND_LABELS.iter().enumerate() {
        let gain_db = eq_cfg.bands_db[idx];
        let frac = ((gain_db + 12.0) / 24.0).clamp(0.0, 1.0);
        let value_label = if gain_db > 0.05 {
            format!("+{gain_db:.1} dB")
        } else if gain_db < -0.05 {
            format!("{gain_db:.1} dB")
        } else {
            "0.0 dB".to_string()
        };
        let st = state_entity.clone();
        col = col.child(settings_slider_row(
            match idx {
                0 => "eq-band-0",
                1 => "eq-band-1",
                2 => "eq-band-2",
                3 => "eq-band-3",
                4 => "eq-band-4",
                5 => "eq-band-5",
                6 => "eq-band-6",
                7 => "eq-band-7",
                8 => "eq-band-8",
                _ => "eq-band-9",
            },
            *label,
            value_label,
            frac,
            slider_drag,
            scale,
            Rc::new(move |f, cx| {
                let raw_db = -12.0 + f * 24.0;
                let snapped_db = (raw_db * 2.0).round() * 0.5;
                st.update(cx, |s, cx| {
                    s.update_eq_settings(
                        |c| {
                            c.bands_db[idx] = snapped_db;
                            c.preset = EqPreset::Custom;
                            c.enabled = true;
                        },
                        cx,
                    );
                });
            }),
        ));
    }

    col.into_any_element()
}

fn render_settings_about_tab(
    state_entity: &Entity<EchoState>,
    scale: f32,
    cx: &App,
) -> AnyElement {
    let update_state = state_entity.read(cx).update_check.clone();
    let is_checking = matches!(update_state, crate::models::UpdateCheckState::Checking);
    let status_text = match &update_state {
        crate::models::UpdateCheckState::Idle => {
            format!("Current version: v{}", env!("CARGO_PKG_VERSION"))
        }
        crate::models::UpdateCheckState::Checking => {
            "Checking GitHub Releases...".to_string()
        }
        crate::models::UpdateCheckState::UpToDate { current } => {
            format!("Up to date (v{current})")
        }
        crate::models::UpdateCheckState::Available(info) => {
            let label = if info.name.trim().is_empty() {
                info.tag.clone()
            } else {
                info.name.clone()
            };
            format!("Update available: {label}")
        }
        crate::models::UpdateCheckState::Error(err) => format!("Update check failed: {err}"),
    };
    let available_info = match &update_state {
        crate::models::UpdateCheckState::Available(info) => Some(info.clone()),
        _ => None,
    };
    let state_check = state_entity.clone();
    div()
        .flex()
        .flex_col()
        .gap(s(12.0, scale))
        .child(
            div()
                .w_full()
                .p(s(12.0, scale))
                .rounded(s(10.0, scale))
                .bg(theme::glass_surface())
                .border_1()
                .border_color(theme::glass_border())
                .flex()
                .flex_col()
                .gap(s(8.0, scale))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(s(8.0, scale))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(s(8.0, scale))
                                .child(
                                    img(ImageSource::Resource(Resource::Embedded("logo.png".into())))
                                        .h(s(22.0, scale))
                                        .object_fit(ObjectFit::Contain),
                                )
                                .child(
                                    div()
                                        .text_size(s(12.0, scale))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::text_secondary())
                                        .child(concat!("v", env!("CARGO_PKG_VERSION"))),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(s(4.0, scale))
                                .text_size(s(12.0, scale))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_secondary())
                                .child("leanwell")
                                .child(
                                    svg()
                                        .path("icons/copyright.svg")
                                        .size(s(13.0, scale))
                                        .text_color(theme::text_secondary()),
                                )
                                .child("2026"),
                        ),
                )
                .child({
                    let btn = div()
                        .id("about-github-link")
                        .w_full()
                        .px(s(10.0, scale))
                        .py(s(7.0, scale))
                        .rounded(s(8.0, scale))
                        .border_1()
                        .border_color(theme::glass_border())
                        .cursor_pointer()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(s(8.0, scale))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(|_, _, cx| {
                            cx.stop_propagation();
                            cx.open_url("https://github.com/leanwell/echo-windows");
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(s(11.0, scale))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_primary())
                                .truncate()
                                .child("https://github.com/leanwell/echo-windows"),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(s(11.0, scale))
                                .text_color(theme::accent_seeker())
                                .child("Open"),
                        );
                    theme::apply_smooth_hover(
                        btn,
                        "about-github-link",
                        theme::glass_surface(),
                        theme::glass_surface_hover(),
                    )
                })
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(s(8.0, scale))
                        .pt(s(2.0, scale))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap(s(8.0, scale))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(s(11.0, scale))
                                        .text_color(if available_info.is_some() {
                                            theme::accent_seeker()
                                        } else {
                                            theme::text_muted()
                                        })
                                        .child(status_text),
                                )
                                .child(settings_pill(
                                    "about-check-updates",
                                    if is_checking {
                                        "Checking..."
                                    } else {
                                        "Check for updates"
                                    },
                                    is_checking,
                                    scale,
                                    move |cx| {
                                        state_check.update(cx, |s, cx| s.check_for_updates(cx));
                                    },
                                )),
                        )
                        .when_some(available_info, |col, info| {
                            let dl_url = info.download_url.clone();
                            let rel_url = info.release_url.clone();
                            col.when(!info.notes.is_empty(), |col| {
                                col.child(
                                    div()
                                        .text_size(s(11.0, scale))
                                        .text_color(theme::text_secondary())
                                        .child(info.notes),
                                )
                            })
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(s(8.0, scale))
                                    .child(settings_pill(
                                        "about-download-update",
                                        "Download update",
                                        true,
                                        scale,
                                        move |cx| cx.open_url(&dl_url),
                                    ))
                                    .child(settings_pill(
                                        "about-release-notes",
                                        "View release",
                                        false,
                                        scale,
                                        move |cx| cx.open_url(&rel_url),
                                    )),
                            )
                        }),
                ),
        )
        .child(
            div()
                .w_full()
                .p(s(12.0, scale))
                .rounded(s(10.0, scale))
                .bg(theme::glass_surface())
                .border_1()
                .border_color(theme::glass_border())
                .flex()
                .flex_col()
                .gap(s(4.0, scale))
                .child(
                    div()
                        .text_size(s(12.0, scale))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_primary())
                        .child("License"),
                )
                .child(
                    div()
                        .text_size(s(11.0, scale))
                        .text_color(theme::text_secondary())
                        .child("GNU General Public License v3.0 (GPL-3.0)"),
                ),
        )
        .child(
            div()
                .w_full()
                .p(s(12.0, scale))
                .rounded(s(10.0, scale))
                .bg(theme::glass_surface())
                .border_1()
                .border_color(theme::glass_border())
                .flex()
                .flex_col()
                .gap(s(4.0, scale))
                .child(
                    div()
                        .text_size(s(12.0, scale))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_primary())
                        .child("Credits"),
                )
                .child(
                    div()
                        .text_size(s(11.0, scale))
                        .text_color(theme::text_secondary())
                        .child("Built with GPUI, rustypipe, rodio, ort (ONNX Runtime DirectML), rustfft, souvlaki, rusqlite, and windows-sys."),
                )
                .child(
                    div()
                        .text_size(s(11.0, scale))
                        .text_color(theme::text_muted())
                        .child("AI & media tools: UVR-MDX-NET (Ultimate Vocal Remover), Better Lyrics, Unison, LRCLIB, NetEase, and yt-dlp."),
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
    open_t: f32,
    palette: AmbientPalette,
    angle_deg: f32,
    scale: f32,
    vp_w: f32,
    vp_h: f32,
    cx: &App,
) -> AnyElement {
    let view_close = view_handle.clone();
    let view_backdrop = view_handle.clone();
    let (
        lyrics_cfg,
        shader,
        motion_cfg,
        karaoke_cfg,
        eq_cfg,
        karaoke_status,
        ai_model_installed,
        ai_model_bytes,
        ai_stem_count,
        ai_backend_label,
        crossfade_enabled,
        crossfade_intensity,
        temp_stats,
        current_track,
        cover_image,
        audio_level,
        beat_pulse,
        game_mode,
        include_youtube_videos,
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
            s.motion_settings,
            s.karaoke_settings,
            s.eq_settings,
            s.karaoke_status.clone(),
            s.services.stem_separator.is_model_installed(),
            s.services.stem_separator.model_size_bytes(),
            s.services.stem_separator.cached_stem_count(),
            s.services.stem_separator.active_backend_label(),
            s.crossfade_enabled,
            s.crossfade_intensity,
            s.temp_storage_stats,
            cur,
            img,
            s.audio_level,
            s.beat_pulse,
            s.game_mode,
            s.include_youtube_videos,
        )
    };

    let base_top = if vp_h < 620.0 {
        sf(56.0, scale)
    } else {
        sf(64.0, scale)
    };
    let right_x = if vp_w < 680.0 {
        12.0
    } else {
        sf(33.0, scale)
    };
    let modal_w = (vp_w - 24.0).clamp(280.0, sf(540.0, scale));
    let max_card_h = (vp_h - sf(145.0, scale)).clamp(240.0, sf(650.0, scale));
    let corner_r = s(14.0, scale);

    let tab_body: AnyElement = match active_tab {
        SettingsTab::General => div()
            .flex()
            .flex_col()
            .gap(s(12.0, scale))
            .child(settings_toggle_row(
                "game-mode-toggle",
                "Game Mode (Ctrl+Shift+G)",
                "Strips shaders, artwork, lyrics, and stems to core music playback for maximum gaming performance.",
                game_mode,
                scale,
                {
                    let st = state_entity.clone();
                    let vh = view_handle.clone();
                    move |cx| {
                        let mut enabled_now = false;
                        st.update(cx, |s, cx| {
                            s.toggle_game_mode(cx);
                            enabled_now = s.game_mode;
                        });
                        if enabled_now {
                            vh.update(cx, |this, cx| {
                                this.settings_open = false;
                                cx.notify();
                            });
                        }
                    }
                },
            ))
            .child(settings_toggle_row(
                "search-include-youtube-videos",
                "Include YouTube videos in search",
                "Search independent YouTube uploads alongside official YouTube Music songs.",
                include_youtube_videos,
                scale,
                {
                    let st = state_entity.clone();
                    move |cx| {
                        st.update(cx, |s, cx| {
                            s.set_include_youtube_videos(!s.include_youtube_videos, cx);
                        });
                    }
                },
            ))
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
            .child(settings_toggle_row(
                "shader-animated-cover-art",
                "Animated album art",
                "Shows Apple Music motion artwork on the large cover when available. Sends the track title and artist to artwork.boidu.dev.",
                shader.animated_cover_art,
                scale,
                {
                    let st = state_entity.clone();
                    move |cx| {
                        st.update(cx, |s, cx| {
                            s.update_shader_settings(
                                false,
                                |c| c.animated_cover_art = !c.animated_cover_art,
                                cx,
                            )
                        });
                    }
                },
            ))
            .child(
                div()
                    .w_full()
                    .mt(s(4.0, scale))
                    .p(s(12.0, scale))
                    .rounded(s(10.0, scale))
                    .bg(theme::glass_surface())
                    .border_1()
                    .border_color(theme::glass_border())
                    .flex()
                    .flex_col()
                    .gap(s(8.0, scale))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(s(8.0, scale))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(s(2.0, scale))
                                    .child(
                                        div()
                                            .text_size(s(13.0, scale))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::text_primary())
                                            .child("Temporary Files (%TEMP%)"),
                                    )
                                    .child(
                                        div()
                                            .text_size(s(11.0, scale))
                                            .text_color(theme::text_muted())
                                            .child(format!(
                                                "Total: {} (capped & cleaned on launch)",
                                                crate::services::temp::format_bytes(
                                                    temp_stats.total_bytes()
                                                )
                                            )),
                                    ),
                            )
                            .child({
                                let st = state_entity.clone();
                                let btn = div()
                                    .id("settings-clear-temp")
                                    .size(s(28.0, scale))
                                    .rounded(s(8.0, scale))
                                    .border_1()
                                    .border_color(theme::glass_border())
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(move |_, _, cx| {
                                        cx.stop_propagation();
                                        st.update(cx, |s, cx| s.clear_temp_files(cx));
                                    })
                                    .child(
                                        svg()
                                            .path("icons/trash.svg")
                                            .size(s(14.0, scale))
                                            .text_color(theme::text_secondary()),
                                    );
                                theme::apply_smooth_hover(
                                    btn,
                                    "settings-clear-temp-hover",
                                    theme::glass_surface(),
                                    theme::glass_surface_hover(),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap(s(10.0, scale))
                            .text_size(s(11.0, scale))
                            .text_color(theme::text_secondary())
                            .child(format!(
                                "Audio: {}",
                                crate::services::temp::format_bytes(temp_stats.audio_bytes)
                            ))
                            .child(format!(
                                "Stems: {}",
                                crate::services::temp::format_bytes(temp_stats.stems_bytes)
                            ))
                            .child(format!(
                                "Motion: {}",
                                crate::services::temp::format_bytes(temp_stats.motion_bytes)
                            )),
                    ),
            )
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
            .child(settings_toggle_row(
                "shader-seekbar-album-art",
                "Match seekbar to album art",
                "Adjust seekbar color to the dominant color of album art when shader is on.",
                shader.seekbar_match_album_art,
                scale,
                {
                    let st = state_entity.clone();
                    move |cx| {
                        st.update(cx, |s, cx| {
                            s.update_shader_settings(
                                false,
                                |c| c.seekbar_match_album_art = !c.seekbar_match_album_art,
                                cx,
                            )
                        });
                    }
                },
            ))
            .child(settings_seekbar_color_panel(
                shader,
                slider_drag,
                scale,
                state_entity.clone(),
            ))
            .into_any_element(),
        SettingsTab::Motion => div()
            .flex()
            .flex_col()
            .gap(s(14.0, scale))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(s(8.0, scale))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(s(13.0, scale))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::text_primary())
                                    .child("UI Fluidness"),
                            )
                            .child(
                                div()
                                    .text_size(s(11.0, scale))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::accent_seeker())
                                    .child(format!(
                                        "{}% · {}",
                                        (motion_cfg.fluidness * 100.0).round() as u32,
                                        motion_cfg.preset_label()
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .text_size(s(11.0, scale))
                            .text_color(theme::text_muted())
                            .child(
                                "Controls how lush and silky hover, click, navigation, and overlay transitions feel.",
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap(s(6.0, scale))
                            .children(MotionSettings::PRESETS.iter().map(|&(label, val)| {
                                let active = (motion_cfg.fluidness - val).abs() < 0.06;
                                let st = state_entity.clone();
                                settings_pill(
                                    format!("motion-preset-{label}"),
                                    label,
                                    active,
                                    scale,
                                    move |cx| {
                                        st.update(cx, |s, cx| {
                                            s.update_motion_settings(|m| m.fluidness = val, cx);
                                        });
                                    },
                                )
                            })),
                    ),
            )
            .child(settings_slider_row(
                "slider-ui-fluidness",
                "Fluidness level",
                format!("{}%", (motion_cfg.fluidness * 100.0).round() as u32),
                motion_cfg.fluidness / 1.50,
                slider_drag,
                scale,
                {
                    let st = state_entity.clone();
                    Rc::new(move |frac, cx| {
                        let val = ((frac * 1.50) * 20.0).round() / 20.0;
                        st.update(cx, |s, cx| {
                            s.update_motion_settings(|m| m.fluidness = val.clamp(0.0, 1.50), cx);
                        });
                    })
                },
            ))
            .child(settings_toggle_row(
                "motion-sleek-curves",
                "Sleek spring curves",
                "Use spring physics and tactile press feedback across buttons, tabs, and panels.",
                motion_cfg.sleek_curves,
                scale,
                {
                    let st = state_entity.clone();
                    move |cx| {
                        st.update(cx, |s, cx| {
                            s.update_motion_settings(|m| m.sleek_curves = !m.sleek_curves, cx);
                        });
                    }
                },
            ))
            .child(div().w_full().h(px(1.0)).bg(theme::glass_border()))
            .child(
                div()
                    .text_size(s(12.0, scale))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::text_secondary())
                    .child("Background Shader Motion"),
            )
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
        SettingsTab::Equalizer => {
            render_settings_equalizer_tab(state_entity, eq_cfg, slider_drag, scale)
        }
        SettingsTab::Karaoke => render_settings_karaoke_tab(
            state_entity,
            karaoke_cfg,
            &karaoke_status,
            ai_model_installed,
            ai_model_bytes,
            ai_stem_count,
            &ai_backend_label,
            slider_drag,
            scale,
        ),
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
        SettingsTab::About => {
            render_settings_about_tab(state_entity, scale, cx)
        }
    };

    let cur_tab_idx = settings_tab_index(active_tab) as f32;
    let pill_pos = motion::spring("settings-tab-pill", cur_tab_idx, MotionProfile::Pill);
    let tab_body_t = motion::spring("settings-tab-enter", 1.0, MotionProfile::Route).clamp(0.0, 1.0);

    div()
        .id("settings-modal-backdrop")
        .absolute()
        .inset_0()
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            cx.stop_propagation();
            view_backdrop.update(cx, |this, cx| {
                this.set_settings_open(false, cx);
            });
        })
        .child(
            div()
                .id("settings-modal-card")
                .occlude()
                .absolute()
                .top(px(base_top - 16.0 * (1.0 - open_t)))
                .right(px(right_x))
                .opacity(open_t)
                .w(px(modal_w))
                .max_h(px(max_card_h))
                .p(s(18.0, scale))
                .rounded(corner_r)
                .overflow_hidden()
                .border_1()
                .border_color(theme::glass_rim_border())
                .shadow(vec![theme::glass_shadow(scale)])
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .flex()
                .flex_col()
                .gap(s(14.0, scale))
                .child(theme::floating_glass_layers(palette, angle_deg, corner_r))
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
                        .child({
                            let btn = div()
                                .id("settings-close-btn")
                                .px(s(11.0, scale))
                                .py(s(5.0, scale))
                                .rounded(s(14.0, scale))
                                .bg(theme::glass_surface())
                                .border_1()
                                .border_color(theme::glass_border())
                                .cursor_pointer()
                                .text_size(s(12.0, scale))
                                .text_color(theme::text_secondary())
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    view_close.update(cx, |this, cx| {
                                        this.set_settings_open(false, cx);
                                    });
                                });
                            theme::with_smooth_hover(
                                btn,
                                "settings-close-btn",
                                theme::glass_surface_hover(),
                                s(14.0, scale),
                            )
                            .child("Close")
                        }),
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
                        .child(
                            div()
                                .relative()
                                .w_full()
                                .flex()
                                .flex_row()
                                .items_center()
                                .child(
                                    div()
                                        .id("settings-tab-pill")
                                        .absolute()
                                        .top_0()
                                        .bottom_0()
                                        .left(relative(pill_pos / 9.0))
                                        .w(relative(1.0 / 9.0))
                                        .rounded(s(8.0, scale))
                                        .bg(theme::active_pill()),
                                )
                                .children(
                                    [
                                        (SettingsTab::General, "General"),
                                        (SettingsTab::Look, "Look"),
                                        (SettingsTab::Motion, "Motion"),
                                        (SettingsTab::Audio, "Audio"),
                                        (SettingsTab::Equalizer, "EQ"),
                                        (SettingsTab::Karaoke, "Karaoke"),
                                        (SettingsTab::Lyrics, "Lyrics"),
                                        (SettingsTab::Display, "Display"),
                                        (SettingsTab::About, "About"),
                                    ]
                                    .into_iter()
                                    .map(|(tab, label)| {
                                        let active = active_tab == tab;
                                        let vh = view_handle.clone();
                                        let tab_id = format!("settings-tab-{label}");
                                        let tab_btn = div()
                                            .id(SharedString::from(tab_id.clone()))
                                            .relative()
                                            .flex_1()
                                            .min_w_0()
                                            .py(s(6.0, scale))
                                            .rounded(s(8.0, scale))
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(s(10.5, scale))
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
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_click(move |_, _, cx| {
                                                cx.stop_propagation();
                                                vh.update(cx, |this, cx| {
                                                    if this.settings_tab != tab {
                                                        this.settings_tab = tab;
                                                        if tab == SettingsTab::General {
                                                            this.state.update(cx, |s, cx| {
                                                                s.refresh_temp_storage_stats(cx);
                                                            });
                                                        }
                                                        motion::trigger_from(
                                                            "settings-tab-enter",
                                                            0.0,
                                                            1.0,
                                                            MotionProfile::Route,
                                                        );
                                                        cx.notify();
                                                    }
                                                });
                                            })
                                            .child(label);
                                        if active {
                                            tab_btn
                                        } else {
                                            theme::apply_smooth_hover(
                                                tab_btn,
                                                tab_id,
                                                theme::transparent(),
                                                theme::glass_surface_hover(),
                                            )
                                        }
                                    }),
                                ),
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
                        .child(
                            div()
                                .id("settings-tab-body")
                                .relative()
                                .w_full()
                                .top(px(10.0 * (1.0 - tab_body_t)))
                                .opacity(tab_body_t)
                                .child(tab_body),
                        ),
                )
                .when(active_tab != SettingsTab::About, |card| {
                    card.child(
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
                                                s.show_toast(
                                                    "Exported settings JSON to clipboard",
                                                    cx,
                                                );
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
                }),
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
                            let card_id = format!("lyrics-theme-{}", t.display_name());
                            let base_bg = if active {
                                theme::active_pill()
                            } else {
                                theme::glass_surface()
                            };
                            let card = div()
                                .id(SharedString::from(card_id.clone()))
                                .w(s(182.0, scale))
                                .px(s(10.0, scale))
                                .py(s(8.0, scale))
                                .rounded(s(10.0, scale))
                                .border_1()
                                .border_color(if active {
                                    theme::focus_ring()
                                } else {
                                    theme::glass_border()
                                })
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
                                );
                            theme::apply_smooth_hover(
                                card,
                                card_id,
                                base_bg,
                                theme::glass_surface_hover(),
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
                                        .child("Bounce Level"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .gap(s(6.0, scale))
                                        .children(
                                            [
                                                ("Off", 0.0f32),
                                                ("Subtle", 0.5f32),
                                                ("Normal", 1.0f32),
                                                ("Strong", 1.75f32),
                                                ("Max", 2.5f32),
                                            ]
                                            .into_iter()
                                            .map(|(label, level)| {
                                                let st = state_entity.clone();
                                                settings_pill(
                                                    format!("lyrics-bounce-{label}"),
                                                    label,
                                                    (cfg.bounce_level - level).abs() < 0.15,
                                                    scale,
                                                    move |cx| {
                                                        st.update(cx, |s, cx| {
                                                            s.update_lyrics_settings(
                                                                |c| c.bounce_level = level,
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
                                crate::models::LyricsSource::YouTubeMusic => "src-en-ytm",
                                crate::models::LyricsSource::NetEase => "src-en-netease",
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

#[allow(clippy::too_many_arguments)]
fn render_settings_karaoke_tab(
    state_entity: &Entity<EchoState>,
    karaoke_cfg: KaraokeSettings,
    karaoke_status: &KaraokeRuntimeStatus,
    ai_model_installed: bool,
    ai_model_bytes: Option<u64>,
    ai_stem_count: usize,
    ai_backend_label: &str,
    slider_drag: &SliderDragState,
    scale: f32,
) -> AnyElement {
    let status_text = match karaoke_status {
        KaraokeRuntimeStatus::Off => "Karaoke vocal removal is off.".to_string(),
        KaraokeRuntimeStatus::DspActive(m) => {
            format!("Live DSP active: {}", m.display_name())
        }
        KaraokeRuntimeStatus::SearchingYtm => {
            "Searching YouTube Music for a duration-matched instrumental...".to_string()
        }
        KaraokeRuntimeStatus::YtmMatched { matched, .. } => {
            format!(
                "Playing YTM instrumental: {} ({})",
                matched.title,
                crate::models::format_duration(matched.duration_secs)
            )
        }
        KaraokeRuntimeStatus::YtmFallbackDsp { reason, .. } => {
            format!("YTM Fallback: {reason}")
        }
        KaraokeRuntimeStatus::AiModelMissing => {
            "AI MDX-Net model + DirectML runtime not downloaded yet.".to_string()
        }
        KaraokeRuntimeStatus::AiDownloadingModel { progress } => {
            format!(
                "Downloading AI runtime & MDX-Net model... {}%",
                (progress.clamp(0.0, 1.0) * 100.0).round() as u32
            )
        }
        KaraokeRuntimeStatus::AiSeparating {
            progress,
            using_preview,
            backend,
        } => {
            let preview_note = if *using_preview {
                " • DSP preview playing"
            } else {
                ""
            };
            format!(
                "Separating vocals ({backend}): {}%{preview_note}",
                (progress.clamp(0.0, 1.0) * 100.0).round() as u32
            )
        }
        KaraokeRuntimeStatus::AiReady { backend, .. } => {
            format!("AI separated instrumental active ({backend})")
        }
        KaraokeRuntimeStatus::Error(err) => format!("Karaoke error: {err}"),
    };

    let ytm_candidates: Option<(Option<String>, Vec<Track>)> = match karaoke_status {
        KaraokeRuntimeStatus::YtmMatched {
            matched,
            candidates,
        } => Some((Some(matched.id.clone()), candidates.clone())),
        KaraokeRuntimeStatus::YtmFallbackDsp { candidates, .. } => {
            Some((None, candidates.clone()))
        }
        _ => None,
    };

    let is_downloading_ai = matches!(
        karaoke_status,
        KaraokeRuntimeStatus::AiDownloadingModel { .. }
    );
    let dl_progress = match karaoke_status {
        KaraokeRuntimeStatus::AiDownloadingModel { progress } => *progress,
        _ => 0.0,
    };

    let mut col = div()
        .flex()
        .flex_col()
        .gap(s(12.0, scale))
        .child(settings_toggle_row(
            "karaoke-enabled-toggle",
            "Karaoke vocal removal",
            "Choose a method below to test and compare vocal suppression live.",
            karaoke_cfg.enabled,
            scale,
            {
                let st = state_entity.clone();
                move |cx| {
                    st.update(cx, |s, cx| s.toggle_karaoke(cx));
                }
            },
        ))
        .child(
            div()
                .w_full()
                .px(s(10.0, scale))
                .py(s(8.0, scale))
                .rounded(s(10.0, scale))
                .bg(theme::glass_surface())
                .border_1()
                .border_color(theme::glass_border())
                .text_size(s(11.5, scale))
                .text_color(theme::text_secondary())
                .child(status_text),
        )
        .child(
            div()
                .text_size(s(13.0, scale))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text_primary())
                .child("Vocal removal method"),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(s(6.0, scale))
                .children(KaraokeMethod::all().into_iter().map(|method| {
                    let active = karaoke_cfg.method == method;
                    let st = state_entity.clone();
                    let id = SharedString::from(format!("karaoke-method-{method:?}"));
                    let card = div()
                        .id(id.clone())
                        .w_full()
                        .px(s(12.0, scale))
                        .py(s(9.0, scale))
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
                            st.update(cx, |s, cx| s.set_karaoke_method(method, cx));
                        })
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(s(12.5, scale))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::text_primary())
                                        .child(method.display_name()),
                                )
                                .when(active, |row| {
                                    row.child(
                                        div()
                                            .px(s(7.0, scale))
                                            .py(s(2.0, scale))
                                            .rounded(s(6.0, scale))
                                            .bg(theme::active_pill())
                                            .text_size(s(10.0, scale))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::text_primary())
                                            .child("Selected"),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .text_size(s(11.0, scale))
                                .text_color(theme::text_muted())
                                .child(method.description()),
                        );
                    theme::apply_smooth_button_bg(
                        card,
                        id,
                        active,
                        theme::glass_surface(),
                        theme::active_pill(),
                        theme::glass_surface_hover(),
                    )
                })),
        )
        .child(div().w_full().h(px(1.0)).bg(theme::glass_border()));

    match karaoke_cfg.method {
        KaraokeMethod::HardPhaseCancel => {
            col = col
                .child(settings_slider_row(
                    "slider-karaoke-reduction",
                    "Vocal reduction",
                    format!("{}%", (karaoke_cfg.vocal_reduction * 100.0).round() as u32),
                    karaoke_cfg.vocal_reduction,
                    slider_drag,
                    scale,
                    {
                        let st = state_entity.clone();
                        Rc::new(move |frac, cx| {
                            let val = frac.clamp(0.0, 1.0);
                            st.update(cx, |s, cx| {
                                s.update_karaoke_settings(|k| k.vocal_reduction = val, cx);
                            });
                        })
                    },
                ))
                .child(settings_slider_row(
                    "slider-karaoke-lowcut",
                    "Bass preserve cutoff",
                    format!("{} Hz", karaoke_cfg.low_cut_hz.round() as u32),
                    (karaoke_cfg.low_cut_hz - 80.0) / 270.0,
                    slider_drag,
                    scale,
                    {
                        let st = state_entity.clone();
                        Rc::new(move |frac, cx| {
                            let val = 80.0 + frac.clamp(0.0, 1.0) * 270.0;
                            st.update(cx, |s, cx| {
                                s.update_karaoke_settings(|k| k.low_cut_hz = val, cx);
                            });
                        })
                    },
                ))
                .child(settings_slider_row(
                    "slider-karaoke-highcut",
                    "High preserve cutoff",
                    format!("{} Hz", karaoke_cfg.high_cut_hz.round() as u32),
                    (karaoke_cfg.high_cut_hz - 3000.0) / 13000.0,
                    slider_drag,
                    scale,
                    {
                        let st = state_entity.clone();
                        Rc::new(move |frac, cx| {
                            let val = 3000.0 + frac.clamp(0.0, 1.0) * 13000.0;
                            st.update(cx, |s, cx| {
                                s.update_karaoke_settings(|k| k.high_cut_hz = val, cx);
                            });
                        })
                    },
                ))
                .child(settings_slider_row(
                    "slider-karaoke-sideboost",
                    "Instrumental boost",
                    format!("{}%", (karaoke_cfg.side_boost * 100.0).round() as u32),
                    (karaoke_cfg.side_boost - 1.0) / 0.8,
                    slider_drag,
                    scale,
                    {
                        let st = state_entity.clone();
                        Rc::new(move |frac, cx| {
                            let val = 1.0 + frac.clamp(0.0, 1.0) * 0.8;
                            st.update(cx, |s, cx| {
                                s.update_karaoke_settings(|k| k.side_boost = val, cx);
                            });
                        })
                    },
                ));
        }
        KaraokeMethod::SpectralCenter => {
            col = col
                .child(settings_slider_row(
                    "slider-karaoke-reduction",
                    "Vocal reduction",
                    format!("{}%", (karaoke_cfg.vocal_reduction * 100.0).round() as u32),
                    karaoke_cfg.vocal_reduction,
                    slider_drag,
                    scale,
                    {
                        let st = state_entity.clone();
                        Rc::new(move |frac, cx| {
                            let val = frac.clamp(0.0, 1.0);
                            st.update(cx, |s, cx| {
                                s.update_karaoke_settings(|k| k.vocal_reduction = val, cx);
                            });
                        })
                    },
                ))
                .child(settings_slider_row(
                    "slider-karaoke-spectral-aggr",
                    "Mask aggressiveness",
                    format!("{:.2}x", karaoke_cfg.spectral_aggressiveness),
                    (karaoke_cfg.spectral_aggressiveness - 0.5) / 3.5,
                    slider_drag,
                    scale,
                    {
                        let st = state_entity.clone();
                        Rc::new(move |frac, cx| {
                            let val = 0.5 + frac.clamp(0.0, 1.0) * 3.5;
                            st.update(cx, |s, cx| {
                                s.update_karaoke_settings(|k| k.spectral_aggressiveness = val, cx);
                            });
                        })
                    },
                ))
                .child(settings_slider_row(
                    "slider-karaoke-spectral-tol",
                    "Pan tolerance",
                    format!("{}%", (karaoke_cfg.spectral_pan_tolerance * 100.0).round() as u32),
                    karaoke_cfg.spectral_pan_tolerance / 0.5,
                    slider_drag,
                    scale,
                    {
                        let st = state_entity.clone();
                        Rc::new(move |frac, cx| {
                            let val = frac.clamp(0.0, 1.0) * 0.5;
                            st.update(cx, |s, cx| {
                                s.update_karaoke_settings(|k| k.spectral_pan_tolerance = val, cx);
                            });
                        })
                    },
                ))
                .child(settings_slider_row(
                    "slider-karaoke-lowcut",
                    "Bass preserve cutoff",
                    format!("{} Hz", karaoke_cfg.low_cut_hz.round() as u32),
                    (karaoke_cfg.low_cut_hz - 80.0) / 270.0,
                    slider_drag,
                    scale,
                    {
                        let st = state_entity.clone();
                        Rc::new(move |frac, cx| {
                            let val = 80.0 + frac.clamp(0.0, 1.0) * 270.0;
                            st.update(cx, |s, cx| {
                                s.update_karaoke_settings(|k| k.low_cut_hz = val, cx);
                            });
                        })
                    },
                ))
                .child(settings_slider_row(
                    "slider-karaoke-sideboost",
                    "Instrumental boost",
                    format!("{}%", (karaoke_cfg.side_boost * 100.0).round() as u32),
                    (karaoke_cfg.side_boost - 1.0) / 0.8,
                    slider_drag,
                    scale,
                    {
                        let st = state_entity.clone();
                        Rc::new(move |frac, cx| {
                            let val = 1.0 + frac.clamp(0.0, 1.0) * 0.8;
                            st.update(cx, |s, cx| {
                                s.update_karaoke_settings(|k| k.side_boost = val, cx);
                            });
                        })
                    },
                ));
        }
        KaraokeMethod::YtmInstrumental => {
            col = col
                .child(settings_slider_row(
                    "slider-karaoke-ytm-diff",
                    "Max duration mismatch",
                    format!("±{}s", karaoke_cfg.ytm_max_duration_diff_secs),
                    (karaoke_cfg.ytm_max_duration_diff_secs.saturating_sub(2) as f32) / 13.0,
                    slider_drag,
                    scale,
                    {
                        let st = state_entity.clone();
                        Rc::new(move |frac, cx| {
                            let val = (2.0 + frac.clamp(0.0, 1.0) * 13.0).round() as u32;
                            st.update(cx, |s, cx| {
                                s.update_karaoke_settings(
                                    |k| k.ytm_max_duration_diff_secs = val,
                                    cx,
                                );
                            });
                        })
                    },
                ))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(s(12.5, scale))
                                .text_color(theme::text_primary())
                                .child("Fallback DSP when no match"),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap(s(6.0, scale))
                                .children(KaraokeDspFallback::all().into_iter().map(|fb| {
                                    let active = karaoke_cfg.fallback_dsp == fb;
                                    let st = state_entity.clone();
                                    settings_pill(
                                        format!("karaoke-fb-{fb:?}"),
                                        fb.display_name(),
                                        active,
                                        scale,
                                        move |cx| {
                                            st.update(cx, |s, cx| {
                                                s.update_karaoke_settings(
                                                    |k| k.fallback_dsp = fb,
                                                    cx,
                                                );
                                            });
                                        },
                                    )
                                })),
                        ),
                );

            if let Some((matched_id, candidates)) = ytm_candidates
                && !candidates.is_empty()
            {
                col = col
                    .child(
                        div()
                            .text_size(s(12.0, scale))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text_primary())
                            .child("Instrumental candidates for current track"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(s(5.0, scale))
                            .children(candidates.into_iter().map(|cand| {
                                let is_cur = matched_id.as_deref() == Some(cand.id.as_str());
                                let label = format!(
                                    "{} • {} ({})",
                                    cand.title,
                                    cand.artist,
                                    crate::models::format_duration(cand.duration_secs)
                                );
                                let st = state_entity.clone();
                                let cand_click = cand.clone();
                                let id = SharedString::from(format!("ytm-cand-{}", cand.id));
                                let row = div()
                                    .id(id.clone())
                                    .w_full()
                                    .px(s(10.0, scale))
                                    .py(s(7.0, scale))
                                    .rounded(s(8.0, scale))
                                    .border_1()
                                    .border_color(if is_cur {
                                        theme::glass_rim_border()
                                    } else {
                                        theme::glass_border()
                                    })
                                    .cursor_pointer()
                                    .text_size(s(11.5, scale))
                                    .text_color(theme::text_primary())
                                    .truncate()
                                    .on_click(move |_, _, cx| {
                                        st.update(cx, |s, cx| {
                                            s.select_ytm_instrumental_candidate(
                                                cand_click.clone(),
                                                cx,
                                            );
                                        });
                                    })
                                    .child(label);
                                theme::apply_smooth_button_bg(
                                    row,
                                    id,
                                    is_cur,
                                    theme::glass_surface(),
                                    theme::active_pill(),
                                    theme::glass_surface_hover(),
                                )
                            })),
                    );
            }
        }
        KaraokeMethod::AiStemSeparation => {
            let size_label = ai_model_bytes
                .map(|b| format!("{:.1} MB", b as f64 / (1024.0 * 1024.0)))
                .unwrap_or_else(|| "Not downloaded".to_string());

            col = col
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
                        .gap(s(8.0, scale))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(s(2.0, scale))
                                        .child(
                                            div()
                                                .text_size(s(12.5, scale))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(theme::text_primary())
                                                .child("UVR-MDX-NET-Inst_HQ_3.onnx"),
                                        )
                                        .child(
                                            div()
                                                .text_size(s(11.0, scale))
                                                .text_color(theme::text_muted())
                                                .child(format!(
                                                    "Status: {} • Backend: {ai_backend_label}",
                                                    if ai_model_installed {
                                                        format!("Installed ({size_label})")
                                                    } else {
                                                        "Missing (downloads runtime + model)".to_string()
                                                    }
                                                )),
                                        ),
                                )
                                .child({
                                    let st = state_entity.clone();
                                    if ai_model_installed {
                                        settings_pill(
                                            "karaoke-ai-delete-model",
                                            "Delete Model",
                                            false,
                                            scale,
                                            move |cx| {
                                                st.update(cx, |s, cx| {
                                                    s.delete_ai_karaoke_model(cx);
                                                });
                                            },
                                        )
                                    } else if is_downloading_ai {
                                        settings_pill(
                                            "karaoke-ai-downloading",
                                            format!("{}%", (dl_progress * 100.0).round() as u32),
                                            true,
                                            scale,
                                            |_| {},
                                        )
                                    } else {
                                        settings_pill(
                                            "karaoke-ai-download-model",
                                            "Download (~70 MB)",
                                            true,
                                            scale,
                                            move |cx| {
                                                st.update(cx, |s, cx| {
                                                    s.download_ai_karaoke_model(cx);
                                                });
                                            },
                                        )
                                    }
                                }),
                        )
                        .when(is_downloading_ai, |card| {
                            card.child(
                                div()
                                    .w_full()
                                    .h(s(5.0, scale))
                                    .rounded(s(3.0, scale))
                                    .bg(theme::glass_border())
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .h_full()
                                            .w(relative(dl_progress.clamp(0.02, 1.0)))
                                            .bg(theme::text_primary()),
                                    ),
                            )
                        }),
                )
                .child(settings_toggle_row(
                    "karaoke-ai-preview-toggle",
                    "Instant DSP preview while separating",
                    "Play DSP vocal cancellation immediately until AI separation finishes.",
                    karaoke_cfg.ai_preview_dsp,
                    scale,
                    {
                        let st = state_entity.clone();
                        move |cx| {
                            st.update(cx, |s, cx| {
                                s.update_karaoke_settings(
                                    |k| k.ai_preview_dsp = !k.ai_preview_dsp,
                                    cx,
                                );
                            });
                        }
                    },
                ))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(s(12.5, scale))
                                .text_color(theme::text_primary())
                                .child("Preview DSP method"),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap(s(6.0, scale))
                                .children(KaraokeDspFallback::all().into_iter().map(|fb| {
                                    let active = karaoke_cfg.fallback_dsp == fb;
                                    let st = state_entity.clone();
                                    settings_pill(
                                        format!("karaoke-ai-fb-{fb:?}"),
                                        fb.display_name(),
                                        active,
                                        scale,
                                        move |cx| {
                                            st.update(cx, |s, cx| {
                                                s.update_karaoke_settings(
                                                    |k| k.fallback_dsp = fb,
                                                    cx,
                                                );
                                            });
                                        },
                                    )
                                })),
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
                                .text_size(s(12.0, scale))
                                .text_color(theme::text_secondary())
                                .child(format!("Cached separated tracks: {ai_stem_count}/8")),
                        )
                        .child({
                            let st = state_entity.clone();
                            settings_pill(
                                "karaoke-ai-clear-cache",
                                "Clear Stem Cache",
                                false,
                                scale,
                                move |cx| {
                                    st.update(cx, |s, cx| s.clear_ai_stem_cache(cx));
                                },
                            )
                        }),
                );
        }
    }

    col.into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_playlist_modal(
    state_entity: &Entity<EchoState>,
    view_handle: &Entity<EchoApp>,
    modal: &PlaylistModalState,
    palette: AmbientPalette,
    angle_deg: f32,
    scale: f32,
    viewport_width: f32,
    viewport_height: f32,
    cx: &App,
) -> AnyElement {
    let is_editing = modal.editing_id.is_some();
    let cover_img = modal
        .cover_url
        .as_deref()
        .and_then(|u| state_entity.read(cx).get_image(u));
    let has_cover = modal.cover_url.is_some();
    let box_w = s(440.0, scale).min(px((viewport_width - 32.0).max(280.0)));
    let max_h = px((viewport_height - 48.0).max(260.0));
    let corner_r = s(14.0, scale);
    let vh_backdrop = view_handle.clone();
    let vh_cancel = view_handle.clone();
    let vh_pick = view_handle.clone();
    let vh_clear = view_handle.clone();
    let vh_submit = view_handle.clone();

    div()
        .id("playlist-modal-backdrop")
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .bg(rgba(0x050508b8))
        .flex()
        .items_center()
        .justify_center()
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            cx.stop_propagation();
            vh_backdrop.update(cx, |app, cx| {
                app.playlist_modal = None;
                cx.notify();
            });
        })
        .child(
            div()
                .id("playlist-modal-card")
                .occlude()
                .relative()
                .w(box_w)
                .max_h(max_h)
                .rounded(corner_r)
                .border_1()
                .border_color(theme::glass_rim_border())
                .shadow(vec![theme::glass_shadow(scale)])
                .overflow_hidden()
                .p(s(22.0, scale))
                .flex()
                .flex_col()
                .gap(s(18.0, scale))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(theme::floating_glass_layers(palette, angle_deg, corner_r))
                .child(
                    div()
                        .text_size(s(20.0, scale))
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme::text_primary())
                        .child(if is_editing {
                            "Edit Playlist"
                        } else {
                            "New Playlist"
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(s(16.0, scale))
                        .child(
                            div()
                                .flex_none()
                                .size(s(92.0, scale))
                                .rounded(s(10.0, scale))
                                .bg(theme::glass_surface())
                                .border_1()
                                .border_color(theme::glass_border())
                                .overflow_hidden()
                                .flex()
                                .items_center()
                                .justify_center()
                                .when_some(cover_img, |el, render_img| {
                                    el.child(img(render_img).size_full().object_fit(ObjectFit::Cover))
                                })
                                .when(modal.cover_url.is_none(), |el| {
                                    el.child(
                                        svg()
                                            .path("icons/music-note.svg")
                                            .size(s(32.0, scale))
                                            .text_color(theme::text_muted()),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap(s(8.0, scale))
                                .child({
                                    let btn = div()
                                        .id("playlist-cover-pick")
                                        .px(s(14.0, scale))
                                        .py(s(8.0, scale))
                                        .rounded(s(8.0, scale))
                                        .border_1()
                                        .border_color(theme::glass_border())
                                        .cursor_pointer()
                                        .text_size(s(13.0, scale))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme::text_primary())
                                        .on_click(move |_, _, cx| {
                                            vh_pick.update(cx, |app, cx| {
                                                app.pick_playlist_cover(cx);
                                            });
                                        })
                                        .child("Choose Cover Image...");
                                    theme::apply_smooth_hover(
                                        btn,
                                        "playlist-cover-pick",
                                        theme::glass_surface(),
                                        theme::glass_surface_hover(),
                                    )
                                })
                                .when(has_cover, |col| {
                                    let btn = div()
                                        .id("playlist-cover-clear")
                                        .px(s(14.0, scale))
                                        .py(s(6.0, scale))
                                        .rounded(s(8.0, scale))
                                        .border_1()
                                        .border_color(theme::glass_border())
                                        .cursor_pointer()
                                        .text_size(s(12.0, scale))
                                        .text_color(theme::text_secondary())
                                        .on_click(move |_, _, cx| {
                                            vh_clear.update(cx, |app, cx| {
                                                if let Some(m) = app.playlist_modal.as_mut() {
                                                    m.cover_url = None;
                                                }
                                                cx.notify();
                                            });
                                        })
                                        .child("Remove Cover");
                                    col.child(theme::apply_smooth_hover(
                                        btn,
                                        "playlist-cover-clear",
                                        theme::glass_surface(),
                                        theme::glass_surface_hover(),
                                    ))
                                }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(s(6.0, scale))
                        .child(
                            div()
                                .text_size(s(13.0, scale))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_secondary())
                                .child("Playlist Name"),
                        )
                        .child(
                            div()
                                .h(s(40.0, scale))
                                .px(s(12.0, scale))
                                .rounded(s(8.0, scale))
                                .bg(theme::glass_surface())
                                .border_1()
                                .border_color(theme::glass_border())
                                .flex()
                                .items_center()
                                .child(modal.name_input.clone()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_end()
                        .gap(s(10.0, scale))
                        .child({
                            let btn = div()
                                .id("playlist-modal-cancel")
                                .px(s(16.0, scale))
                                .py(s(8.0, scale))
                                .rounded(s(8.0, scale))
                                .border_1()
                                .border_color(theme::glass_border())
                                .cursor_pointer()
                                .text_size(s(13.0, scale))
                                .text_color(theme::text_secondary())
                                .on_click(move |_, _, cx| {
                                    vh_cancel.update(cx, |app, cx| {
                                        app.playlist_modal = None;
                                        cx.notify();
                                    });
                                })
                                .child("Cancel");
                            theme::apply_smooth_hover(
                                btn,
                                "playlist-modal-cancel",
                                theme::glass_surface(),
                                theme::glass_surface_hover(),
                            )
                        })
                        .child({
                            let btn = div()
                                .id("playlist-modal-submit")
                                .px(s(18.0, scale))
                                .py(s(8.0, scale))
                                .rounded(s(8.0, scale))
                                .border_1()
                                .border_color(theme::glass_rim_border())
                                .cursor_pointer()
                                .text_size(s(13.0, scale))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text_primary())
                                .on_click(move |_, _, cx| {
                                    vh_submit.update(cx, |app, cx| {
                                        app.submit_playlist_modal(cx);
                                    });
                                })
                                .child(if is_editing { "Save" } else { "Create" });
                            theme::apply_smooth_hover(
                                btn,
                                "playlist-modal-submit",
                                theme::active_pill(),
                                theme::glass_surface_hover(),
                            )
                        }),
                ),
        )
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
