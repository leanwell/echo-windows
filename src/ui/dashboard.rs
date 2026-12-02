use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Entity, FontWeight, InteractiveElement, IntoElement, ObjectFit, ParentElement,
    Pixels, SharedString, StatefulInteractiveElement, Styled, StyledImage as _, Window, div, img,
    px, relative, svg,
};

use crate::models::{AlbumItem, ArtistItem, LoadState, Route, Track, format_duration};
use crate::state::EchoState;
use crate::ui::carousel::{
    CardHoverState, CarouselCardData, CarouselScrollState, ContextMenuItem, ContextMenuRequest,
    HoverCardFn, OpenContextMenuFn, SectionStatus, render_carousel_section, render_grid_section,
};
use crate::ui::theme::{self, s};

pub struct DashboardScrollHandles {
    pub search_albums: CarouselScrollState,
    pub search_playlists: CarouselScrollState,
    pub search_artists: CarouselScrollState,
}

impl DashboardScrollHandles {
    pub fn new() -> Self {
        Self {
            search_albums: CarouselScrollState::new(),
            search_playlists: CarouselScrollState::new(),
            search_artists: CarouselScrollState::new(),
        }
    }
}

pub fn render_dashboard(
    state_entity: &Entity<EchoState>,
    handles: &DashboardScrollHandles,
    hover_state: &CardHoverState,
    on_hover_card: &HoverCardFn,
    on_open_menu: OpenContextMenuFn,
    window: &Window,
    cx: &mut App,
) -> AnyElement {
    let route = {
        let state = state_entity.read(cx);
        match &state.route {
            Route::Expanded(_) => state.previous_dashboard_route.clone(),
            other => other.clone(),
        }
    };
    let vp_w = window.viewport_size().width;
    match route {
        Route::Home => render_home(
            state_entity,
            vp_w,
            hover_state,
            on_hover_card,
            on_open_menu,
            cx,
        ),
        Route::Discover => render_discover(
            state_entity,
            vp_w,
            hover_state,
            on_hover_card,
            on_open_menu,
            cx,
        ),
        Route::Saved => render_saved(
            state_entity,
            vp_w,
            hover_state,
            on_hover_card,
            on_open_menu,
            cx,
        ),
        Route::Search => render_search(
            state_entity,
            vp_w,
            handles,
            hover_state,
            on_hover_card,
            on_open_menu,
            cx,
        ),
        Route::CollectionDetail(album) => {
            render_collection_detail(state_entity, vp_w, album, on_open_menu, cx)
        }
        Route::Expanded(_) => div().into_any_element(),
    }
}

fn render_home(
    state_entity: &Entity<EchoState>,
    viewport_width: Pixels,
    hover_state: &CardHoverState,
    on_hover_card: &HoverCardFn,
    on_open_menu: OpenContextMenuFn,
    cx: &mut App,
) -> AnyElement {
    let state = state_entity.read(cx);
    let scale = state.ui_scale;

    let picks_status = match &state.home_picks {
        LoadState::Idle | LoadState::Loading => SectionStatus::Loading,
        LoadState::Error(msg) => SectionStatus::Error {
            message: msg.as_str(),
            on_retry: {
                let entity = state_entity.clone();
                Box::new(move |cx| entity.update(cx, |s, cx| s.load_home(cx)))
            },
        },
        LoadState::Loaded(tracks) => {
            if tracks.is_empty() {
                SectionStatus::Empty("No chart tracks returned yet.")
            } else {
                let cards = tracks
                    .iter()
                    .map(|track| track_to_card(state_entity, track, &on_open_menu, cx))
                    .collect();
                SectionStatus::Ready(cards)
            }
        }
    };

    let playlists_status = match &state.home_playlists {
        LoadState::Idle | LoadState::Loading => SectionStatus::Loading,
        LoadState::Error(msg) => SectionStatus::Error {
            message: msg.as_str(),
            on_retry: {
                let entity = state_entity.clone();
                Box::new(move |cx| entity.update(cx, |s, cx| s.load_home(cx)))
            },
        },
        LoadState::Loaded(playlists) => {
            if playlists.is_empty() {
                SectionStatus::Empty("No playlists available right now.")
            } else {
                let cards = playlists
                    .iter()
                    .map(|album| album_to_card(state_entity, album, &on_open_menu, cx))
                    .collect();
                SectionStatus::Ready(cards)
            }
        }
    };

    let pad_x = if f32::from(viewport_width) < 700.0 {
        px(16.0)
    } else {
        s(33.0, scale)
    };

    div()
        .id("home-scroll")
        .flex_1()
        .w_full()
        .overflow_y_scroll()
        .px(pad_x)
        .py(s(28.0, scale))
        .flex()
        .flex_col()
        .gap(s(36.0, scale))
        .child(render_grid_section(
            "home-picks",
            "Your Top Picks",
            viewport_width,
            hover_state,
            on_hover_card,
            picks_status,
            scale,
        ))
        .child(render_grid_section(
            "home-playlists",
            "Your Top Playlist",
            viewport_width,
            hover_state,
            on_hover_card,
            playlists_status,
            scale,
        ))
        .into_any_element()
}

fn render_discover(
    state_entity: &Entity<EchoState>,
    viewport_width: Pixels,
    hover_state: &CardHoverState,
    on_hover_card: &HoverCardFn,
    on_open_menu: OpenContextMenuFn,
    cx: &mut App,
) -> AnyElement {
    let state = state_entity.read(cx);
    let scale = state.ui_scale;

    let latest_status = match &state.discover_latest {
        LoadState::Idle | LoadState::Loading => SectionStatus::Loading,
        LoadState::Error(msg) => SectionStatus::Error {
            message: msg.as_str(),
            on_retry: {
                let entity = state_entity.clone();
                Box::new(move |cx| entity.update(cx, |s, cx| s.load_discover(cx)))
            },
        },
        LoadState::Loaded(albums) => {
            if albums.is_empty() {
                SectionStatus::Empty("No new releases returned.")
            } else {
                let cards = albums
                    .iter()
                    .map(|album| album_to_card(state_entity, album, &on_open_menu, cx))
                    .collect();
                SectionStatus::Ready(cards)
            }
        }
    };

    let artists_status = match &state.discover_artists {
        LoadState::Idle | LoadState::Loading => SectionStatus::Loading,
        LoadState::Error(msg) => SectionStatus::Error {
            message: msg.as_str(),
            on_retry: {
                let entity = state_entity.clone();
                Box::new(move |cx| entity.update(cx, |s, cx| s.load_discover(cx)))
            },
        },
        LoadState::Loaded(artists) => {
            if artists.is_empty() {
                SectionStatus::Empty("No featured artists returned.")
            } else {
                let cards = artists
                    .iter()
                    .map(|artist| artist_to_card(state_entity, artist, cx))
                    .collect();
                SectionStatus::Ready(cards)
            }
        }
    };

    let pad_x = if f32::from(viewport_width) < 700.0 {
        px(16.0)
    } else {
        s(33.0, scale)
    };

    div()
        .id("discover-scroll")
        .flex_1()
        .w_full()
        .overflow_y_scroll()
        .px(pad_x)
        .py(s(28.0, scale))
        .flex()
        .flex_col()
        .gap(s(36.0, scale))
        .child(render_grid_section(
            "discover-latest",
            "Discover Latest",
            viewport_width,
            hover_state,
            on_hover_card,
            latest_status,
            scale,
        ))
        .child(render_grid_section(
            "discover-artists",
            "Discover Artist",
            viewport_width,
            hover_state,
            on_hover_card,
            artists_status,
            scale,
        ))
        .into_any_element()
}

fn render_saved(
    state_entity: &Entity<EchoState>,
    viewport_width: Pixels,
    hover_state: &CardHoverState,
    on_hover_card: &HoverCardFn,
    on_open_menu: OpenContextMenuFn,
    cx: &mut App,
) -> AnyElement {
    let state = state_entity.read(cx);
    let scale = state.ui_scale;

    let songs_status = if state.saved_tracks.is_empty() {
        SectionStatus::Empty("No saved songs yet. Use Save on any song card or in the player bar.")
    } else {
        let cards = state
            .saved_tracks
            .iter()
            .map(|track| track_to_card(state_entity, track, &on_open_menu, cx))
            .collect();
        SectionStatus::Ready(cards)
    };

    let albums_status = if state.saved_albums.is_empty() {
        SectionStatus::Empty("No saved albums yet. Use Save on any album or playlist.")
    } else {
        let cards = state
            .saved_albums
            .iter()
            .map(|album| album_to_card(state_entity, album, &on_open_menu, cx))
            .collect();
        SectionStatus::Ready(cards)
    };

    let pad_x = if f32::from(viewport_width) < 700.0 {
        px(16.0)
    } else {
        s(33.0, scale)
    };

    div()
        .id("saved-scroll")
        .flex_1()
        .w_full()
        .overflow_y_scroll()
        .px(pad_x)
        .py(s(28.0, scale))
        .flex()
        .flex_col()
        .gap(s(36.0, scale))
        .child(render_grid_section(
            "saved-songs",
            "Saved Songs",
            viewport_width,
            hover_state,
            on_hover_card,
            songs_status,
            scale,
        ))
        .child(render_grid_section(
            "saved-albums",
            "Saved Albums",
            viewport_width,
            hover_state,
            on_hover_card,
            albums_status,
            scale,
        ))
        .into_any_element()
}

fn render_search(
    state_entity: &Entity<EchoState>,
    viewport_width: Pixels,
    handles: &DashboardScrollHandles,
    hover_state: &CardHoverState,
    on_hover_card: &HoverCardFn,
    on_open_menu: OpenContextMenuFn,
    cx: &mut App,
) -> AnyElement {
    let state = state_entity.read(cx);
    let scale = state.ui_scale;
    let query = state.search_query.clone();

    let body: AnyElement = match &state.search_results {
        LoadState::Idle => div()
            .text_size(s(16.0, scale))
            .text_color(theme::text_secondary())
            .child("Type a song, album, or artist in the search bar and press Enter.")
            .into_any_element(),
        LoadState::Loading => div()
            .flex()
            .flex_col()
            .gap(s(12.0, scale))
            .children((0..5).map(|i| {
                div()
                    .id(SharedString::from(format!("search-skel-{i}")))
                    .h(s(64.0, scale))
                    .w_full()
                    .rounded(s(8.0, scale))
                    .bg(theme::glass_surface())
                    .border_1()
                    .border_color(theme::glass_border())
            }))
            .into_any_element(),
        LoadState::Error(msg) => div()
            .p(s(20.0, scale))
            .rounded(s(10.0, scale))
            .bg(theme::glass_surface())
            .border_1()
            .border_color(theme::error_border())
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(s(15.0, scale))
                    .text_color(theme::text_primary())
                    .child(msg.clone()),
            )
            .child(
                div()
                    .id("search-retry-btn")
                    .px(s(16.0, scale))
                    .py(s(8.0, scale))
                    .rounded(s(16.0, scale))
                    .bg(theme::active_pill())
                    .cursor_pointer()
                    .text_size(s(14.0, scale))
                    .text_color(theme::text_primary())
                    .on_click({
                        let entity = state_entity.clone();
                        let q = query.clone();
                        move |_, _, cx| entity.update(cx, |s, cx| s.submit_search(q.clone(), cx))
                    })
                    .child("Retry"),
            )
            .into_any_element(),
        LoadState::Loaded(res) => {
            if res.songs.is_empty() && res.albums.is_empty() && res.artists.is_empty() {
                div()
                    .p(s(28.0, scale))
                    .rounded(s(10.0, scale))
                    .bg(theme::glass_surface())
                    .border_1()
                    .border_color(theme::glass_border())
                    .text_size(s(16.0, scale))
                    .text_color(theme::text_secondary())
                    .child(format!("No YouTube Music results found for \"{query}\"."))
                    .into_any_element()
            } else {
                let songs_block = div()
                    .flex()
                    .flex_col()
                    .gap(s(12.0, scale))
                    .child(
                        div()
                            .text_size(s(26.0, scale))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::text_primary())
                            .child("Songs"),
                    )
                    .children(res.songs.iter().take(10).enumerate().map(|(idx, track)| {
                        render_track_row(
                            "search-song",
                            state_entity,
                            &res.songs,
                            idx,
                            track,
                            true,
                            &on_open_menu,
                            scale,
                            cx,
                        )
                    }));

                let album_cards: Vec<CarouselCardData> = res
                    .albums
                    .iter()
                    .filter(|a| !a.is_playlist)
                    .map(|a| album_to_card(state_entity, a, &on_open_menu, cx))
                    .collect();

                let playlist_cards: Vec<CarouselCardData> = res
                    .albums
                    .iter()
                    .filter(|a| a.is_playlist)
                    .map(|a| album_to_card(state_entity, a, &on_open_menu, cx))
                    .collect();

                let artist_cards: Vec<CarouselCardData> = res
                    .artists
                    .iter()
                    .map(|artist| artist_to_card(state_entity, artist, cx))
                    .collect();

                div()
                    .flex()
                    .flex_col()
                    .gap(s(32.0, scale))
                    .when(!res.songs.is_empty(), |el| el.child(songs_block))
                    .when(!album_cards.is_empty(), |el| {
                        el.child(render_carousel_section(
                            "search-albums",
                            "Albums",
                            &handles.search_albums,
                            hover_state,
                            on_hover_card,
                            SectionStatus::Ready(album_cards),
                            scale,
                        ))
                    })
                    .when(!playlist_cards.is_empty(), |el| {
                        el.child(render_carousel_section(
                            "search-playlists",
                            "Playlists",
                            &handles.search_playlists,
                            hover_state,
                            on_hover_card,
                            SectionStatus::Ready(playlist_cards),
                            scale,
                        ))
                    })
                    .when(!artist_cards.is_empty(), |el| {
                        el.child(render_carousel_section(
                            "search-artists",
                            "Artists",
                            &handles.search_artists,
                            hover_state,
                            on_hover_card,
                            SectionStatus::Ready(artist_cards),
                            scale,
                        ))
                    })
                    .into_any_element()
            }
        }
    };

    let vp_w_f = f32::from(viewport_width);
    let compact = vp_w_f < 680.0;
    let pad_x = if vp_w_f < 700.0 {
        px(16.0)
    } else {
        s(33.0, scale)
    };

    div()
        .id("search-scroll")
        .flex_1()
        .w_full()
        .overflow_y_scroll()
        .px(pad_x)
        .py(s(28.0, scale))
        .flex()
        .flex_col()
        .gap(s(24.0, scale))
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
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(if compact {
                            s(22.0, scale)
                        } else {
                            s(30.0, scale)
                        })
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme::text_primary())
                        .child(if query.is_empty() {
                            "Search".to_string()
                        } else {
                            format!("Results for \"{query}\"")
                        }),
                )
                .child({
                    let btn = div()
                        .id("search-back-btn")
                        .flex_none()
                        .px(if compact {
                            s(12.0, scale)
                        } else {
                            s(16.0, scale)
                        })
                        .py(if compact {
                            s(6.0, scale)
                        } else {
                            s(8.0, scale)
                        })
                        .rounded(s(18.0, scale))
                        .border_1()
                        .border_color(theme::glass_border())
                        .cursor_pointer()
                        .text_size(if compact {
                            s(12.5, scale)
                        } else {
                            s(14.0, scale)
                        })
                        .text_color(theme::text_primary())
                        .on_click({
                            let entity = state_entity.clone();
                            move |_, _, cx| {
                                entity.update(cx, |s, cx| {
                                    let back = s.previous_dashboard_route.clone();
                                    s.set_search_open(false, cx);
                                    s.set_route(back, cx);
                                });
                            }
                        })
                        .child("Close Search");
                    theme::apply_smooth_hover(
                        btn,
                        "search-back-btn",
                        theme::glass_surface(),
                        theme::glass_surface_hover(),
                    )
                }),
        )
        .child(body)
        .into_any_element()
}

fn render_collection_detail(
    state_entity: &Entity<EchoState>,
    viewport_width: Pixels,
    album: AlbumItem,
    on_open_menu: OpenContextMenuFn,
    cx: &mut App,
) -> AnyElement {
    let state = state_entity.read(cx);
    let scale = state.ui_scale;
    let is_saved = state.saved_album_ids.contains(&album.id);
    let cover_img = album
        .thumbnail_url
        .as_deref()
        .and_then(|u| state.get_image(u));

    let tracks_view: AnyElement = match &state.collection_tracks {
        LoadState::Idle | LoadState::Loading => div()
            .flex()
            .flex_col()
            .gap(s(10.0, scale))
            .children((0..6).map(|i| {
                div()
                    .id(SharedString::from(format!("col-skel-{i}")))
                    .h(s(64.0, scale))
                    .w_full()
                    .rounded(s(8.0, scale))
                    .bg(theme::glass_surface())
                    .border_1()
                    .border_color(theme::glass_border())
            }))
            .into_any_element(),
        LoadState::Error(msg) => div()
            .p(s(20.0, scale))
            .rounded(s(10.0, scale))
            .bg(theme::glass_surface())
            .border_1()
            .border_color(theme::error_border())
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(s(15.0, scale))
                    .text_color(theme::text_primary())
                    .child(msg.clone()),
            )
            .child(
                div()
                    .id("collection-retry")
                    .px(s(16.0, scale))
                    .py(s(8.0, scale))
                    .rounded(s(16.0, scale))
                    .bg(theme::active_pill())
                    .cursor_pointer()
                    .text_size(s(14.0, scale))
                    .text_color(theme::text_primary())
                    .on_click({
                        let entity = state_entity.clone();
                        let alb = album.clone();
                        move |_, _, cx| entity.update(cx, |s, cx| s.open_collection(alb.clone(), cx))
                    })
                    .child("Retry"),
            )
            .into_any_element(),
        LoadState::Loaded(tracks) => {
            if tracks.is_empty() {
                div()
                    .p(s(24.0, scale))
                    .rounded(s(10.0, scale))
                    .bg(theme::glass_surface())
                    .text_size(s(15.0, scale))
                    .text_color(theme::text_secondary())
                    .child("No tracks found in this collection.")
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .flex_col()
                    .gap(s(10.0, scale))
                    .children(tracks.iter().enumerate().map(|(idx, track)| {
                        render_track_row(
                            "col-track",
                            state_entity,
                            tracks,
                            idx,
                            track,
                            false,
                            &on_open_menu,
                            scale,
                            cx,
                        )
                    }))
                    .into_any_element()
            }
        }
    };

    let play_all_tracks = state.collection_tracks.as_loaded().cloned();
    let vp_w_f = f32::from(viewport_width);
    let compact_header = vp_w_f < 680.0;
    let pad_x = if vp_w_f < 700.0 {
        px(16.0)
    } else {
        s(33.0, scale)
    };
    let header_cover = if compact_header {
        s(150.0, scale)
    } else {
        s(180.0, scale)
    };

    div()
        .id("collection-detail-scroll")
        .flex_1()
        .w_full()
        .overflow_y_scroll()
        .px(pad_x)
        .py(s(28.0, scale))
        .flex()
        .flex_col()
        .gap(s(28.0, scale))
        .child(
            div()
                .flex()
                .when(compact_header, |el| el.flex_col().items_start())
                .when(!compact_header, |el| el.flex_row().items_center())
                .gap(s(20.0, scale))
                .child(
                    div()
                        .flex_none()
                        .size(header_cover)
                        .rounded(s(12.0, scale))
                        .bg(theme::glass_surface())
                        .border_1()
                        .border_color(theme::glass_border())
                        .overflow_hidden()
                        .when_some(cover_img, |el, render_img| {
                            el.child(img(render_img).size_full().object_fit(ObjectFit::Cover))
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(s(10.0, scale))
                        .child(
                            div()
                                .text_size(if compact_header {
                                    s(24.0, scale)
                                } else {
                                    s(32.0, scale)
                                })
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::text_primary())
                                .child(album.title.clone()),
                        )
                        .child(
                            div()
                                .text_size(s(16.0, scale))
                                .text_color(theme::text_secondary())
                                .child(album.subtitle.clone()),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(s(12.0, scale))
                                .mt(s(6.0, scale))
                                .when_some(play_all_tracks, |row, tracks| {
                                    let btn = div()
                                        .id("collection-play-all")
                                        .px(s(18.0, scale))
                                        .py(s(9.0, scale))
                                        .rounded(s(20.0, scale))
                                        .border_1()
                                        .border_color(theme::glass_border())
                                        .cursor_pointer()
                                        .text_size(s(14.0, scale))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::text_primary())
                                        .on_click({
                                            let entity = state_entity.clone();
                                            move |_, _, cx| {
                                                entity.update(cx, |s, cx| {
                                                    s.play_tracks_at(tracks.clone(), 0, cx);
                                                });
                                            }
                                        })
                                        .child("Play All");
                                    row.child(theme::apply_smooth_hover(
                                        btn,
                                        "collection-play-all",
                                        theme::active_pill(),
                                        theme::glass_surface_hover(),
                                    ))
                                })
                                .child({
                                    let base_bg = if is_saved {
                                        theme::active_pill()
                                    } else {
                                        theme::glass_surface()
                                    };
                                    let btn = div()
                                        .id("collection-save-album")
                                        .px(s(18.0, scale))
                                        .py(s(9.0, scale))
                                        .rounded(s(20.0, scale))
                                        .border_1()
                                        .border_color(theme::glass_border())
                                        .cursor_pointer()
                                        .text_size(s(14.0, scale))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::text_primary())
                                        .on_click({
                                            let entity = state_entity.clone();
                                            let alb = album.clone();
                                            move |_, _, cx| {
                                                entity.update(cx, |s, cx| {
                                                    s.toggle_save_album(alb.clone(), cx);
                                                });
                                            }
                                        })
                                        .child(if is_saved { "Saved" } else { "Save" });
                                    theme::apply_smooth_hover(
                                        btn,
                                        "collection-save-album",
                                        base_bg,
                                        theme::glass_surface_hover(),
                                    )
                                })
                                .child({
                                    let btn = div()
                                        .id("collection-back")
                                        .px(s(16.0, scale))
                                        .py(s(9.0, scale))
                                        .rounded(s(20.0, scale))
                                        .border_1()
                                        .border_color(theme::glass_border())
                                        .cursor_pointer()
                                        .text_size(s(14.0, scale))
                                        .text_color(theme::text_secondary())
                                        .on_click({
                                            let entity = state_entity.clone();
                                            move |_, _, cx| {
                                                entity.update(cx, |s, cx| {
                                                    let back = s.previous_dashboard_route.clone();
                                                    s.set_route(back, cx);
                                                });
                                            }
                                        })
                                        .child("Back");
                                    theme::apply_smooth_hover(
                                        btn,
                                        "collection-back",
                                        theme::glass_surface(),
                                        theme::glass_surface_hover(),
                                    )
                                }),
                        ),
                ),
        )
        .child(tracks_view)
        .into_any_element()
}

fn artist_to_card(state_entity: &Entity<EchoState>, artist: &ArtistItem, cx: &App) -> CarouselCardData {
    let state = state_entity.read(cx);
    let image = artist
        .thumbnail_url
        .as_deref()
        .and_then(|u| state.get_image(u));

    CarouselCardData {
        id: artist.id.clone(),
        title: artist.name.clone(),
        subtitle: "Artist".to_string(),
        image,
        is_saved: None,
        on_open: {
            let entity = state_entity.clone();
            let item = artist.clone();
            Box::new(move |cx| {
                entity.update(cx, |s, cx| s.open_artist(item.clone(), cx));
            })
        },
        on_toggle_save: None,
        on_more: None,
    }
}

fn track_to_card(
    state_entity: &Entity<EchoState>,
    track: &Track,
    on_open_menu: &OpenContextMenuFn,
    cx: &App,
) -> CarouselCardData {
    let state = state_entity.read(cx);
    let is_saved = state.saved_track_ids.contains(&track.id);
    let image = track
        .thumbnail_url
        .as_deref()
        .and_then(|u| state.get_image(u));

    let track_play = track.clone();
    let track_save = track.clone();
    let track_queue = track.clone();
    let title = track.title.clone();
    let menu_cb = on_open_menu.clone();
    let entity_for_menu = state_entity.clone();

    CarouselCardData {
        id: track.id.clone(),
        title: track.title.clone(),
        subtitle: track.artist.clone(),
        image,
        is_saved: Some(is_saved),
        on_open: {
            let entity = state_entity.clone();
            Box::new(move |cx| {
                entity.update(cx, |s, cx| s.play_track_with_radio(track_play.clone(), cx));
            })
        },
        on_toggle_save: Some({
            let entity = state_entity.clone();
            Box::new(move |cx| {
                entity.update(cx, |s, cx| s.toggle_save_track(track_save.clone(), cx));
            })
        }),
        on_more: Some(Box::new(move |pos, cx| {
            let q_entity = entity_for_menu.clone();
            let q_track = track_queue.clone();
            menu_cb(
                ContextMenuRequest {
                    title: title.clone(),
                    position: pos,
                    items: vec![ContextMenuItem {
                        label: "Add to Queue".into(),
                        on_click: Box::new(move |cx| {
                            q_entity.update(cx, |s, cx| s.enqueue_track(q_track.clone(), cx));
                        }),
                    }],
                },
                cx,
            );
        })),
    }
}

fn album_to_card(
    state_entity: &Entity<EchoState>,
    album: &AlbumItem,
    on_open_menu: &OpenContextMenuFn,
    cx: &App,
) -> CarouselCardData {
    let state = state_entity.read(cx);
    let is_saved = state.saved_album_ids.contains(&album.id);
    let image = album
        .thumbnail_url
        .as_deref()
        .and_then(|u| state.get_image(u));
    let album_play = album.clone();
    let album_open = album.clone();
    let album_queue = album.clone();
    let album_save = album.clone();
    let title = album.title.clone();
    let menu_cb = on_open_menu.clone();
    let entity_for_menu = state_entity.clone();

    CarouselCardData {
        id: album.id.clone(),
        title: album.title.clone(),
        subtitle: album.subtitle.clone(),
        image,
        is_saved: Some(is_saved),
        on_open: {
            let entity = state_entity.clone();
            Box::new(move |cx| {
                entity.update(cx, |s, cx| s.play_collection(album_play.clone(), cx));
            })
        },
        on_toggle_save: Some({
            let entity = state_entity.clone();
            Box::new(move |cx| {
                entity.update(cx, |s, cx| s.toggle_save_album(album_save.clone(), cx));
            })
        }),
        on_more: Some(Box::new(move |pos, cx| {
            let q_entity = entity_for_menu.clone();
            let v_entity = entity_for_menu.clone();
            let q_album = album_queue.clone();
            let v_album = album_open.clone();
            menu_cb(
                ContextMenuRequest {
                    title: title.clone(),
                    position: pos,
                    items: vec![
                        ContextMenuItem {
                            label: "Add to Queue".into(),
                            on_click: Box::new(move |cx| {
                                q_entity
                                    .update(cx, |s, cx| s.enqueue_collection(q_album.clone(), cx));
                            }),
                        },
                        ContextMenuItem {
                            label: "View Tracks".into(),
                            on_click: Box::new(move |cx| {
                                v_entity
                                    .update(cx, |s, cx| s.open_collection(v_album.clone(), cx));
                            }),
                        },
                    ],
                },
                cx,
            );
        })),
    }
}

#[allow(clippy::too_many_arguments)]
fn render_track_row(
    prefix: &str,
    state_entity: &Entity<EchoState>,
    list: &[Track],
    idx: usize,
    track: &Track,
    play_as_radio: bool,
    on_open_menu: &OpenContextMenuFn,
    scale: f32,
    cx: &App,
) -> impl IntoElement {
    let state = state_entity.read(cx);
    let is_current = state.current_track().is_some_and(|c| c.id == track.id);
    let is_saved = state.saved_track_ids.contains(&track.id);
    let cover = track
        .thumbnail_url
        .as_deref()
        .and_then(|u| state.get_image(u));
    let tracks_vec = list.to_vec();
    let track_single = track.clone();
    let track_save = track.clone();
    let track_queue = track.clone();
    let track_menu = track.clone();
    let menu_cb = on_open_menu.clone();
    let menu_entity = state_entity.clone();

    let row_id = format!("{prefix}-{idx}-{}", track.id);
    let base_bg = if is_current {
        theme::active_pill()
    } else {
        theme::glass_surface()
    };

    let row = div()
        .id(SharedString::from(row_id.clone()))
        .h(s(70.0, scale))
        .w_full()
        .px(s(14.0, scale))
        .rounded(s(8.0, scale))
        .border_1()
        .border_color(theme::glass_border())
        .cursor_pointer()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(s(10.0, scale))
        .on_mouse_down(gpui::MouseButton::Right, move |event, _, cx| {
            cx.stop_propagation();
            let q_entity = menu_entity.clone();
            let q_track = track_menu.clone();
            let s_entity = menu_entity.clone();
            let s_track = track_menu.clone();
            menu_cb(
                ContextMenuRequest {
                    title: track_menu.title.clone(),
                    position: event.position,
                    items: vec![
                        ContextMenuItem {
                            label: "Add to Queue".into(),
                            on_click: Box::new(move |cx| {
                                q_entity.update(cx, |s, cx| s.enqueue_track(q_track.clone(), cx));
                            }),
                        },
                        ContextMenuItem {
                            label: if is_saved {
                                "Remove from Saved".into()
                            } else {
                                "Save Song".into()
                            },
                            on_click: Box::new(move |cx| {
                                s_entity
                                    .update(cx, |s, cx| s.toggle_save_track(s_track.clone(), cx));
                            }),
                        },
                    ],
                },
                cx,
            );
        })
        .on_click({
            let entity = state_entity.clone();
            move |_, _, cx| {
                if play_as_radio {
                    entity.update(cx, |s, cx| {
                        s.play_track_with_radio(track_single.clone(), cx);
                    });
                } else {
                    entity.update(cx, |s, cx| s.play_tracks_at(tracks_vec.clone(), idx, cx));
                }
            }
        });
    theme::apply_smooth_hover(row, row_id, base_bg, theme::glass_surface_hover())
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
                        .rounded(s(6.0, scale))
                        .bg(theme::glass_surface())
                        .overflow_hidden()
                        .when_some(cover, |el, render_img| {
                            el.child(img(render_img).size_full().object_fit(ObjectFit::Cover))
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
                        .child(
                            div()
                                .text_size(s(16.0, scale))
                                .line_height(relative(1.15))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text_primary())
                                .truncate()
                                .child(track.title.clone()),
                        )
                        .child(
                            div()
                                .text_size(s(13.0, scale))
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
                .child({
                    let q_id = format!("{prefix}-queue-{idx}");
                    let btn = div()
                        .id(SharedString::from(q_id.clone()))
                        .size(s(32.0, scale))
                        .rounded(s(16.0, scale))
                        .bg(theme::glass_surface())
                        .border_1()
                        .border_color(theme::glass_border())
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .tooltip(move |_, cx| theme::TooltipPill::build("Add to Queue", scale, cx))
                        .on_click({
                            let entity = state_entity.clone();
                            move |_, _, cx| {
                                cx.stop_propagation();
                                entity.update(cx, |s, cx| {
                                    s.enqueue_track(track_queue.clone(), cx);
                                });
                            }
                        });
                    theme::with_smooth_hover(btn, q_id, theme::glass_surface_hover(), s(16.0, scale))
                        .child(
                            svg()
                                .path("icons/queue-add.svg")
                                .size(s(16.0, scale))
                                .text_color(theme::text_primary()),
                        )
                })
                .child({
                    let s_id = format!("{prefix}-save-{idx}");
                    let btn = div()
                        .id(SharedString::from(s_id.clone()))
                        .size(s(32.0, scale))
                        .rounded(s(16.0, scale))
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
                        .on_click({
                            let entity = state_entity.clone();
                            move |_, _, cx| {
                                cx.stop_propagation();
                                entity.update(cx, |s, cx| {
                                    s.toggle_save_track(track_save.clone(), cx);
                                });
                            }
                        });
                    theme::apply_smooth_button_bg(
                        btn,
                        s_id,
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
                                .size(s(16.0, scale))
                                .text_color(theme::text_primary()),
                        )
                })
                .child(
                    div()
                        .flex_none()
                        .text_size(s(13.0, scale))
                        .text_color(theme::text_muted())
                        .child(format_duration(track.duration_secs)),
                ),
        )
}
