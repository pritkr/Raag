//! Catalog, Search, Library, Offline Vault & Optimistic Mutation actions
//! operating on `catalog_signal()`, `library_signal()`, and `mutations_signal()`.

use std::time::Duration;

use nsh_core::prelude::{SharedString, spawn, timer};
use resonance_contract::{
    AlbumDetail, ArtistDetail, ArtistRef, CacheStats, DownloadRecord, ExplorePage, HistoryEntry,
    HomeItem, HomeSection, LibraryCollectionRef, MoodCategory, Playlist, PlaylistEditOp, Track,
};
use resonance_core::fixture::{fixture_home_sections, fixture_tracks};
use resonance_core::offline::{CollectionOfflineProgress, PinnedCollection, PinnedCollectionKind};

use crate::live_engine::{self, EngineCommand};

use super::catalog_slice::{EntityRoute, SearchFilter, SidebarPlaylist};
use super::library_slice::LibraryFilter;
use super::ui_slice::AppTab;
use super::{
    active_tab, catalog_signal, is_fixture_mode, library_signal, mutations_signal, playback_signal,
    set_tab, settings_signal, sync_android_back_state, ui_signal,
};

// ── Catalog, Explore, Moods & Search ─────────────────────────────────────────

/// Returns Home sections with local personalization guaranteed even for signed-out listeners:
/// - When no mood filter is active, `Listen again` is always placed first and enriched with
///   local play history, liked tracks, and the active track.
/// - `Song mixes` is guaranteed second so logged-out and signed-in listeners alike immediately
///   see personalized `Listen again` + 3-column `Song mixes` shelves at the top of Home.
pub fn home_sections() -> Vec<HomeSection> {
    let (mut sections, selected_mood) =
        catalog_signal().with(|c| (c.home_sections.clone(), c.selected_mood.clone()));
    if sections.is_empty() || selected_mood.is_some() {
        return sections;
    }

    // Collect local personalization seeds (current track -> play history -> liked tracks)
    let mut personal_tracks: Vec<Track> = Vec::new();
    let mut seen_ids = std::collections::HashSet::new();

    if let Some(cur) = playback_signal().with(|p| p.player.current_track.clone())
        && seen_ids.insert(cur.id.clone())
    {
        personal_tracks.push(cur);
    }
    library_signal().with(|l| {
        for entry in &l.history {
            if seen_ids.insert(entry.track.id.clone()) {
                personal_tracks.push(entry.track.clone());
            }
        }
        for liked in &l.liked_tracks {
            if seen_ids.insert(liked.id.clone()) {
                personal_tracks.push(liked.clone());
            }
        }
    });

    // Gather fallback tracks from the loaded feed so anonymous first-launch still gets rich shelves
    let mut feed_tracks: Vec<Track> = Vec::new();
    for sec in &sections {
        for item in &sec.items {
            if let HomeItem::Track(t) = item {
                feed_tracks.push(t.clone());
            }
        }
    }

    // 1. Ensure "Listen again" is at index 0 and leads with local personalized tracks
    let listen_pos = sections
        .iter()
        .position(|s| s.title.to_lowercase().contains("listen again"));
    if let Some(pos) = listen_pos {
        let mut sec = sections.remove(pos);
        if !personal_tracks.is_empty() {
            let mut merged: Vec<HomeItem> = personal_tracks
                .iter()
                .cloned()
                .map(HomeItem::Track)
                .collect();
            for item in sec.items {
                match &item {
                    HomeItem::Track(t) if seen_ids.contains(&t.id) => {}
                    _ => merged.push(item),
                }
            }
            sec.items = merged;
        }
        sections.insert(0, sec);
    } else {
        let mut items: Vec<HomeItem> = personal_tracks
            .iter()
            .cloned()
            .map(HomeItem::Track)
            .collect();
        for t in feed_tracks.iter().take(8) {
            if seen_ids.insert(t.id.clone()) {
                items.push(HomeItem::Track(t.clone()));
            }
        }
        if !items.is_empty() {
            sections.insert(
                0,
                HomeSection {
                    id: "listen-again-personal".into(),
                    title: "Listen again".into(),
                    items,
                },
            );
        }
    }

    // 2. Ensure "Song mixes" sits right after "Listen again" (index 1)
    let mixes_pos = sections
        .iter()
        .enumerate()
        .skip(1)
        .find(|(_, s)| {
            let low = s.title.to_lowercase();
            low.contains("song mix") || low.contains("quick pick")
        })
        .map(|(i, _)| i);
    if let Some(pos) = mixes_pos {
        let mut sec = sections.remove(pos);
        if !sec.title.to_lowercase().contains("song mix") {
            sec.title = "Song mixes".into();
        }
        sections.insert(1.min(sections.len()), sec);
    } else if !feed_tracks.is_empty() {
        let mix_items: Vec<HomeItem> = feed_tracks
            .into_iter()
            .take(9)
            .map(HomeItem::Track)
            .collect();
        sections.insert(
            1.min(sections.len()),
            HomeSection {
                id: "song-mixes-personal".into(),
                title: "Song mixes".into(),
                items: mix_items,
            },
        );
    }

    sections
}

pub fn explore_sections() -> Vec<HomeSection> {
    catalog_signal().with(|c| c.explore_sections.clone())
}

pub fn explore_page() -> Option<ExplorePage> {
    catalog_signal().with(|c| c.explore_page.clone())
}

pub fn explore_loading() -> bool {
    catalog_signal().with(|c| c.explore_loading)
}

pub fn explore_error() -> Option<String> {
    catalog_signal().with(|c| c.explore_error.clone())
}

pub fn refresh_explore() {
    if is_fixture_mode() {
        catalog_signal().update(|c| {
            c.explore_loading = false;
            c.explore_error = None;
        });
        return;
    }
    catalog_signal().update(|c| {
        c.explore_loading = true;
        c.explore_error = None;
    });
    live_engine::dispatch(EngineCommand::LoadExplore);
}

pub fn mood_playlists() -> Vec<LibraryCollectionRef> {
    catalog_signal().with(|c| c.mood_playlists.clone())
}

pub fn clear_mood_playlists() {
    catalog_signal().update(|c| {
        c.selected_mood = None;
        c.mood_playlists.clear();
        c.mood_generation = c.mood_generation.wrapping_add(1);
    });
}

pub fn load_mood_playlists(mood: &str, params: &str) {
    let mut generation = 0u64;
    catalog_signal().update(|c| {
        c.selected_mood = Some(mood.to_owned());
        c.mood_generation = c.mood_generation.wrapping_add(1);
        generation = c.mood_generation;
    });
    if is_fixture_mode() {
        let collections: Vec<LibraryCollectionRef> = fixture_home_sections()
            .into_iter()
            .flat_map(|sec| sec.items)
            .filter_map(|item| match item {
                HomeItem::Collection {
                    browse_id,
                    title,
                    subtitle,
                    artwork_url,
                } => Some(LibraryCollectionRef {
                    browse_id,
                    playlist_id: None,
                    title,
                    subtitle: format!("{mood} • {subtitle}"),
                    artwork_url,
                    track_count: None,
                }),
                HomeItem::Track(_) => None,
            })
            .collect();
        catalog_signal().update(|c| {
            c.apply_mood_playlists_gen(generation, Some(mood.to_owned()), Ok(collections));
        });
    } else {
        live_engine::dispatch(EngineCommand::LoadMoodPlaylists {
            generation,
            mood: mood.to_owned(),
            params: params.to_owned(),
        });
    }
}

pub fn search_suggestions() -> Vec<String> {
    catalog_signal().with(|c| c.search_suggestions.clone())
}

pub fn search_history() -> Vec<String> {
    catalog_signal().with(|c| c.search_history.clone())
}

pub fn record_search_history(query: &str) {
    catalog_signal().update(|c| c.record_search_history(query));
}

pub fn remove_search_history_item(query: &str) {
    catalog_signal().update(|c| c.remove_search_history_item(query));
}

pub fn clear_search_history() {
    catalog_signal().update(|c| c.clear_search_history());
}

pub fn home_mood_chips() -> Vec<MoodCategory> {
    catalog_signal().with(|c| c.home_mood_chips.clone())
}

pub fn search_continuation() -> Option<String> {
    catalog_signal().with(|c| c.search_continuation.clone())
}

pub fn load_more_search() {
    if is_fixture_mode() {
        return;
    }
    let (generation, query, category, cont) = catalog_signal().with(|c| {
        (
            c.search_generation,
            c.search_query.clone(),
            c.search_filter.as_search_category(),
            c.search_continuation.clone(),
        )
    });
    if let Some(continuation) = cont {
        catalog_signal().update(|c| c.search_loading = true);
        live_engine::dispatch(EngineCommand::SearchContinuation {
            generation,
            query,
            category,
            continuation,
        });
    }
}

pub fn fetch_search_suggestions(prefix: &str) {
    if !is_fixture_mode() && !prefix.trim().is_empty() {
        live_engine::dispatch(EngineCommand::SearchSuggestions {
            prefix: prefix.to_owned(),
        });
    }
}

pub fn is_home_loading() -> bool {
    catalog_signal().with(|c| c.home_loading)
}

pub fn home_error() -> Option<String> {
    catalog_signal().with(|c| c.home_error.clone())
}

pub fn set_home_init_error(err: String) {
    catalog_signal().update(|c| {
        c.home_loading = false;
        c.home_error = Some(err);
    });
}

pub fn set_search_init_error(query: String, err: String) {
    catalog_signal().update(|c| {
        if c.search_query == query {
            c.search_loading = false;
            c.search_error = Some(err);
        }
    });
}

pub fn selected_mood() -> Option<String> {
    catalog_signal().with(|c| c.selected_mood.clone())
}

/// Filters or reloads the Home feed in-place for the selected YouTube Music mood chip.
/// Tapping the active mood toggles back to the default Home feed without leaving Home.
pub fn select_home_mood(mood: &str, params: Option<&str>) {
    let toggle_off = catalog_signal().with(|c| c.selected_mood.as_deref() == Some(mood));
    if toggle_off {
        clear_home_mood();
        return;
    }

    let resolved_params = params
        .filter(|p| !p.trim().is_empty())
        .map(str::to_owned)
        .or_else(|| {
            catalog_signal().with(|c| {
                c.home_mood_chips
                    .iter()
                    .find(|chip| chip.title.eq_ignore_ascii_case(mood))
                    .map(|chip| chip.params.clone())
                    .filter(|p| !p.trim().is_empty())
            })
        });

    if is_fixture_mode() {
        let m_low = mood.to_lowercase();
        let keywords: &[&str] = match m_low.as_str() {
            "podcasts" => &["podcast", "episode", "talk", "stories", "session"],
            "relax" => &[
                "relax",
                "chill",
                "acoustic",
                "lo-fi",
                "monsoon",
                "unplugged",
            ],
            "workout" => &[
                "workout",
                "adrenaline",
                "pulse",
                "energy",
                "booster",
                "concrete",
            ],
            "energize" => &[
                "energize",
                "energy",
                "neon",
                "synthwave",
                "party",
                "pop",
                "pasoori",
            ],
            "romance" => &[
                "romance",
                "love",
                "heartbreak",
                "tum hi ho",
                "kesariya",
                "raataan",
                "apna",
                "maheroo",
                "mush",
            ],
            "commute" => &[
                "commute",
                "indie",
                "boulevard",
                "horizon",
                "supermix",
                "discover",
            ],
            "feel good" => &[
                "feel good",
                "chaleya",
                "pasoori",
                "kesariya",
                "pritam",
                "sun",
                "pop",
            ],
            "party" => &[
                "party", "desi", "chaleya", "neon", "tokyo", "booster", "pop",
            ],
            "sad" => &[
                "sad",
                "heartbreak",
                "tum hi ho",
                "late night",
                "jubin",
                "nocturne",
            ],
            "focus" => &[
                "focus", "lo-fi", "study", "ambient", "monsoon", "acoustic", "kun faya",
            ],
            "sleep" => &[
                "sleep",
                "midnight",
                "monsoon",
                "nocturne",
                "lofi",
                "late night",
                "chill",
            ],
            _ => &[],
        };

        let all_base = fixture_home_sections();
        let mut matched_tracks: Vec<HomeItem> = Vec::new();
        let mut matched_collections: Vec<HomeItem> = Vec::new();
        let mut seen_tracks = std::collections::HashSet::new();
        let mut seen_cols = std::collections::HashSet::new();

        let matches_kw = |hay: &str| {
            let h = hay.to_lowercase();
            h.contains(&m_low) || keywords.iter().any(|kw| h.contains(kw))
        };

        for sec in &all_base {
            for item in &sec.items {
                match item {
                    HomeItem::Track(t) => {
                        let hay = format!(
                            "{} {} {}",
                            t.title,
                            t.artist_display(),
                            t.album.as_ref().map(|a| a.title.as_str()).unwrap_or("")
                        );
                        if matches_kw(&hay) && seen_tracks.insert(t.id.clone()) {
                            matched_tracks.push(HomeItem::Track(t.clone()));
                        }
                    }
                    HomeItem::Collection {
                        browse_id,
                        title,
                        subtitle,
                        artwork_url,
                    } => {
                        let hay = format!("{title} {subtitle}");
                        if matches_kw(&hay) && seen_cols.insert(browse_id.clone()) {
                            matched_collections.push(HomeItem::Collection {
                                browse_id: browse_id.clone(),
                                title: title.clone(),
                                subtitle: subtitle.clone(),
                                artwork_url: artwork_url.clone(),
                            });
                        }
                    }
                }
            }
        }

        // Ensure every mood pill produces a lush, distinct curated feed (never empty or identical)
        if matched_tracks.len() < 4 {
            let seed = m_low
                .bytes()
                .fold(0usize, |acc, b| acc.wrapping_add(b as usize));
            let pool: Vec<Track> = all_base
                .iter()
                .flat_map(|s| s.items.iter())
                .filter_map(|i| match i {
                    HomeItem::Track(t) => Some(t.clone()),
                    HomeItem::Collection { .. } => None,
                })
                .collect();
            if !pool.is_empty() {
                for idx in 0..pool.len() {
                    let t = &pool[(seed + idx) % pool.len()];
                    if seen_tracks.insert(t.id.clone()) {
                        matched_tracks.push(HomeItem::Track(t.clone()));
                        if matched_tracks.len() >= 6 {
                            break;
                        }
                    }
                }
            }
        }
        if matched_collections.is_empty() {
            for sec in &all_base {
                for item in &sec.items {
                    if let HomeItem::Collection { browse_id, .. } = item
                        && seen_cols.insert(browse_id.clone())
                    {
                        matched_collections.push(item.clone());
                        if matched_collections.len() >= 4 {
                            break;
                        }
                    }
                }
            }
        }

        let mut next_sections = Vec::new();
        if !matched_tracks.is_empty() {
            next_sections.push(HomeSection {
                id: format!("mood-{m_low}-listen"),
                title: format!("{mood} — Listen again"),
                items: matched_tracks.iter().take(6).cloned().collect(),
            });
            next_sections.push(HomeSection {
                id: format!("mood-{m_low}-mixes"),
                title: format!("{mood} mixes"),
                items: matched_tracks,
            });
        }
        if !matched_collections.is_empty() {
            next_sections.push(HomeSection {
                id: format!("mood-{m_low}-playlists"),
                title: format!("{mood} playlists"),
                items: matched_collections,
            });
        }
        catalog_signal().update(|c| {
            c.selected_mood = Some(mood.to_owned());
            c.home_sections = next_sections;
            c.home_loading = false;
            c.home_error = None;
        });
    } else {
        catalog_signal().update(|c| {
            c.selected_mood = Some(mood.to_owned());
            c.home_loading = true;
            c.home_error = None;
        });
        live_engine::dispatch(EngineCommand::LoadHomeWithMood {
            mood: Some(mood.to_owned()),
            params: resolved_params,
        });
    }
}

pub fn clear_home_mood() {
    if is_fixture_mode() {
        catalog_signal().update(|c| {
            c.selected_mood = None;
            c.home_sections = fixture_home_sections();
            c.home_loading = false;
            c.home_error = None;
        });
    } else {
        catalog_signal().update(|c| {
            c.selected_mood = None;
            c.home_loading = true;
            c.home_error = None;
        });
        live_engine::dispatch(EngineCommand::LoadHome);
    }
}

pub fn select_mood(mood: &str) {
    select_home_mood(mood, None);
}

pub fn section_page(section_id: &str) -> usize {
    catalog_signal().with(|c| c.section_pages.get(section_id).copied().unwrap_or(0))
}

pub fn shift_section_page(section_id: &str, delta: isize, total_items: usize, page_size: usize) {
    catalog_signal().update(|c| c.shift_section_page(section_id, delta, total_items, page_size));
}

pub fn sidebar_playlists() -> Vec<SidebarPlaylist> {
    let (liked_count, user_playlists) =
        library_signal().with(|l| (l.liked_tracks.len(), l.playlists.clone()));
    let catalog_items = catalog_signal().with(|c| c.sidebar_playlists(liked_count));

    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();

    // Always pin "Liked Music" at index 0
    if let Some(first) = catalog_items.first() {
        seen.insert(first.id.clone());
        out.push(first.clone());
    }
    // Follow with user / library playlists (including newly created ones)
    for pl in user_playlists {
        if seen.insert(pl.browse_id.clone()) {
            let sub = pl
                .track_count
                .map(|n| format!("{} • {n} tracks", pl.subtitle))
                .unwrap_or(pl.subtitle);
            out.push(SidebarPlaylist {
                id: pl.browse_id,
                title: pl.title,
                subtitle: sub,
                artwork_url: pl.artwork_url,
                is_liked_auto: false,
            });
        }
    }
    // Append remaining curated home collections
    for item in catalog_items.into_iter().skip(1) {
        if seen.insert(item.id.clone()) {
            out.push(item);
        }
    }
    out
}

pub fn refresh_home() {
    if is_fixture_mode() {
        catalog_signal().update(|c| {
            c.home_sections = fixture_home_sections();
            c.home_loading = false;
            c.home_error = None;
        });
    } else {
        catalog_signal().update(|c| {
            c.home_loading = true;
            c.home_error = None;
        });
        live_engine::dispatch(EngineCommand::LoadHome);
    }
}

pub fn search_query() -> String {
    catalog_signal().with(|c| c.search_query.clone())
}

pub fn search_filter() -> SearchFilter {
    catalog_signal().with(|c| c.search_filter)
}

pub fn set_search_filter(filter: SearchFilter) {
    let mut live_dispatch: Option<(u64, String, Option<&'static str>)> = None;
    catalog_signal().update(|c| {
        c.set_search_filter(filter);
        if !is_fixture_mode() && !c.search_query.is_empty() {
            c.search_loading = true;
            c.search_error = None;
            c.search_generation = c.search_generation.wrapping_add(1);
            live_dispatch = Some((c.search_generation, c.search_query.clone(), filter.params()));
        }
    });
    if let Some((generation, query, params)) = live_dispatch {
        live_engine::dispatch(EngineCommand::Search {
            generation,
            query,
            params,
        });
    }
}

pub fn search_albums() -> Vec<Playlist> {
    catalog_signal().with(|c| c.search_albums.clone())
}

pub fn search_tracks() -> Vec<Track> {
    catalog_signal().with(|c| c.search_results.clone())
}

pub fn track_plays(video_id: &str) -> Option<String> {
    catalog_signal().with(|c| c.search_plays.get(video_id).cloned())
}

pub fn search_results_len() -> usize {
    catalog_signal().with(|c| c.search_results.len())
}

pub fn search_result_at(index: usize) -> Option<Track> {
    catalog_signal().with(|c| c.search_results.get(index).cloned())
}

pub fn search_result_ids() -> Vec<SharedString> {
    catalog_signal().with(|c| c.search_result_ids())
}

pub fn is_search_loading() -> bool {
    catalog_signal().with(|c| c.search_loading)
}

pub fn search_error() -> Option<String> {
    catalog_signal().with(|c| c.search_error.clone())
}

pub fn run_search(query: &str) {
    let q = query.trim().to_owned();
    if is_fixture_mode() {
        catalog_signal().update(|c| c.run_fixture_search(q));
    } else {
        let mut generation = 0u64;
        let mut params = None;
        let should_dispatch = !q.is_empty();
        catalog_signal().update(|c| {
            c.begin_live_search(q.clone());
            generation = c.search_generation;
            if should_dispatch {
                params = c.search_filter.params();
            }
        });
        if should_dispatch {
            live_engine::dispatch(EngineCommand::Search {
                generation,
                query: q,
                params,
            });
        }
    }
}

/// Debounced search for interactive typing (260ms) so fast keystrokes do not spam InnerTube.
pub fn run_search_debounced(query: &str) {
    let q = query.trim().to_owned();
    if is_fixture_mode() || q.is_empty() {
        run_search(query);
        return;
    }
    let mut seq = 0u64;
    let mut params = None;
    catalog_signal().update(|c| {
        c.begin_live_search(q.clone());
        seq = c.search_generation;
        params = c.search_filter.params();
    });
    spawn(async move {
        timer(Duration::from_millis(260)).await;
        let still_current =
            catalog_signal().with(|c| c.search_generation == seq && c.search_query == q);
        if still_current {
            live_engine::dispatch(EngineCommand::Search {
                generation: seq,
                query: q,
                params,
            });
        }
    });
}

pub fn selected_collection() -> Option<Playlist> {
    catalog_signal().with(|c| c.selected_collection.clone())
}

pub fn collection_loading() -> bool {
    catalog_signal().with(|c| c.collection_loading)
}

pub fn collection_error() -> Option<String> {
    catalog_signal().with(|c| c.collection_error.clone())
}

pub fn retry_collection() {
    if let Some(col) = selected_collection() {
        open_collection(
            col.id,
            col.title,
            col.subtitle.unwrap_or_default(),
            col.artwork_url,
        );
    }
}

pub fn open_collection(
    browse_id: String,
    title: String,
    subtitle: String,
    artwork_url: Option<String>,
) {
    let fixture = is_fixture_mode();
    // Record where the collection flow started. A nested collection (or a
    // retry) is already on Home, so keep the original origin instead of
    // overwriting it with the synthetic tab.
    let already_open = catalog_signal().with(|c| c.selected_collection.is_some());
    if !already_open {
        let origin = active_tab();
        ui_signal().update(|u| u.collection_origin = Some(origin));
    }
    set_tab(AppTab::Home);
    let live_id = browse_id.clone();
    let mut generation = 0u64;
    catalog_signal().update(|c| {
        c.open_collection(fixture, browse_id, title, subtitle, artwork_url);
        generation = c.collection_generation;
    });
    if !fixture {
        live_engine::dispatch(EngineCommand::BrowseCollection {
            generation,
            browse_id: live_id,
        });
    }
    sync_android_back_state();
}

pub fn close_collection() {
    catalog_signal().update(|c| c.close_collection());
    ui_signal().update(|u| u.collection_origin = None);
    sync_android_back_state();
}

pub fn collection_search_query() -> String {
    catalog_signal().with(|c| c.collection_search_query.clone())
}

pub fn set_collection_search_query(q: &str) {
    catalog_signal().update(|c| c.collection_search_query = q.to_owned());
}

pub fn collection_sort_asc() -> bool {
    catalog_signal().with(|c| c.collection_sort_asc)
}

pub fn toggle_collection_sort() {
    catalog_signal().update(|c| c.collection_sort_asc = !c.collection_sort_asc);
}

pub fn current_entity_route() -> Option<EntityRoute> {
    catalog_signal().with(|c| c.current_entity_route().cloned())
}

pub fn active_artist_detail() -> Option<ArtistDetail> {
    catalog_signal().with(|c| c.active_artist.clone())
}

pub fn active_album_detail() -> Option<(AlbumDetail, CollectionOfflineProgress)> {
    catalog_signal().with(|c| {
        c.active_album
            .clone()
            .map(|album| (album, c.album_offline_progress.clone()))
    })
}

pub fn entity_loading() -> bool {
    catalog_signal().with(|c| c.entity_loading)
}

pub fn entity_error() -> Option<String> {
    catalog_signal().with(|c| c.entity_error.clone())
}

pub fn open_artist_entity(channel_id: String) {
    let fixture = is_fixture_mode();
    let mut generation = 0u64;
    catalog_signal().update(|c| {
        c.push_entity_route(EntityRoute::Artist {
            channel_id: channel_id.clone(),
        });
        c.entity_generation = c.entity_generation.wrapping_add(1);
        generation = c.entity_generation;
        c.entity_error = None;
        if fixture {
            c.entity_loading = false;
            let tracks = fixture_tracks();
            let matched: Vec<Track> = tracks
                .iter()
                .filter(|t| {
                    t.artists
                        .iter()
                        .any(|a| a.id.as_deref() == Some(channel_id.as_str()))
                })
                .cloned()
                .collect();
            let top_songs = if matched.is_empty() { tracks } else { matched };
            let name = top_songs
                .first()
                .map(|t| t.artist_display())
                .unwrap_or_else(|| "Artist".to_owned());
            let banner = Some(resonance_core::artwork_gen::artist_banner_uri(
                &channel_id,
                &name,
            ));
            c.active_artist = Some(ArtistDetail {
                channel_id: channel_id.clone(),
                name: name.clone(),
                description: Some(format!(
                    "{name} — curated discography, top tracks, live sessions, and related artists."
                )),
                subscribers: Some("6.6M subscribers".to_owned()),
                is_subscribed: false,
                artwork_url: banner,
                radio_playlist_id: None,
                shuffle_playlist_id: None,
                top_songs,
                albums: vec![
                    LibraryCollectionRef {
                        browse_id: "MPREb_fixture_01".into(),
                        playlist_id: None,
                        title: "Midnight Acoustics (Deluxe)".into(),
                        subtitle: "Album • 2025".into(),
                        artwork_url: Some(resonance_core::artwork_gen::cover_art_uri(
                            "MPREb_fixture_01",
                            "Midnight Acoustics",
                            &name,
                        )),
                        track_count: Some(12),
                    },
                    LibraryCollectionRef {
                        browse_id: "MPREb_fixture_02".into(),
                        playlist_id: None,
                        title: "Monsoon Sessions Live".into(),
                        subtitle: "Album • 2024".into(),
                        artwork_url: Some(resonance_core::artwork_gen::cover_art_uri(
                            "MPREb_fixture_02",
                            "Monsoon Sessions",
                            "Live Album",
                        )),
                        track_count: Some(9),
                    },
                    LibraryCollectionRef {
                        browse_id: "MPREb_fixture_03".into(),
                        playlist_id: None,
                        title: "Echoes of Raag".into(),
                        subtitle: "Album • 2023".into(),
                        artwork_url: Some(resonance_core::artwork_gen::cover_art_uri(
                            "MPREb_fixture_03",
                            "Echoes of Raag",
                            "Studio Album",
                        )),
                        track_count: Some(10),
                    },
                ],
                singles: vec![
                    LibraryCollectionRef {
                        browse_id: "MPREb_single_01".into(),
                        playlist_id: None,
                        title: "Starlight Drift (Unplugged)".into(),
                        subtitle: "Single • 2026".into(),
                        artwork_url: Some(resonance_core::artwork_gen::cover_art_uri(
                            "MPREb_single_01",
                            "Starlight Drift",
                            "Single • 2026",
                        )),
                        track_count: Some(1),
                    },
                    LibraryCollectionRef {
                        browse_id: "MPREb_single_02".into(),
                        playlist_id: None,
                        title: "Afterglow Horizon".into(),
                        subtitle: "EP • 2025".into(),
                        artwork_url: Some(resonance_core::artwork_gen::cover_art_uri(
                            "MPREb_single_02",
                            "Afterglow Horizon",
                            "EP • 2025",
                        )),
                        track_count: Some(4),
                    },
                ],
                related_artists: vec![
                    LibraryCollectionRef {
                        browse_id: "UC_related_01".into(),
                        playlist_id: None,
                        title: "Shreya Ghoshal".into(),
                        subtitle: "14.2M subscribers".into(),
                        artwork_url: Some(resonance_core::artwork_gen::artist_avatar_uri(
                            "UC_related_01",
                            "Shreya Ghoshal",
                        )),
                        track_count: None,
                    },
                    LibraryCollectionRef {
                        browse_id: "UC_related_02".into(),
                        playlist_id: None,
                        title: "A.R. Rahman".into(),
                        subtitle: "11.8M subscribers".into(),
                        artwork_url: Some(resonance_core::artwork_gen::artist_avatar_uri(
                            "UC_related_02",
                            "A.R. Rahman",
                        )),
                        track_count: None,
                    },
                    LibraryCollectionRef {
                        browse_id: "UC_related_03".into(),
                        playlist_id: None,
                        title: "Vishal Mishra".into(),
                        subtitle: "5.4M subscribers".into(),
                        artwork_url: Some(resonance_core::artwork_gen::artist_avatar_uri(
                            "UC_related_03",
                            "Vishal Mishra",
                        )),
                        track_count: None,
                    },
                    LibraryCollectionRef {
                        browse_id: "UC_related_04".into(),
                        playlist_id: None,
                        title: "Pritam".into(),
                        subtitle: "8.9M subscribers".into(),
                        artwork_url: Some(resonance_core::artwork_gen::artist_avatar_uri(
                            "UC_related_04",
                            "Pritam",
                        )),
                        track_count: None,
                    },
                ],
            });
        } else {
            c.entity_loading = true;
            c.active_artist = None;
        }
    });
    if !fixture {
        live_engine::dispatch(EngineCommand::LoadArtistEntity {
            generation,
            channel_id,
        });
    }
    sync_android_back_state();
}

pub fn open_album_entity(browse_id: String) {
    let fixture = is_fixture_mode();
    let mut generation = 0u64;
    catalog_signal().update(|c| {
        c.push_entity_route(EntityRoute::Album {
            browse_id: browse_id.clone(),
        });
        c.entity_generation = c.entity_generation.wrapping_add(1);
        generation = c.entity_generation;
        c.entity_error = None;
        if fixture {
            c.entity_loading = false;
            let tracks = fixture_tracks();
            let total_duration_ms = tracks.iter().map(|t| t.duration_ms).sum();
            let first = tracks.first();
            let title = first
                .and_then(|t| t.album.as_ref().map(|a| a.title.clone()))
                .unwrap_or_else(|| "Album".to_owned());
            let artists = first.map(|t| t.artists.clone()).unwrap_or_else(|| {
                vec![ArtistRef {
                    id: None,
                    name: "Various Artists".to_owned(),
                }]
            });
            let artist_sub = artists
                .first()
                .map(|a| a.name.as_str())
                .unwrap_or("Various Artists");
            let artwork_url = first.and_then(|t| t.artwork_url.clone()).or_else(|| {
                Some(resonance_core::artwork_gen::cover_art_uri(
                    &browse_id, &title, artist_sub,
                ))
            });
            c.active_album = Some(AlbumDetail {
                browse_id: browse_id.clone(),
                audio_playlist_id: None,
                title,
                artists,
                release_year: Some("2025".to_owned()),
                release_type: "Album".to_owned(),
                description: Some("Fixture preview album.".to_owned()),
                artwork_url,
                total_duration_ms,
                tracks,
                other_versions: Vec::new(),
            });
        } else {
            c.entity_loading = true;
            c.active_album = None;
        }
    });
    if !fixture {
        live_engine::dispatch(EngineCommand::LoadAlbumEntity {
            generation,
            browse_id,
        });
    }
    sync_android_back_state();
}

pub fn toggle_subscribe_artist(channel_id: String, subscribe: bool) {
    catalog_signal().update(|c| {
        if let Some(artist) = c.active_artist.as_mut()
            && artist.channel_id == channel_id
        {
            artist.is_subscribed = subscribe;
        }
    });
    ui_signal().update(|u| {
        u.set_status_banner(if subscribe {
            "Subscribed to artist"
        } else {
            "Unsubscribed from artist"
        });
    });
}

// ── Library, Cache & Offline Vault ───────────────────────────────────────────

pub fn library_playlists() -> Vec<LibraryCollectionRef> {
    library_signal().with(|l| l.playlists.clone())
}

pub fn library_albums() -> Vec<LibraryCollectionRef> {
    library_signal().with(|l| l.albums.clone())
}

pub fn library_artists() -> Vec<LibraryCollectionRef> {
    library_signal().with(|l| l.artists.clone())
}

pub fn liked_tracks() -> Vec<Track> {
    library_signal().with(|l| l.liked_tracks.clone())
}

pub fn is_track_liked(track_id: &str) -> bool {
    library_signal().with(|l| l.is_track_liked(track_id))
}

pub fn is_current_disliked() -> bool {
    let cur_id = playback_signal().with(|p| p.player.current_track.as_ref().map(|t| t.id.clone()));
    cur_id.is_some_and(|id| library_signal().with(|l| l.disliked_ids.contains(&id)))
}

pub fn library_filter() -> LibraryFilter {
    library_signal().with(|l| l.library_filter)
}

pub fn set_library_filter(filter: LibraryFilter) {
    library_signal().update(|l| l.library_filter = filter);
}

pub fn library_search_query() -> String {
    library_signal().with(|l| l.library_search_query.clone())
}

pub fn set_library_search_query(q: &str) {
    library_signal().update(|l| l.library_search_query = q.to_owned());
}

pub fn history_entries() -> Vec<HistoryEntry> {
    library_signal().with(|l| l.history.clone())
}

pub fn all_library_songs() -> Vec<Track> {
    let queue_items = playback_signal().with(|p| p.player.queue.items.clone());
    let home = catalog_signal().with(|c| c.home_sections.clone());
    library_signal()
        .with(|l| super::library_slice::collect_unique_songs(&queue_items, &l.liked_tracks, &home))
}

pub fn filtered_library_tracks(filter: LibraryFilter, query: &str, sort_asc: bool) -> Vec<Track> {
    let all_songs = if filter == LibraryFilter::Songs {
        all_library_songs()
    } else {
        Vec::new()
    };
    library_signal().with(|l| l.tracks_for_filter(filter, all_songs, query, sort_asc))
}

pub fn cache_stats() -> CacheStats {
    library_signal().with(|l| l.cache_stats)
}

pub fn clear_caches() {
    library_signal().update(|l| l.clear_transient_caches());
    ui_signal().update(|u| u.set_status_banner("Cleared audio, artwork, and metadata caches"));
    if !is_fixture_mode() {
        live_engine::dispatch(EngineCommand::ClearCaches);
    }
}

pub fn downloads_list() -> Vec<DownloadRecord> {
    library_signal().with(|l| l.downloads_list())
}

pub fn download_record(video_id: &str) -> Option<DownloadRecord> {
    library_signal().with(|l| l.downloads.get(video_id).cloned())
}

pub fn enqueue_download(track: Track) {
    if is_fixture_mode() {
        library_signal().update(|l| l.enqueue_fixture_download(track));
        return;
    }
    live_engine::dispatch(EngineCommand::EnqueueDownload(track));
}

pub fn pause_download(video_id: &str) {
    if !is_fixture_mode() {
        live_engine::dispatch(EngineCommand::PauseDownload(video_id.to_owned()));
    }
}

pub fn resume_download(video_id: &str) {
    if !is_fixture_mode() {
        live_engine::dispatch(EngineCommand::ResumeDownload(video_id.to_owned()));
    }
}

pub fn cancel_download(video_id: &str) {
    if !is_fixture_mode() {
        live_engine::dispatch(EngineCommand::CancelDownload(video_id.to_owned()));
    }
}

pub fn delete_download(video_id: &str) {
    if is_fixture_mode() {
        library_signal().update(|l| {
            l.downloads.remove(video_id);
        });
        return;
    }
    live_engine::dispatch(EngineCommand::DeleteDownload(video_id.to_owned()));
}

pub fn pinned_collections() -> Vec<PinnedCollection> {
    library_signal().with(|l| l.pinned_collections.clone())
}

pub fn pin_collection(
    id: String,
    kind: PinnedCollectionKind,
    title: String,
    subtitle: Option<String>,
    artwork_url: Option<String>,
    tracks: Vec<Track>,
) {
    if is_fixture_mode() {
        let now = resonance_core::unix_secs();
        library_signal().update(|l| {
            l.pinned_collections.retain(|c| c.id != id);
            l.pinned_collections.push(PinnedCollection {
                id,
                kind,
                title,
                subtitle,
                artwork_url,
                pinned_at_unix_secs: now,
                tracks,
            });
        });
        return;
    }
    live_engine::dispatch(EngineCommand::PinCollection {
        id,
        kind,
        title,
        subtitle,
        artwork_url,
        tracks,
    });
}

pub fn unpin_collection(collection_id: &str) {
    if is_fixture_mode() {
        library_signal().update(|l| {
            l.pinned_collections.retain(|c| c.id != collection_id);
        });
        return;
    }
    live_engine::dispatch(EngineCommand::UnpinCollection(collection_id.to_owned()));
}

// ── Optimistic Mutations ─────────────────────────────────────────────────────

fn parse_playlist_privacy(label: &str) -> resonance_contract::PlaylistPrivacy {
    match label.trim().to_ascii_lowercase().as_str() {
        "public" => resonance_contract::PlaylistPrivacy::Public,
        "unlisted" => resonance_contract::PlaylistPrivacy::Unlisted,
        _ => resonance_contract::PlaylistPrivacy::Private,
    }
}

pub fn create_local_playlist_and_add(title: &str, privacy: &str, track: Track) {
    let live = !is_fixture_mode();
    let signed_in = settings_signal().with(|s| s.signed_in);
    let mut created_id = String::new();
    let mut created_title = String::new();
    let mut l = library_signal().get_untracked();
    mutations_signal().update(|m| {
        let created = m.create_local_playlist(title, privacy, &mut l);
        created_id = created.browse_id.clone();
        created_title = created.title.clone();
        if let Some(pl) = l.playlists.first_mut() {
            pl.track_count = Some(1);
        }
        if live && signed_in {
            m.pending_mutations += 1;
        }
    });
    library_signal().set(l);
    let track_id = track.id.clone();
    ui_signal().update(|u| {
        u.add_to_playlist_track = None;
        u.set_status_banner(if live && signed_in {
            format!("Created \"{created_title}\" and added \"{}\"", track.title)
        } else {
            format!(
                "Created local playlist \"{created_title}\" and added \"{}\"",
                track.title
            )
        });
    });
    if live && signed_in {
        live_engine::dispatch(EngineCommand::CreatePlaylist {
            local_temp_id: created_id,
            title: created_title,
            description: String::new(),
            privacy: parse_playlist_privacy(privacy),
            initial_video_ids: vec![track_id],
        });
    }
}

pub fn create_playlist(title: &str, privacy: &str) {
    let live = !is_fixture_mode();
    let signed_in = settings_signal().with(|s| s.signed_in);
    let mut created_id = String::new();
    let mut created_title = String::new();
    let mut l = library_signal().get_untracked();
    mutations_signal().update(|m| {
        let created = m.create_local_playlist(title, privacy, &mut l);
        created_id = created.browse_id.clone();
        created_title = created.title.clone();
        if live && signed_in {
            m.pending_mutations += 1;
        }
    });
    library_signal().set(l);
    ui_signal().update(|u| {
        u.set_status_banner(format!("Created playlist \"{created_title}\""));
    });
    if live && signed_in {
        live_engine::dispatch(EngineCommand::CreatePlaylist {
            local_temp_id: created_id,
            title: created_title,
            description: String::new(),
            privacy: parse_playlist_privacy(privacy),
            initial_video_ids: Vec::new(),
        });
    }
}

pub fn save_queue_as_playlist() {
    let tracks = playback_signal().with(|p| p.player.queue.items.clone());
    if tracks.is_empty() {
        ui_signal().update(|u| u.set_status_banner("Queue is empty"));
        return;
    }
    let live = !is_fixture_mode();
    let signed_in = settings_signal().with(|s| s.signed_in);
    let title = tracks
        .first()
        .map(|t| format!("Queue Mix — {}", t.title))
        .unwrap_or_else(|| "Saved Queue".to_owned());
    let video_ids: Vec<String> = tracks.iter().map(|t| t.id.clone()).collect();
    let track_count = video_ids.len();

    let mut created_id = String::new();
    let mut created_title = String::new();
    let mut l = library_signal().get_untracked();
    mutations_signal().update(|m| {
        let created = m.create_local_playlist(&title, "private", &mut l);
        created_id = created.browse_id.clone();
        created_title = created.title.clone();
        if let Some(pl) = l.playlists.first_mut() {
            pl.track_count = Some(track_count as u32);
        }
        if live && signed_in {
            m.pending_mutations += 1;
        }
    });
    library_signal().set(l);

    ui_signal().update(|u| {
        u.set_status_banner(if live && signed_in {
            format!("Saved {track_count} tracks to \"{created_title}\" (syncing)")
        } else {
            format!("Saved {track_count} tracks to local playlist \"{created_title}\"")
        });
    });

    if live && signed_in {
        live_engine::dispatch(EngineCommand::CreatePlaylist {
            local_temp_id: created_id,
            title: created_title,
            description: "Saved from Raag playback queue".to_owned(),
            privacy: resonance_contract::PlaylistPrivacy::Private,
            initial_video_ids: video_ids,
        });
    }
}

pub fn rename_playlist(playlist_id: String, new_title: String) {
    let clean = new_title.trim().to_owned();
    if clean.is_empty() {
        return;
    }
    let live = !is_fixture_mode();
    let signed_in = settings_signal().with(|s| s.signed_in);
    let mut renamed = false;
    let mut l = library_signal().get_untracked();
    mutations_signal().update(|m| {
        renamed = m.rename_local_playlist(&playlist_id, &clean, &mut l);
        if renamed && live && signed_in {
            m.pending_mutations += 1;
        }
    });
    library_signal().set(l);
    if renamed {
        catalog_signal().update(|c| {
            if let Some(col) = c.selected_collection.as_mut()
                && col.id == playlist_id
            {
                col.title = clean.clone();
            }
        });
        ui_signal().update(|u| u.set_status_banner(format!("Renamed playlist to \"{clean}\"")));
        if live && signed_in {
            live_engine::dispatch(EngineCommand::RenamePlaylist {
                playlist_id,
                new_title: clean,
            });
        }
    }
}

pub fn delete_playlist(playlist_id: String) {
    let live = !is_fixture_mode();
    let signed_in = settings_signal().with(|s| s.signed_in);
    let mut deleted = false;
    let mut l = library_signal().get_untracked();
    mutations_signal().update(|m| {
        deleted = m.delete_local_playlist(&playlist_id, &mut l);
        if deleted && live && signed_in {
            m.pending_mutations += 1;
        }
    });
    library_signal().set(l);
    if deleted {
        catalog_signal().update(|c| {
            if c.selected_collection
                .as_ref()
                .is_some_and(|col| col.id == playlist_id)
            {
                c.selected_collection = None;
            }
        });
        ui_signal().update(|u| u.set_status_banner("Deleted playlist"));
        if live && signed_in {
            live_engine::dispatch(EngineCommand::DeletePlaylist { playlist_id });
        }
    }
}

pub fn add_track_to_playlist(playlist_id: String, playlist_title: String, track: Track) {
    let live = !is_fixture_mode();
    let signed_in = settings_signal().with(|s| s.signed_in);
    let op = PlaylistEditOp::AddVideo {
        video_id: track.id.clone(),
    };
    let mut dispatch_cmd = None;
    let mut c = catalog_signal().get_untracked();
    let mut l = library_signal().get_untracked();
    mutations_signal().update(|m| {
        dispatch_cmd = m.apply_playlist_edit(
            &playlist_id,
            &op,
            Some(track),
            &mut c,
            &mut l,
            live,
            signed_in,
        );
    });
    catalog_signal().set(c);
    library_signal().set(l);
    ui_signal().update(|u| {
        u.add_to_playlist_track = None;
        u.set_status_banner(format!("Added to {playlist_title}"));
    });
    if let Some((playlist_id, op)) = dispatch_cmd {
        live_engine::dispatch(EngineCommand::EditPlaylist { playlist_id, op });
    }
}

pub fn remove_track_from_playlist(playlist_id: String, video_id: String) {
    let live = !is_fixture_mode();
    let signed_in = settings_signal().with(|s| s.signed_in);
    let op = PlaylistEditOp::RemoveVideo {
        video_id: video_id.clone(),
        set_video_id: video_id,
    };
    let mut dispatch_cmd = None;
    let mut c = catalog_signal().get_untracked();
    let mut l = library_signal().get_untracked();
    mutations_signal().update(|m| {
        dispatch_cmd =
            m.apply_playlist_edit(&playlist_id, &op, None, &mut c, &mut l, live, signed_in);
    });
    catalog_signal().set(c);
    library_signal().set(l);
    ui_signal().update(|u| u.set_status_banner("Removed from playlist"));
    if let Some((playlist_id, op)) = dispatch_cmd {
        live_engine::dispatch(EngineCommand::EditPlaylist { playlist_id, op });
    }
}

pub fn move_playlist_track(
    playlist_id: String,
    video_id: String,
    predecessor_video_id: Option<String>,
) {
    let live = !is_fixture_mode();
    let signed_in = settings_signal().with(|s| s.signed_in);
    let op = PlaylistEditOp::MoveVideoBefore {
        set_video_id: video_id,
        predecessor_set_video_id: predecessor_video_id,
    };
    let mut dispatch_cmd = None;
    let mut c = catalog_signal().get_untracked();
    let mut l = library_signal().get_untracked();
    mutations_signal().update(|m| {
        dispatch_cmd =
            m.apply_playlist_edit(&playlist_id, &op, None, &mut c, &mut l, live, signed_in);
    });
    catalog_signal().set(c);
    library_signal().set(l);
    if let Some((playlist_id, op)) = dispatch_cmd {
        live_engine::dispatch(EngineCommand::EditPlaylist { playlist_id, op });
    }
}

pub fn toggle_like_current() {
    let live = !is_fixture_mode();
    let signed_in = settings_signal().with(|s| s.signed_in);
    let mut dispatch_cmd = None;
    let mut p = playback_signal().get_untracked();
    let mut l = library_signal().get_untracked();
    mutations_signal().update(|m| {
        dispatch_cmd = m.toggle_like_current(&mut p, &mut l, live, signed_in);
    });
    playback_signal().set(p);
    library_signal().set(l);
    if let Some((video_id, action)) = dispatch_cmd {
        live_engine::dispatch(EngineCommand::SetLike { video_id, action });
    }
}

pub fn toggle_like_track(track: Track) {
    let live = !is_fixture_mode();
    let signed_in = settings_signal().with(|s| s.signed_in);
    let mut dispatch_cmd = None;
    let mut p = playback_signal().get_untracked();
    let mut l = library_signal().get_untracked();
    mutations_signal().update(|m| {
        dispatch_cmd = m.toggle_like_track(track, &mut p, &mut l, live, signed_in);
    });
    playback_signal().set(p);
    library_signal().set(l);
    if let Some((video_id, action)) = dispatch_cmd {
        live_engine::dispatch(EngineCommand::SetLike { video_id, action });
    }
}

pub fn toggle_dislike_current() {
    let live = !is_fixture_mode();
    let signed_in = settings_signal().with(|s| s.signed_in);
    let mut dispatch_cmd = None;
    let mut banner = None;
    let mut p = playback_signal().get_untracked();
    let mut l = library_signal().get_untracked();
    mutations_signal().update(|m| {
        let (cmd, msg) = m.toggle_dislike_current(&mut p, &mut l, live, signed_in);
        dispatch_cmd = cmd;
        banner = msg;
    });
    playback_signal().set(p);
    library_signal().set(l);
    if let Some(msg) = banner {
        ui_signal().update(|u| u.set_status_banner(msg));
    }
    if let Some((video_id, action)) = dispatch_cmd {
        live_engine::dispatch(EngineCommand::SetLike { video_id, action });
    }
}
