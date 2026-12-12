use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Entity, FontWeight, InteractiveElement, IntoElement, ObjectFit, ParentElement,
    Pixels, RenderImage, SharedString, StatefulInteractiveElement, Styled, StyledImage as _,
    Window, div, img, px, relative, svg,
};

use crate::models::{
    AlbumItem, ArtistItem, CustomPlaylist, LoadState, Route, SearchFilterTab, Track,
    format_duration,
};
use crate::state::EchoState;
use crate::ui::carousel::{
    CardHoverState, CarouselCardData, CarouselScrollState, ContextMenuItem, ContextMenuRequest,
    HoverCardFn, OpenContextMenuFn, SectionStatus, append_playlist_menu_items,
    render_carousel_section, render_cover_collage, render_grid_section,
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
    let route = state_entity.read(cx).underlying_dashboard_route().clone();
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
        Route::ArtistDetail(artist) => render_artist_detail(
            state_entity,
            vp_w,
            artist,
            hover_state,
            on_hover_card,
            on_open_menu,
            cx,
        ),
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
                Box::new(move |cx| entity.update(cx, |s, cx| s.reload_home(cx)))
            },
        },
        LoadState::Loaded(tracks) => {
            if tracks.is_empty() {
                SectionStatus::Empty("No chart tracks returned yet.")
            } else {
                let cards = tracks
                    .iter()
                    .map(|track| track_to_card(state_entity, track, &on_open_menu, true, cx))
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
                Box::new(move |cx| entity.update(cx, |s, cx| s.reload_home(cx)))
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

    let custom_playlist_cards: Vec<CarouselCardData> = state
        .custom_playlists
        .iter()
        .map(|pl| custom_playlist_to_card(state_entity, pl, &on_open_menu, cx))
        .collect();

    let recently_played_cards: Vec<CarouselCardData> = state
        .home_recently_played
        .iter()
        .map(|track| track_to_card(state_entity, track, &on_open_menu, true, cx))
        .collect();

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
        .when(!recently_played_cards.is_empty(), |col| {
            col.child(render_grid_section(
                "home-recently-played",
                "Recently Played",
                viewport_width,
                hover_state,
                on_hover_card,
                SectionStatus::Ready(recently_played_cards),
                scale,
            ))
        })
        .when(!custom_playlist_cards.is_empty(), |col| {
            col.child(render_grid_section(
                "home-custom-playlists",
                "Your Playlists",
                viewport_width,
                hover_state,
                on_hover_card,
                SectionStatus::Ready(custom_playlist_cards),
                scale,
            ))
        })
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

    let custom_playlists_status = if state.custom_playlists.is_empty() {
        SectionStatus::Empty("No custom playlists yet. Create one below or from any song's 3-dot menu.")
    } else {
        let cards = state
            .custom_playlists
            .iter()
            .map(|pl| custom_playlist_to_card(state_entity, pl, &on_open_menu, cx))
            .collect();
        SectionStatus::Ready(cards)
    };

    let songs_status = if state.saved_tracks.is_empty() {
        SectionStatus::Empty("No saved songs yet. Use Save on any song card or in the player bar.")
    } else {
        let cards = state
            .saved_tracks
            .iter()
            .map(|track| track_to_card(state_entity, track, &on_open_menu, false, cx))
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
        .child(
            div()
                .flex()
                .flex_col()
                .gap(s(10.0, scale))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(s(13.0, scale))
                                .text_color(theme::text_muted())
                                .child("Custom Playlists"),
                        )
                        .child({
                            let entity = state_entity.clone();
                            let btn = div()
                                .id("saved-new-playlist-btn")
                                .px(s(14.0, scale))
                                .py(s(7.0, scale))
                                .rounded(s(18.0, scale))
                                .border_1()
                                .border_color(theme::glass_border())
                                .cursor_pointer()
                                .text_size(s(13.0, scale))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text_primary())
                                .on_click(move |_, _, cx| {
                                    entity.update(cx, |s, cx| s.request_create_playlist(None, cx));
                                })
                                .child("+ New Playlist");
                            theme::apply_smooth_hover(
                                btn,
                                "saved-new-playlist-btn",
                                theme::active_pill(),
                                theme::glass_surface_hover(),
                            )
                        }),
                )
                .child(render_grid_section(
                    "saved-custom-playlists",
                    "Your Playlists",
                    viewport_width,
                    hover_state,
                    on_hover_card,
                    custom_playlists_status,
                    scale,
                )),
        )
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
            if res.songs.is_empty()
                && res.videos.is_empty()
                && res.albums.is_empty()
                && res.artists.is_empty()
            {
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

                let effective_filter = match state.search_filter {
                    SearchFilterTab::Songs if res.songs.is_empty() => SearchFilterTab::All,
                    SearchFilterTab::Videos if res.videos.is_empty() => SearchFilterTab::All,
                    SearchFilterTab::Albums if album_cards.is_empty() => SearchFilterTab::All,
                    SearchFilterTab::Playlists if playlist_cards.is_empty() => SearchFilterTab::All,
                    SearchFilterTab::Artists if artist_cards.is_empty() => SearchFilterTab::All,
                    other => other,
                };

                let mut pills: Vec<(SearchFilterTab, String)> =
                    vec![(SearchFilterTab::All, "All".to_string())];
                if !res.songs.is_empty() {
                    pills.push((
                        SearchFilterTab::Songs,
                        format!("Songs ({})", res.songs.len()),
                    ));
                }
                if !res.videos.is_empty() {
                    pills.push((
                        SearchFilterTab::Videos,
                        format!("Videos ({})", res.videos.len()),
                    ));
                }
                if !album_cards.is_empty() {
                    pills.push((
                        SearchFilterTab::Albums,
                        format!("Albums ({})", album_cards.len()),
                    ));
                }
                if !playlist_cards.is_empty() {
                    pills.push((
                        SearchFilterTab::Playlists,
                        format!("Playlists ({})", playlist_cards.len()),
                    ));
                }
                if !artist_cards.is_empty() {
                    pills.push((
                        SearchFilterTab::Artists,
                        format!("Artists ({})", artist_cards.len()),
                    ));
                }

                let filter_bar = div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(s(8.0, scale))
                    .children(pills.into_iter().map(|(tab, label)| {
                        let is_active = effective_filter == tab;
                        let pill_id = format!("search-filter-{tab:?}");
                        let bg = if is_active {
                            theme::active_pill()
                        } else {
                            theme::glass_surface()
                        };
                        let fg = if is_active {
                            theme::text_primary()
                        } else {
                            theme::text_secondary()
                        };
                        let pill = div()
                            .id(SharedString::from(pill_id.clone()))
                            .px(s(14.0, scale))
                            .py(s(7.0, scale))
                            .rounded(s(18.0, scale))
                            .border_1()
                            .border_color(theme::glass_border())
                            .cursor_pointer()
                            .text_size(s(13.0, scale))
                            .font_weight(if is_active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(fg)
                            .on_click({
                                let entity = state_entity.clone();
                                move |_, _, cx| {
                                    entity.update(cx, |s, cx| s.set_search_filter(tab, cx));
                                }
                            })
                            .child(label);
                        theme::apply_smooth_hover(
                            pill,
                            pill_id,
                            bg,
                            theme::glass_surface_hover(),
                        )
                    }));

                let render_track_section =
                    |title: &'static str,
                     prefix: &'static str,
                     tracks: &[Track],
                     limit: Option<usize>,
                     see_all_tab: Option<SearchFilterTab>,
                     cx: &App| {
                        let total = tracks.len();
                        let shown = limit.map_or(total, |n| total.min(n));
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
                                            .text_size(s(26.0, scale))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::text_primary())
                                            .child(title),
                                    )
                                    .when_some(
                                        see_all_tab.filter(|_| total > shown),
                                        |el, tab| {
                                            let btn_id = format!("{prefix}-see-all");
                                            let btn = div()
                                                .id(SharedString::from(btn_id.clone()))
                                                .px(s(12.0, scale))
                                                .py(s(5.0, scale))
                                                .rounded(s(14.0, scale))
                                                .border_1()
                                                .border_color(theme::glass_border())
                                                .cursor_pointer()
                                                .text_size(s(12.0, scale))
                                                .text_color(theme::text_secondary())
                                                .on_click({
                                                    let entity = state_entity.clone();
                                                    move |_, _, cx| {
                                                        entity.update(cx, |s, cx| {
                                                            s.set_search_filter(tab, cx)
                                                        });
                                                    }
                                                })
                                                .child(format!("See all ({total})"));
                                            el.child(theme::apply_smooth_hover(
                                                btn,
                                                btn_id,
                                                theme::glass_surface(),
                                                theme::glass_surface_hover(),
                                            ))
                                        },
                                    ),
                            )
                            .children(tracks.iter().take(shown).enumerate().map(|(idx, track)| {
                                render_track_row(
                                    prefix,
                                    state_entity,
                                    tracks,
                                    idx,
                                    track,
                                    true,
                                    false,
                                    None,
                                    &on_open_menu,
                                    scale,
                                    cx,
                                )
                            }))
                    };

                match effective_filter {
                    SearchFilterTab::All => {
                        let songs_block = if !res.songs.is_empty() {
                            Some(render_track_section(
                                "Songs",
                                "search-song",
                                &res.songs,
                                Some(10),
                                Some(SearchFilterTab::Songs),
                                cx,
                            ))
                        } else {
                            None
                        };
                        let videos_block = if !res.videos.is_empty() {
                            Some(render_track_section(
                                "Videos",
                                "search-video",
                                &res.videos,
                                Some(10),
                                Some(SearchFilterTab::Videos),
                                cx,
                            ))
                        } else {
                            None
                        };
                        div()
                            .flex()
                            .flex_col()
                            .gap(s(28.0, scale))
                            .child(filter_bar)
                            .when_some(songs_block, |el, block| el.child(block))
                            .when_some(videos_block, |el, block| el.child(block))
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
                    SearchFilterTab::Songs => {
                        let block = render_track_section(
                            "Songs",
                            "search-song",
                            &res.songs,
                            None,
                            None,
                            cx,
                        );
                        div()
                            .flex()
                            .flex_col()
                            .gap(s(24.0, scale))
                            .child(filter_bar)
                            .child(block)
                            .into_any_element()
                    }
                    SearchFilterTab::Videos => {
                        let block = render_track_section(
                            "Videos",
                            "search-video",
                            &res.videos,
                            None,
                            None,
                            cx,
                        );
                        div()
                            .flex()
                            .flex_col()
                            .gap(s(24.0, scale))
                            .child(filter_bar)
                            .child(block)
                            .into_any_element()
                    }
                    SearchFilterTab::Albums => div()
                        .flex()
                        .flex_col()
                        .gap(s(24.0, scale))
                        .child(filter_bar)
                        .child(render_grid_section(
                            "search-albums-grid",
                            "Albums",
                            viewport_width,
                            hover_state,
                            on_hover_card,
                            SectionStatus::Ready(album_cards),
                            scale,
                        ))
                        .into_any_element(),
                    SearchFilterTab::Playlists => div()
                        .flex()
                        .flex_col()
                        .gap(s(24.0, scale))
                        .child(filter_bar)
                        .child(render_grid_section(
                            "search-playlists-grid",
                            "Playlists",
                            viewport_width,
                            hover_state,
                            on_hover_card,
                            SectionStatus::Ready(playlist_cards),
                            scale,
                        ))
                        .into_any_element(),
                    SearchFilterTab::Artists => div()
                        .flex()
                        .flex_col()
                        .gap(s(24.0, scale))
                        .child(filter_bar)
                        .child(render_grid_section(
                            "search-artists-grid",
                            "Artists",
                            viewport_width,
                            hover_state,
                            on_hover_card,
                            SectionStatus::Ready(artist_cards),
                            scale,
                        ))
                        .into_any_element(),
                }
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
    let is_custom_playlist = album.id.starts_with("local-pl-");
    let custom_playlist_opt = if is_custom_playlist {
        state
            .custom_playlists
            .iter()
            .find(|p| p.id == album.id)
            .cloned()
    } else {
        None
    };
    let album = custom_playlist_opt
        .as_ref()
        .map(CustomPlaylist::to_album_item)
        .unwrap_or(album);
    let is_playlist = album.is_playlist;
    let is_saved = state.saved_album_ids.contains(&album.id);
    let cover_img = album
        .thumbnail_url
        .as_deref()
        .and_then(|u| state.get_image(u));
    let detail_collage: Vec<Arc<RenderImage>> = custom_playlist_opt
        .as_ref()
        .map(|pl| {
            pl.collage_urls()
                .into_iter()
                .filter_map(|u| state.get_image(&u))
                .collect()
        })
        .unwrap_or_default();

    let collection_meta = match &state.collection_tracks {
        LoadState::Loaded(tracks) if !tracks.is_empty() => {
            let total_secs: u32 = tracks.iter().map(|t| t.duration_secs).sum();
            let mins = total_secs / 60;
            let count = tracks.len();
            let count_label = if count == 1 {
                "1 song".to_string()
            } else {
                format!("{count} songs")
            };
            let runtime_label = if mins >= 60 {
                format!("{} hr {} min", mins / 60, mins % 60)
            } else if mins > 0 {
                format!("{mins} min")
            } else {
                format!("{total_secs} sec")
            };
            let primary_track = (!is_custom_playlist).then(|| tracks.first()).flatten().cloned();
            let year = primary_track.as_ref().and_then(|t| t.year.clone());
            Some((format!("{count_label} · {runtime_label}"), primary_track, year))
        }
        _ => None,
    };
    let shuffle_tracks = match &state.collection_tracks {
        LoadState::Loaded(tracks) if !tracks.is_empty() => Some(tracks.clone()),
        _ => None,
    };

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
                            is_playlist,
                            is_custom_playlist.then_some(album.id.as_str()),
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
                        .when(detail_collage.len() >= 2, |el| {
                            el.child(render_cover_collage(&detail_collage, s(12.0, scale)))
                        })
                        .when(detail_collage.len() < 2, |el| {
                            el.when_some(cover_img, |el, render_img| {
                                el.child(img(render_img).size_full().object_fit(ObjectFit::Cover))
                            })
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
                        .when_some(collection_meta, |col, (stats, artist_track, year)| {
                            col.child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(s(8.0, scale))
                                    .when_some(artist_track, |row, tr| {
                                        let st = state_entity.clone();
                                        let name = tr.artist.clone();
                                        row.child(
                                            div()
                                                .id("collection-artist-link")
                                                .px(s(10.0, scale))
                                                .py(s(3.0, scale))
                                                .rounded(s(12.0, scale))
                                                .bg(theme::glass_surface())
                                                .border_1()
                                                .border_color(theme::glass_border())
                                                .cursor_pointer()
                                                .text_size(s(12.5, scale))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(theme::text_primary())
                                                .hover(|el| el.bg(theme::glass_surface_hover()))
                                                .on_click(move |_, _, cx| {
                                                    st.update(cx, |s, cx| {
                                                        s.open_track_artist(tr.clone(), cx);
                                                    });
                                                })
                                                .child(name),
                                        )
                                    })
                                    .when_some(year, |row, yr| {
                                        row.child(
                                            div()
                                                .text_size(s(13.0, scale))
                                                .text_color(theme::text_muted())
                                                .child(yr),
                                        )
                                    })
                                    .child(
                                        div()
                                            .text_size(s(13.0, scale))
                                            .text_color(theme::text_muted())
                                            .child(stats),
                                    ),
                            )
                        })
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .flex_wrap()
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
                                                    if is_playlist {
                                                        s.play_playlist_tracks_at(
                                                            tracks.clone(),
                                                            0,
                                                            cx,
                                                        );
                                                    } else {
                                                        s.play_tracks_at(tracks.clone(), 0, cx);
                                                    }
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
                                .when_some(shuffle_tracks, |row, tracks| {
                                    let btn = div()
                                        .id("collection-shuffle-all")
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
                                                    s.play_tracks_shuffled(tracks.clone(), cx);
                                                });
                                            }
                                        })
                                        .child("Shuffle");
                                    row.child(theme::apply_smooth_hover(
                                        btn,
                                        "collection-shuffle-all",
                                        theme::glass_surface(),
                                        theme::glass_surface_hover(),
                                    ))
                                })
                                .when(is_custom_playlist, |row| {
                                    let entity = state_entity.clone();
                                    let pl_id = album.id.clone();
                                    let btn = div()
                                        .id("collection-edit-playlist")
                                        .px(s(18.0, scale))
                                        .py(s(9.0, scale))
                                        .rounded(s(20.0, scale))
                                        .border_1()
                                        .border_color(theme::glass_border())
                                        .cursor_pointer()
                                        .text_size(s(14.0, scale))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::text_primary())
                                        .on_click(move |_, _, cx| {
                                            entity.update(cx, |s, cx| {
                                                s.request_edit_playlist(&pl_id, cx);
                                            });
                                        })
                                        .child("Edit Playlist");
                                    row.child(theme::apply_smooth_hover(
                                        btn,
                                        "collection-edit-playlist",
                                        theme::glass_surface(),
                                        theme::glass_surface_hover(),
                                    ))
                                })
                                .when(!is_custom_playlist, |row| {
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
                                    row.child(theme::apply_smooth_hover(
                                        btn,
                                        "collection-save-album",
                                        base_bg,
                                        theme::glass_surface_hover(),
                                    ))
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

fn format_subscriber_count(count: u64) -> String {
    if count >= 1_000_000 {
        format!("{:.1}M subscribers", count as f64 / 1_000_000.0)
    } else if count >= 1_000 {
        format!("{:.1}K subscribers", count as f64 / 1_000.0)
    } else {
        format!("{count} subscribers")
    }
}

#[allow(clippy::too_many_arguments)]
fn render_artist_detail(
    state_entity: &Entity<EchoState>,
    viewport_width: Pixels,
    artist: ArtistItem,
    hover_state: &CardHoverState,
    on_hover_card: &HoverCardFn,
    on_open_menu: OpenContextMenuFn,
    cx: &mut App,
) -> AnyElement {
    let state = state_entity.read(cx);
    let scale = state.ui_scale;
    let vp_f = f32::from(viewport_width);
    let pad_x = if vp_f < 700.0 { px(16.0) } else { s(33.0, scale) };
    let compact_header = vp_f < 640.0;
    let header_cover = if compact_header {
        s(124.0, scale)
    } else {
        s(168.0, scale)
    };

    let detail_opt = match &state.artist_detail {
        LoadState::Loaded(d) if d.id == artist.id => Some(d.clone()),
        _ => None,
    };
    let cover_url = detail_opt
        .as_ref()
        .and_then(|d| d.thumbnail_url.as_deref())
        .or(artist.thumbnail_url.as_deref());
    let cover_img = cover_url.and_then(|u| state.get_image(u));

    let subtitle_parts: Vec<String> = if let Some(detail) = &detail_opt {
        let mut parts = Vec::new();
        if let Some(subs) = detail.subscriber_count {
            parts.push(format_subscriber_count(subs));
        }
        if !detail.tracks.is_empty() {
            parts.push(format!("{} top songs", detail.tracks.len()));
        }
        if !detail.albums.is_empty() {
            parts.push(format!("{} releases", detail.albums.len()));
        }
        if parts.is_empty() {
            vec!["Artist".to_string()]
        } else {
            parts
        }
    } else {
        vec!["Artist".to_string()]
    };
    let subtitle_line = subtitle_parts.join("  ·  ");
    let description = detail_opt
        .as_ref()
        .and_then(|d| d.description.as_deref())
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .map(|d| {
            let mut chars = d.chars();
            let snippet: String = chars.by_ref().take(180).collect();
            if chars.next().is_some() {
                format!("{snippet}...")
            } else {
                snippet
            }
        });

    let top_tracks = detail_opt.as_ref().map(|d| d.tracks.clone()).unwrap_or_default();
    let album_cards: Vec<CarouselCardData> = detail_opt
        .as_ref()
        .map(|d| {
            d.albums
                .iter()
                .map(|alb| album_to_card(state_entity, alb, &on_open_menu, cx))
                .collect()
        })
        .unwrap_or_default();
    let similar_cards: Vec<CarouselCardData> = detail_opt
        .as_ref()
        .map(|d| {
            d.similar_artists
                .iter()
                .map(|sim| artist_to_card(state_entity, sim, cx))
                .collect()
        })
        .unwrap_or_default();

    let body_content: AnyElement = match &state.artist_detail {
        LoadState::Idle | LoadState::Loading => div()
            .flex()
            .flex_col()
            .gap(s(10.0, scale))
            .children((0..6).map(|i| {
                div()
                    .id(SharedString::from(format!("artist-skel-{i}")))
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
                    .id("artist-retry")
                    .px(s(16.0, scale))
                    .py(s(8.0, scale))
                    .rounded(s(16.0, scale))
                    .bg(theme::active_pill())
                    .cursor_pointer()
                    .text_size(s(14.0, scale))
                    .text_color(theme::text_primary())
                    .on_click({
                        let entity = state_entity.clone();
                        let art = artist.clone();
                        move |_, _, cx| entity.update(cx, |s, cx| s.open_artist(art.clone(), cx))
                    })
                    .child("Retry"),
            )
            .into_any_element(),
        LoadState::Loaded(_) => div()
            .flex()
            .flex_col()
            .gap(s(32.0, scale))
            .when(!top_tracks.is_empty(), |col| {
                col.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(s(14.0, scale))
                        .child(
                            div()
                                .text_size(s(22.0, scale))
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::text_primary())
                                .child("Top Songs"),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(s(10.0, scale))
                                .children(top_tracks.iter().enumerate().map(|(idx, track)| {
                                    render_track_row(
                                        "artist-track",
                                        state_entity,
                                        &top_tracks,
                                        idx,
                                        track,
                                        false,
                                        false,
                                        None,
                                        &on_open_menu,
                                        scale,
                                        cx,
                                    )
                                })),
                        ),
                )
            })
            .when(!album_cards.is_empty(), |col| {
                col.child(render_grid_section(
                    "artist-albums",
                    "Albums & Singles",
                    viewport_width,
                    hover_state,
                    on_hover_card,
                    SectionStatus::Ready(album_cards),
                    scale,
                ))
            })
            .when(!similar_cards.is_empty(), |col| {
                col.child(render_grid_section(
                    "artist-similar",
                    "Similar Artists",
                    viewport_width,
                    hover_state,
                    on_hover_card,
                    SectionStatus::Ready(similar_cards),
                    scale,
                ))
            })
            .when(top_tracks.is_empty(), |col| {
                col.child(
                    div()
                        .p(s(24.0, scale))
                        .rounded(s(10.0, scale))
                        .bg(theme::glass_surface())
                        .text_size(s(15.0, scale))
                        .text_color(theme::text_secondary())
                        .child("No songs returned for this artist."),
                )
            })
            .into_any_element(),
    };

    div()
        .id("artist-detail-scroll")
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
                .gap(s(22.0, scale))
                .child(
                    div()
                        .flex_none()
                        .size(header_cover)
                        .rounded(header_cover * 0.5)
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
                        .gap(s(8.0, scale))
                        .child(
                            div()
                                .text_size(if compact_header {
                                    s(24.0, scale)
                                } else {
                                    s(34.0, scale)
                                })
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::text_primary())
                                .child(artist.name),
                        )
                        .child(
                            div()
                                .text_size(s(14.5, scale))
                                .text_color(theme::text_secondary())
                                .child(subtitle_line),
                        )
                        .when_some(description, |col, desc| {
                            col.child(
                                div()
                                    .max_w(s(640.0, scale))
                                    .text_size(s(13.0, scale))
                                    .text_color(theme::text_muted())
                                    .child(desc),
                            )
                        })
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .items_center()
                                .gap(s(12.0, scale))
                                .mt(s(6.0, scale))
                                .when(!top_tracks.is_empty(), |row| {
                                    let play_tracks = top_tracks.clone();
                                    let shuf_tracks = top_tracks.clone();
                                    row.child({
                                        let btn = div()
                                            .id("artist-play-top")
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
                                                        s.play_tracks_at(
                                                            play_tracks.clone(),
                                                            0,
                                                            cx,
                                                        );
                                                    });
                                                }
                                            })
                                            .child("Play Top Songs");
                                        theme::apply_smooth_hover(
                                            btn,
                                            "artist-play-top",
                                            theme::active_pill(),
                                            theme::glass_surface_hover(),
                                        )
                                    })
                                    .child({
                                        let btn = div()
                                            .id("artist-shuffle-top")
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
                                                        s.play_tracks_shuffled(
                                                            shuf_tracks.clone(),
                                                            cx,
                                                        );
                                                    });
                                                }
                                            })
                                            .child("Shuffle");
                                        theme::apply_smooth_hover(
                                            btn,
                                            "artist-shuffle-top",
                                            theme::glass_surface(),
                                            theme::glass_surface_hover(),
                                        )
                                    })
                                })
                                .child({
                                    let btn = div()
                                        .id("artist-back")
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
                                        "artist-back",
                                        theme::glass_surface(),
                                        theme::glass_surface_hover(),
                                    )
                                }),
                        ),
                ),
        )
        .child(body_content)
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
        collage_images: Vec::new(),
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
    allow_remove_from_home: bool,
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
        collage_images: Vec::new(),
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
            let mut items = vec![ContextMenuItem {
                label: "Add to Queue".into(),
                on_click: Box::new(move |cx| {
                    q_entity.update(cx, |s, cx| s.enqueue_track(q_track.clone(), cx));
                }),
            }];
            append_playlist_menu_items(&mut items, &entity_for_menu, &track_queue, cx);
            if allow_remove_from_home {
                let r_entity = entity_for_menu.clone();
                let r_track_id = track_queue.id.clone();
                items.push(ContextMenuItem {
                    label: "Remove from list".into(),
                    on_click: Box::new(move |cx| {
                        r_entity.update(cx, |s, cx| s.remove_home_track(&r_track_id, cx));
                    }),
                });
            }
            menu_cb(
                ContextMenuRequest {
                    title: title.clone(),
                    position: pos,
                    items,
                },
                cx,
            );
        })),
    }
}

fn custom_playlist_to_card(
    state_entity: &Entity<EchoState>,
    playlist: &CustomPlaylist,
    on_open_menu: &OpenContextMenuFn,
    cx: &App,
) -> CarouselCardData {
    let album = playlist.to_album_item();
    let state = state_entity.read(cx);
    let image = album
        .thumbnail_url
        .as_deref()
        .and_then(|u| state.get_image(u));
    let collage_images: Vec<Arc<RenderImage>> = playlist
        .collage_urls()
        .into_iter()
        .filter_map(|u| state.get_image(&u))
        .collect();
    let pl_id_play = playlist.id.clone();
    let pl_id_edit = playlist.id.clone();
    let pl_id_del = playlist.id.clone();
    let pl_album_open = album.clone();
    let pl_album_queue = album.clone();
    let title = playlist.name.clone();
    let menu_cb = on_open_menu.clone();
    let entity_for_menu = state_entity.clone();

    CarouselCardData {
        id: playlist.id.clone(),
        title: album.title,
        subtitle: album.subtitle,
        image,
        collage_images,
        is_saved: None,
        on_open: {
            let entity = state_entity.clone();
            Box::new(move |cx| {
                entity.update(cx, |s, cx| s.play_custom_playlist(&pl_id_play, 0, cx));
            })
        },
        on_toggle_save: None,
        on_more: Some(Box::new(move |pos, cx| {
            let v_entity = entity_for_menu.clone();
            let q_entity = entity_for_menu.clone();
            let e_entity = entity_for_menu.clone();
            let d_entity = entity_for_menu.clone();
            let v_album = pl_album_open.clone();
            let q_album = pl_album_queue.clone();
            let e_id = pl_id_edit.clone();
            let d_id = pl_id_del.clone();
            menu_cb(
                ContextMenuRequest {
                    title: title.clone(),
                    position: pos,
                    items: vec![
                        ContextMenuItem {
                            label: "View Tracks".into(),
                            on_click: Box::new(move |cx| {
                                v_entity.update(cx, |s, cx| s.open_collection(v_album.clone(), cx));
                            }),
                        },
                        ContextMenuItem {
                            label: "Add to Queue".into(),
                            on_click: Box::new(move |cx| {
                                q_entity
                                    .update(cx, |s, cx| s.enqueue_collection(q_album.clone(), cx));
                            }),
                        },
                        ContextMenuItem {
                            label: "Edit Playlist".into(),
                            on_click: Box::new(move |cx| {
                                e_entity.update(cx, |s, cx| s.request_edit_playlist(&e_id, cx));
                            }),
                        },
                        ContextMenuItem {
                            label: "Delete Playlist".into(),
                            on_click: Box::new(move |cx| {
                                d_entity.update(cx, |s, cx| s.delete_custom_playlist(&d_id, cx));
                            }),
                        },
                    ],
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
        collage_images: Vec::new(),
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
    play_as_playlist: bool,
    custom_playlist_id: Option<&str>,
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
    let custom_pl_owned = custom_playlist_id.map(str::to_string);
    let open_row_menu: std::rc::Rc<dyn Fn(gpui::Point<Pixels>, &mut App) + 'static> =
        std::rc::Rc::new(move |pos, cx| {
            let q_entity = menu_entity.clone();
            let q_track = track_menu.clone();
            let s_entity = menu_entity.clone();
            let s_track = track_menu.clone();
            let mut items = vec![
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
                        s_entity.update(cx, |s, cx| s.toggle_save_track(s_track.clone(), cx));
                    }),
                },
            ];
            append_playlist_menu_items(&mut items, &menu_entity, &track_menu, cx);
            if let Some(pl_id) = &custom_pl_owned {
                let r_entity = menu_entity.clone();
                let r_pl_id = pl_id.clone();
                let r_track_id = track_menu.id.clone();
                items.push(ContextMenuItem {
                    label: "Remove from Playlist".into(),
                    on_click: Box::new(move |cx| {
                        r_entity.update(cx, |s, cx| {
                            s.remove_track_from_custom_playlist(&r_pl_id, &r_track_id, cx);
                        });
                    }),
                });
            }
            menu_cb(
                ContextMenuRequest {
                    title: track_menu.title.clone(),
                    position: pos,
                    items,
                },
                cx,
            );
        });
    let open_row_menu_btn = open_row_menu.clone();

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
            open_row_menu(event.position, cx);
        })
        .on_click({
            let entity = state_entity.clone();
            let record_search_song = prefix == "search-song" || prefix == "search-video";
            move |_, _, cx| {
                if play_as_radio {
                    entity.update(cx, |s, cx| {
                        if record_search_song {
                            s.record_search_song_history(track_single.clone(), cx);
                        }
                        s.play_track_with_radio(track_single.clone(), cx);
                    });
                } else if play_as_playlist {
                    entity.update(cx, |s, cx| {
                        s.play_playlist_tracks_at(tracks_vec.clone(), idx, cx);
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
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(s(6.0, scale))
                                .min_w_0()
                                .child(
                                    div()
                                        .min_w_0()
                                        .text_size(s(13.0, scale))
                                        .line_height(relative(1.15))
                                        .text_color(theme::text_secondary())
                                        .truncate()
                                        .child(track.artist.clone()),
                                )
                                .when(track.is_video, |el| {
                                    el.child(
                                        div()
                                            .flex_none()
                                            .px(s(6.0, scale))
                                            .py(s(1.0, scale))
                                            .rounded(s(4.0, scale))
                                            .bg(theme::glass_surface())
                                            .border_1()
                                            .border_color(theme::glass_border())
                                            .text_size(s(11.0, scale))
                                            .line_height(relative(1.1))
                                            .text_color(theme::text_secondary())
                                            .child("Video"),
                                    )
                                }),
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
                .child({
                    let m_id = format!("{prefix}-more-{idx}");
                    let btn = div()
                        .id(SharedString::from(m_id.clone()))
                        .size(s(32.0, scale))
                        .rounded(s(16.0, scale))
                        .bg(theme::glass_surface())
                        .border_1()
                        .border_color(theme::glass_border())
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .tooltip(move |_, cx| theme::TooltipPill::build("More", scale, cx))
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |event, _, cx| {
                            cx.stop_propagation();
                            open_row_menu_btn(event.position(), cx);
                        });
                    theme::with_smooth_hover(btn, m_id, theme::glass_surface_hover(), s(16.0, scale))
                        .child(
                            svg()
                                .path("icons/more.svg")
                                .size(s(15.0, scale))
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
