use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Bounds, Entity, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Pixels, Rgba, ScrollHandle, SharedString, StatefulInteractiveElement, Styled,
    canvas, div, relative, rgba,
};

use crate::models::{LoadState, RepeatMode, format_duration, format_millis};
use crate::state::EchoState;
use crate::ui::text_input::SearchInput;
use crate::ui::theme::{
    DEFAULT_SEEKBAR_COLOR, FONT_FAMILY, format_time_display, render_locked_time_text, s,
};

const BG_BLACK: u32 = 0x000000FF;
const SURFACE_PRIMARY: u32 = 0x0D0D0DFF;
const SURFACE_ELEVATED: u32 = 0x141414FF;
const SURFACE_HOVER: u32 = 0x1C1C1CFF;
const BORDER_SUBTLE: u32 = 0x242424FF;
const TEXT_PRIMARY: u32 = 0xFFFFFFFF;
const TEXT_SECONDARY: u32 = 0x9A9A9AFF;
const ACCENT_PURPLE: u32 = DEFAULT_SEEKBAR_COLOR;
const ACCENT_PURPLE_HOVER: u32 = 0x9177FFFF;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GameModeTab {
    #[default]
    Queue,
    Search,
    Saved,
}

fn c(hex: u32) -> Rgba {
    rgba(hex)
}

fn pointer_fraction(pos_x: Pixels, bounds: Bounds<Pixels>) -> f32 {
    let width = f32::from(bounds.size.width).max(1.0);
    let rel_x = (f32::from(pos_x) - f32::from(bounds.origin.x)) / width;
    rel_x.clamp(0.0, 1.0)
}

fn flat_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    active: bool,
    prominent: bool,
    scale: f32,
    on_click: impl Fn(&mut App) + 'static,
) -> AnyElement {
    let bg = if prominent {
        c(ACCENT_PURPLE)
    } else if active {
        c(SURFACE_ELEVATED)
    } else {
        c(SURFACE_PRIMARY)
    };
    let border = if prominent || active {
        c(ACCENT_PURPLE)
    } else {
        c(BORDER_SUBTLE)
    };
    let text_col = if prominent || active {
        c(TEXT_PRIMARY)
    } else {
        c(TEXT_SECONDARY)
    };
    let hover_bg = if prominent {
        c(ACCENT_PURPLE_HOVER)
    } else {
        c(SURFACE_HOVER)
    };

    div()
        .id(id.into())
        .px(s(10.0, scale))
        .py(s(6.0, scale))
        .rounded(s(6.0, scale))
        .bg(bg)
        .border_1()
        .border_color(border)
        .cursor_pointer()
        .text_size(s(12.0, scale))
        .font_weight(if prominent || active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(text_col)
        .hover(move |el| el.bg(hover_bg))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            on_click(cx);
        })
        .child(label.into())
        .into_any_element()
}

pub fn render_game_mode(
    state_entity: &Entity<EchoState>,
    active_tab: GameModeTab,
    scroll_handle: &ScrollHandle,
    seeker_bounds: &Rc<Cell<Option<Bounds<Pixels>>>>,
    search_input: &Entity<SearchInput>,
    on_select_tab: impl Fn(GameModeTab, &mut App) + Clone + 'static,
    cx: &App,
) -> AnyElement {
    let state = state_entity.read(cx);
    let scale = state.ui_scale;
    let current = state.current_track().cloned();
    let is_playing = state.is_playing;
    let is_buffering = state.is_buffering;
    let shuffle = state.shuffle;
    let repeat_mode = state.repeat_mode;
    let muted = state.muted;
    let volume = state.volume;
    let pos_ms = state.effective_position_ms();
    let dur_ms = state.duration_ms.max(1);
    let show_time_remaining = state.show_time_remaining;
    let progress = if current.is_some() {
        (pos_ms as f32 / dur_ms as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let has_track = current.is_some();

    let repeat_label = match repeat_mode {
        RepeatMode::Off => "RPT",
        RepeatMode::One => "RPT 1",
        RepeatMode::All => "RPT ALL",
    };

    let vol_pct = if muted {
        0
    } else {
        (volume * 100.0).round() as u32
    };

    let header = div()
        .w_full()
        .px(s(20.0, scale))
        .py(s(12.0, scale))
        .bg(c(SURFACE_PRIMARY))
        .border_b_1()
        .border_color(c(BORDER_SUBTLE))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(s(16.0, scale))
        .child(
            div()
                .flex_none()
                .flex()
                .flex_row()
                .items_center()
                .gap(s(10.0, scale))
                .child(
                    div()
                        .text_size(s(16.0, scale))
                        .font_weight(FontWeight::BOLD)
                        .text_color(c(TEXT_PRIMARY))
                        .child("ECHO"),
                )
                .child(
                    div()
                        .px(s(8.0, scale))
                        .py(s(3.0, scale))
                        .rounded(s(999.0, scale))
                        .bg(c(SURFACE_ELEVATED))
                        .border_1()
                        .border_color(c(ACCENT_PURPLE))
                        .text_size(s(10.5, scale))
                        .font_weight(FontWeight::BOLD)
                        .text_color(c(ACCENT_PURPLE))
                        .child("GAME MODE"),
                ),
        )
        .child(
            div()
                .flex_none()
                .flex()
                .flex_row()
                .items_center()
                .gap(s(8.0, scale))
                .child(flat_button(
                    "gm-tab-queue",
                    "Queue",
                    active_tab == GameModeTab::Queue,
                    false,
                    scale,
                    {
                        let cb = on_select_tab.clone();
                        move |cx| cb(GameModeTab::Queue, cx)
                    },
                ))
                .child(flat_button(
                    "gm-tab-search",
                    "Search",
                    active_tab == GameModeTab::Search,
                    false,
                    scale,
                    {
                        let cb = on_select_tab.clone();
                        move |cx| cb(GameModeTab::Search, cx)
                    },
                ))
                .child(flat_button(
                    "gm-tab-saved",
                    "Saved",
                    active_tab == GameModeTab::Saved,
                    false,
                    scale,
                    move |cx| on_select_tab(GameModeTab::Saved, cx),
                )),
        )
        .child({
            let st = state_entity.clone();
            flat_button(
                "gm-exit-btn",
                "Exit Game Mode (Ctrl+Shift+G)",
                true,
                false,
                scale,
                move |cx| {
                    st.update(cx, |s, cx| s.set_game_mode(false, cx));
                },
            )
        });

    let bounds_capture = seeker_bounds.clone();
    let bounds_click = seeker_bounds.clone();
    let st_seek = state_entity.clone();

    let now_playing_strip = div()
        .w_full()
        .px(s(20.0, scale))
        .py(s(14.0, scale))
        .bg(c(SURFACE_PRIMARY))
        .border_b_1()
        .border_color(c(BORDER_SUBTLE))
        .flex()
        .flex_col()
        .gap(s(12.0, scale))
        .child(
            div()
                .w_full()
                .min_w_0()
                .overflow_hidden()
                .flex()
                .flex_col()
                .gap(s(3.0, scale))
                .child(
                    div()
                        .text_size(s(16.0, scale))
                        .font_weight(FontWeight::BOLD)
                        .text_color(if has_track {
                            c(TEXT_PRIMARY)
                        } else {
                            c(TEXT_SECONDARY)
                        })
                        .truncate()
                        .child(
                            current
                                .as_ref()
                                .map(|t| t.title.clone())
                                .unwrap_or_else(|| "No track playing".to_string()),
                        ),
                )
                .child(
                    div()
                        .text_size(s(12.5, scale))
                        .text_color(c(TEXT_SECONDARY))
                        .truncate()
                        .child(match &current {
                            Some(t) => match &t.album {
                                Some(album) if !album.trim().is_empty() => {
                                    format!("{} · {}", t.artist, album)
                                }
                                _ => t.artist.clone(),
                            },
                            None => "Select a song from Queue, Search, or Saved".to_string(),
                        }),
                ),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(s(12.0, scale))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(s(6.0, scale))
                        .child({
                            let st = state_entity.clone();
                            flat_button("gm-shuffle", "SHF", shuffle, false, scale, move |cx| {
                                st.update(cx, |s, cx| s.toggle_shuffle(cx));
                            })
                        })
                        .child({
                            let st = state_entity.clone();
                            flat_button("gm-prev", "<<", false, false, scale, move |cx| {
                                st.update(cx, |s, cx| s.prev_track(cx));
                            })
                        })
                        .child({
                            let st = state_entity.clone();
                            flat_button(
                                "gm-play-pause",
                                if is_playing { "Pause" } else { "Play" },
                                is_playing,
                                true,
                                scale,
                                move |cx| {
                                    st.update(cx, |s, cx| s.toggle_play_pause(cx));
                                },
                            )
                        })
                        .child({
                            let st = state_entity.clone();
                            flat_button("gm-next", ">>", false, false, scale, move |cx| {
                                st.update(cx, |s, cx| s.next_track(cx));
                            })
                        })
                        .child({
                            let st = state_entity.clone();
                            flat_button(
                                "gm-repeat",
                                repeat_label,
                                repeat_mode != RepeatMode::Off,
                                false,
                                scale,
                                move |cx| {
                                    st.update(cx, |s, cx| s.cycle_repeat(cx));
                                },
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(s(6.0, scale))
                        .child({
                            let st = state_entity.clone();
                            flat_button(
                                "gm-mute",
                                if muted { "Unmute" } else { "Mute" },
                                muted,
                                false,
                                scale,
                                move |cx| {
                                    st.update(cx, |s, cx| s.toggle_mute(cx));
                                },
                            )
                        })
                        .child({
                            let st = state_entity.clone();
                            flat_button("gm-vol-down", "-", false, false, scale, move |cx| {
                                st.update(cx, |s, cx| {
                                    let next = (s.volume - 0.05).max(0.0);
                                    s.set_volume(next, cx);
                                });
                            })
                        })
                        .child(
                            div()
                                .min_w(s(42.0, scale))
                                .text_center()
                                .text_size(s(12.0, scale))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if muted {
                                    c(TEXT_SECONDARY)
                                } else {
                                    c(TEXT_PRIMARY)
                                })
                                .child(format!("{vol_pct}%")),
                        )
                        .child({
                            let st = state_entity.clone();
                            flat_button("gm-vol-up", "+", false, false, scale, move |cx| {
                                st.update(cx, |s, cx| {
                                    let next = (s.volume + 0.05).min(1.0);
                                    s.set_volume(next, cx);
                                });
                            })
                        }),
                ),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .gap(s(10.0, scale))
                .child({
                    let st_time = state_entity.clone();
                    let time_label = if has_track {
                        if is_buffering {
                            "...".to_string()
                        } else {
                            format_time_display(pos_ms, dur_ms, show_time_remaining)
                        }
                    } else {
                        "00:00".to_string()
                    };
                    div()
                        .id("gm-time-toggle")
                        .flex_none()
                        .min_w(s(50.0, scale))
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            st_time.update(cx, |s, cx| s.toggle_time_remaining(cx));
                        })
                        .child(render_locked_time_text(
                            &time_label,
                            11.5,
                            scale,
                            c(TEXT_SECONDARY),
                        ))
                })
                .child(
                    div()
                        .id("gm-seeker-hit")
                        .flex_1()
                        .h(s(18.0, scale))
                        .relative()
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, move |event, _, cx| {
                            cx.stop_propagation();
                            if !has_track {
                                return;
                            }
                            if let Some(bounds) = bounds_click.get() {
                                let frac = pointer_fraction(event.position.x, bounds);
                                st_seek.update(cx, |s, cx| {
                                    let target_ms = (s.duration_ms as f32 * frac) as u64;
                                    s.seek_to(Duration::from_millis(target_ms), cx);
                                });
                            }
                        })
                        .child(
                            div()
                                .w_full()
                                .h(s(6.0, scale))
                                .rounded(s(3.0, scale))
                                .bg(c(SURFACE_ELEVATED))
                                .border_1()
                                .border_color(c(BORDER_SUBTLE))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(progress))
                                        .bg(c(ACCENT_PURPLE)),
                                ),
                        )
                        .child(
                            canvas(
                                move |bounds, _, _| {
                                    bounds_capture.set(Some(bounds));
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
                        .flex_none()
                        .min_w(s(44.0, scale))
                        .flex()
                        .justify_end()
                        .child(render_locked_time_text(
                            &if has_track {
                                format_millis(dur_ms)
                            } else {
                                "00:00".to_string()
                            },
                            11.5,
                            scale,
                            c(TEXT_SECONDARY),
                        )),
                ),
        );

    let body = match active_tab {
        GameModeTab::Queue => render_queue_tab(state_entity, scale, cx),
        GameModeTab::Search => render_search_tab(state_entity, search_input, scale, cx),
        GameModeTab::Saved => render_saved_tab(state_entity, scale, cx),
    };

    div()
        .size_full()
        .bg(c(BG_BLACK))
        .font_family(FONT_FAMILY)
        .text_color(c(TEXT_PRIMARY))
        .flex()
        .flex_col()
        .child(header)
        .child(now_playing_strip)
        .child(
            div()
                .id("game-mode-body-scroll")
                .flex_1()
                .min_h_0()
                .w_full()
                .track_scroll(scroll_handle)
                .overflow_y_scroll()
                .p(s(20.0, scale))
                .child(body),
        )
        .into_any_element()
}

fn render_track_row(
    id: SharedString,
    leading: String,
    title: String,
    subtitle: String,
    duration: String,
    active: bool,
    scale: f32,
    on_click: impl Fn(&mut App) + 'static,
) -> AnyElement {
    div()
        .id(id)
        .w_full()
        .px(s(12.0, scale))
        .py(s(9.0, scale))
        .rounded(s(6.0, scale))
        .bg(if active {
            c(SURFACE_ELEVATED)
        } else {
            c(SURFACE_PRIMARY)
        })
        .border_1()
        .border_color(if active {
            c(ACCENT_PURPLE)
        } else {
            c(BORDER_SUBTLE)
        })
        .cursor_pointer()
        .hover(|el| el.bg(c(SURFACE_HOVER)))
        .flex()
        .flex_row()
        .items_center()
        .gap(s(12.0, scale))
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            on_click(cx);
        })
        .child(
            div()
                .flex_none()
                .min_w(s(28.0, scale))
                .text_size(s(12.0, scale))
                .font_weight(if active {
                    FontWeight::BOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if active {
                    c(ACCENT_PURPLE)
                } else {
                    c(TEXT_SECONDARY)
                })
                .child(leading),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .flex()
                .flex_row()
                .items_center()
                .gap(s(10.0, scale))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .child(
                            div()
                                .text_size(s(13.0, scale))
                                .font_weight(if active {
                                    FontWeight::BOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(if active {
                                    c(ACCENT_PURPLE)
                                } else {
                                    c(TEXT_PRIMARY)
                                })
                                .truncate()
                                .child(title),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .child(
                            div()
                                .text_size(s(12.0, scale))
                                .text_color(c(TEXT_SECONDARY))
                                .truncate()
                                .child(subtitle),
                        ),
                ),
        )
        .child(
            div()
                .flex_none()
                .text_size(s(12.0, scale))
                .text_color(c(TEXT_SECONDARY))
                .child(duration),
        )
        .into_any_element()
}

fn render_queue_tab(state_entity: &Entity<EchoState>, scale: f32, cx: &App) -> AnyElement {
    let state = state_entity.read(cx);
    let tracks = &state.queue.tracks;
    let current_idx = state.queue.current_index;

    if tracks.is_empty() {
        return div()
            .w_full()
            .p(s(16.0, scale))
            .rounded(s(6.0, scale))
            .bg(c(SURFACE_PRIMARY))
            .border_1()
            .border_color(c(BORDER_SUBTLE))
            .text_size(s(13.0, scale))
            .text_color(c(TEXT_SECONDARY))
            .child("Queue is empty. Use Search or Saved to start playback.")
            .into_any_element();
    }

    let mut list = div().w_full().flex().flex_col().gap(s(6.0, scale));
    for (idx, track) in tracks.iter().enumerate() {
        let is_current = current_idx == Some(idx);
        let st = state_entity.clone();
        list = list.child(render_track_row(
            SharedString::from(format!("gm-queue-row-{idx}")),
            format!("{}.", idx + 1),
            track.title.clone(),
            track.artist.clone(),
            format_duration(track.duration_secs),
            is_current,
            scale,
            move |cx| {
                st.update(cx, |s, cx| s.jump_queue(idx, cx));
            },
        ));
    }

    list.into_any_element()
}

fn render_search_tab(
    state_entity: &Entity<EchoState>,
    search_input: &Entity<SearchInput>,
    scale: f32,
    cx: &App,
) -> AnyElement {
    let state = state_entity.read(cx);
    let active_results = if state.search_query == state.live_search_query
        && !matches!(state.search_results, LoadState::Idle)
    {
        &state.search_results
    } else if !matches!(state.live_search_results, LoadState::Idle) {
        &state.live_search_results
    } else {
        &state.search_results
    };

    let mut col = div().w_full().flex().flex_col().gap(s(12.0, scale)).child(
        div()
            .w_full()
            .p(s(6.0, scale))
            .rounded(s(8.0, scale))
            .bg(c(SURFACE_ELEVATED))
            .border_1()
            .border_color(c(BORDER_SUBTLE))
            .child(search_input.clone()),
    );

    match active_results {
        LoadState::Idle => {
            col = col.child(
                div()
                    .w_full()
                    .p(s(16.0, scale))
                    .rounded(s(6.0, scale))
                    .bg(c(SURFACE_PRIMARY))
                    .border_1()
                    .border_color(c(BORDER_SUBTLE))
                    .text_size(s(13.0, scale))
                    .text_color(c(TEXT_SECONDARY))
                    .child("Type to search for songs (Ctrl+F to focus)."),
            );
        }
        LoadState::Loading => {
            col = col.child(
                div()
                    .w_full()
                    .p(s(16.0, scale))
                    .rounded(s(6.0, scale))
                    .bg(c(SURFACE_PRIMARY))
                    .border_1()
                    .border_color(c(BORDER_SUBTLE))
                    .text_size(s(13.0, scale))
                    .text_color(c(TEXT_SECONDARY))
                    .child("Searching..."),
            );
        }
        LoadState::Error(err) => {
            col = col.child(
                div()
                    .w_full()
                    .p(s(16.0, scale))
                    .rounded(s(6.0, scale))
                    .bg(c(SURFACE_PRIMARY))
                    .border_1()
                    .border_color(c(0xFF5555FF))
                    .text_size(s(13.0, scale))
                    .text_color(c(TEXT_PRIMARY))
                    .child(format!("Search failed: {err}")),
            );
        }
        LoadState::Loaded(results) => {
            if results.songs.is_empty() && results.videos.is_empty() {
                col = col.child(
                    div()
                        .w_full()
                        .p(s(16.0, scale))
                        .rounded(s(6.0, scale))
                        .bg(c(SURFACE_PRIMARY))
                        .border_1()
                        .border_color(c(BORDER_SUBTLE))
                        .text_size(s(13.0, scale))
                        .text_color(c(TEXT_SECONDARY))
                        .child("No matching songs or videos found."),
                );
            } else {
                let current_id = state.current_track().map(|t| t.id.as_str());
                let mut rows = div().w_full().flex().flex_col().gap(s(6.0, scale));
                if !results.songs.is_empty() {
                    if !results.videos.is_empty() {
                        rows = rows.child(
                            div()
                                .text_size(s(11.0, scale))
                                .font_weight(FontWeight::BOLD)
                                .text_color(c(TEXT_SECONDARY))
                                .child("SONGS"),
                        );
                    }
                    for (idx, track) in results.songs.iter().enumerate() {
                        let is_current = current_id == Some(track.id.as_str());
                        let st = state_entity.clone();
                        let tr = track.clone();
                        rows = rows.child(render_track_row(
                            SharedString::from(format!("gm-search-song-{idx}")),
                            format!("{}.", idx + 1),
                            track.title.clone(),
                            track.artist.clone(),
                            format_duration(track.duration_secs),
                            is_current,
                            scale,
                            move |cx| {
                                st.update(cx, |s, cx| s.play_track_with_radio(tr.clone(), cx));
                            },
                        ));
                    }
                }
                if !results.videos.is_empty() {
                    rows = rows.child(
                        div()
                            .mt(if results.songs.is_empty() {
                                s(0.0, scale)
                            } else {
                                s(8.0, scale)
                            })
                            .text_size(s(11.0, scale))
                            .font_weight(FontWeight::BOLD)
                            .text_color(c(TEXT_SECONDARY))
                            .child("VIDEOS"),
                    );
                    for (idx, track) in results.videos.iter().enumerate() {
                        let is_current = current_id == Some(track.id.as_str());
                        let st = state_entity.clone();
                        let tr = track.clone();
                        rows = rows.child(render_track_row(
                            SharedString::from(format!("gm-search-video-{idx}")),
                            format!("{}.", idx + 1),
                            track.title.clone(),
                            track.artist.clone(),
                            format_duration(track.duration_secs),
                            is_current,
                            scale,
                            move |cx| {
                                st.update(cx, |s, cx| s.play_track_with_radio(tr.clone(), cx));
                            },
                        ));
                    }
                }
                col = col.child(rows);
            }
        }
    }

    col.into_any_element()
}

fn render_saved_tab(state_entity: &Entity<EchoState>, scale: f32, cx: &App) -> AnyElement {
    let state = state_entity.read(cx);
    let playlists = &state.custom_playlists;
    let saved_tracks = &state.saved_tracks;
    let current_id = state.current_track().map(|t| t.id.as_str());

    let mut col = div().w_full().flex().flex_col().gap(s(16.0, scale));

    col = col.child(
        div()
            .text_size(s(12.0, scale))
            .font_weight(FontWeight::BOLD)
            .text_color(c(TEXT_SECONDARY))
            .child("PLAYLISTS"),
    );

    if playlists.is_empty() {
        col = col.child(
            div()
                .w_full()
                .p(s(12.0, scale))
                .rounded(s(6.0, scale))
                .bg(c(SURFACE_PRIMARY))
                .border_1()
                .border_color(c(BORDER_SUBTLE))
                .text_size(s(12.5, scale))
                .text_color(c(TEXT_SECONDARY))
                .child("No custom playlists."),
        );
    } else {
        let mut pl_list = div().w_full().flex().flex_col().gap(s(6.0, scale));
        for (idx, pl) in playlists.iter().enumerate() {
            let st = state_entity.clone();
            let pl_id = pl.id.clone();
            let count = pl.tracks.len();
            let count_label = format!("{count} {}", if count == 1 { "song" } else { "songs" });
            pl_list = pl_list.child(render_track_row(
                SharedString::from(format!("gm-saved-pl-{idx}")),
                "PL".to_string(),
                pl.name.clone(),
                count_label,
                "Play".to_string(),
                false,
                scale,
                move |cx| {
                    st.update(cx, |s, cx| s.play_custom_playlist(&pl_id, 0, cx));
                },
            ));
        }
        col = col.child(pl_list);
    }

    col = col.child(
        div()
            .text_size(s(12.0, scale))
            .font_weight(FontWeight::BOLD)
            .text_color(c(TEXT_SECONDARY))
            .child("SAVED SONGS"),
    );

    if saved_tracks.is_empty() {
        col = col.child(
            div()
                .w_full()
                .p(s(12.0, scale))
                .rounded(s(6.0, scale))
                .bg(c(SURFACE_PRIMARY))
                .border_1()
                .border_color(c(BORDER_SUBTLE))
                .text_size(s(12.5, scale))
                .text_color(c(TEXT_SECONDARY))
                .child("No saved tracks yet."),
        );
    } else {
        let all_saved = saved_tracks.clone();
        let mut tr_list = div().w_full().flex().flex_col().gap(s(6.0, scale));
        for (idx, track) in saved_tracks.iter().enumerate() {
            let is_current = current_id == Some(track.id.as_str());
            let st = state_entity.clone();
            let tracks_vec = all_saved.clone();
            tr_list = tr_list.child(render_track_row(
                SharedString::from(format!("gm-saved-track-{idx}")),
                format!("{}.", idx + 1),
                track.title.clone(),
                track.artist.clone(),
                format_duration(track.duration_secs),
                is_current,
                scale,
                move |cx| {
                    st.update(cx, |s, cx| {
                        s.play_playlist_tracks_at(tracks_vec.clone(), idx, cx);
                    });
                },
            ));
        }
        col = col.child(tr_list);
    }

    col.into_any_element()
}
