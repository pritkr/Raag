//! Catalog, Home shelves, Mood filters, Search, and Collection detail slice (`CatalogSlice`).

use std::collections::{HashMap, HashSet};

use nsh_core::prelude::SharedString;
use resonance_contract::{
    AlbumDetail, ArtistDetail, ExplorePage, HomeItem, HomeSection, LibraryCollectionRef,
    MoodCategory, Playlist, SearchCategory, SearchResults, Track,
};
use resonance_core::fixture::{fixture_home_sections, fixture_tracks};
use resonance_core::offline::CollectionOfflineProgress;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntityRoute {
    Artist { channel_id: String },
    Album { browse_id: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SearchFilter {
    #[default]
    All,
    Songs,
    Videos,
    Albums,
    Playlists,
    Artists,
    Podcasts,
}

impl SearchFilter {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Songs => "Songs",
            Self::Videos => "Videos",
            Self::Albums => "Albums",
            Self::Playlists => "Playlists",
            Self::Artists => "Artists",
            Self::Podcasts => "Podcasts",
        }
    }

    pub fn is_collection_only(self) -> bool {
        matches!(
            self,
            Self::Albums | Self::Playlists | Self::Artists | Self::Podcasts
        )
    }

    pub fn as_search_category(self) -> SearchCategory {
        match self {
            Self::All => SearchCategory::All,
            Self::Songs | Self::Videos => SearchCategory::Songs,
            Self::Albums => SearchCategory::Albums,
            Self::Playlists => SearchCategory::Playlists,
            Self::Artists => SearchCategory::Artists,
            Self::Podcasts => SearchCategory::Podcasts,
        }
    }

    pub fn params(self) -> Option<&'static str> {
        match self {
            Self::All => None,
            Self::Songs => Some("EgWKAQIIAWoKEAMQBBAJEAoQBQ%3D%3D"),
            Self::Videos => Some("EgWKAQIQAWoKEAMQBBAJEAoQBQ%3D%3D"),
            Self::Albums => Some("EgWKAQIYAWoKEAMQBBAJEAoQBQ%3D%3D"),
            Self::Playlists => Some("EgeKAQQoAEABagoQAxAEEAkQChAF"),
            Self::Artists => Some("EgWKAQIgAWoKEAMQBBAJEAoQBQ%3D%3D"),
            Self::Podcasts => Some("EgWKAQJQAWoKEAMQBBAJEAoQBQ%3D%3D"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarPlaylist {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub artwork_url: Option<String>,
    pub is_liked_auto: bool,
}

pub fn filter_tracks_for_mode(tracks: &[Track], filter: SearchFilter) -> Vec<Track> {
    match filter {
        SearchFilter::All | SearchFilter::Videos => tracks.to_vec(),
        SearchFilter::Songs => tracks
            .iter()
            .filter(|t| t.duration_ms > 0)
            .cloned()
            .collect(),
        SearchFilter::Albums
        | SearchFilter::Playlists
        | SearchFilter::Artists
        | SearchFilter::Podcasts => tracks
            .iter()
            .filter(|t| t.album.as_ref().is_some_and(|a| !a.title.is_empty()))
            .cloned()
            .collect(),
    }
}

/// Mood keyword affinity used for local personalization of `Listen again` & `Song mixes`
/// even when the user is logged out or browsing in offline/fixture mode.
fn mood_affinity_score(mood: &str, title: &str, artist: &str, subtitle: &str) -> u32 {
    let m = mood.to_lowercase();
    let hay = format!("{title} {artist} {subtitle}").to_lowercase();
    if hay.contains(&m) {
        return 100;
    }
    let keywords: &[&str] = match m.as_str() {
        "romance" => &[
            "love",
            "mush",
            "tum hi ho",
            "raataan",
            "kesariya",
            "apna",
            "maheroo",
            "heartbreak",
            "chaleya",
        ],
        "relax" | "sleep" => &[
            "acoustic",
            "unplugged",
            "chill",
            "monsoon",
            "midnight",
            "amber",
            "horizon",
            "lo-fi",
            "nocturne",
        ],
        "feel good" | "party" => &[
            "chaleya", "kesariya", "desi", "pop", "anthem", "supermix", "boost", "maheroo",
        ],
        "energize" | "workout" => &[
            "pulse",
            "adrenaline",
            "boost",
            "synth",
            "tokyo",
            "neon",
            "subterranean",
            "concrete",
        ],
        "focus" | "commute" => &[
            "nocturne",
            "telemetry",
            "synth",
            "echo",
            "midnight",
            "acoustic",
            "indie",
            "sessions",
        ],
        "sad" => &[
            "heartbreak",
            "tum hi ho",
            "monsoon",
            "apna",
            "unplugged",
            "rain",
        ],
        "podcasts" => &["session", "live", "studio", "desk", "recap", "acoustic"],
        _ => &[],
    };
    keywords.iter().filter(|kw| hay.contains(**kw)).count() as u32 * 25
}

fn is_listen_again_section(sec: &HomeSection) -> bool {
    let id = sec.id.to_lowercase();
    let title = sec.title.to_lowercase();
    id == "listen-again" || title == "listen again" || title.contains("listen again")
}

fn is_song_mixes_section(sec: &HomeSection) -> bool {
    let id = sec.id.to_lowercase();
    let title = sec.title.to_lowercase();
    id == "song-mixes"
        || title == "song mixes"
        || title == "quick picks"
        || title.contains("song mix")
}

/// Guarantees that the Home feed ALWAYS starts with personalized `Listen again` (#1)
/// and `Song mixes` (#2) — even for logged-out anonymous users — seamlessly blending
/// local play history, liked tracks, active mood filter, and upstream/curated shelves.
pub fn personalize_home_sections(
    raw_sections: &[HomeSection],
    recent_tracks: &[Track],
    liked_tracks: &[Track],
    active_mood: Option<&str>,
) -> Vec<HomeSection> {
    let fallback_sections = fixture_home_sections();
    let base_sections: Vec<HomeSection> = if raw_sections.is_empty() {
        fallback_sections.clone()
    } else {
        raw_sections.to_vec()
    };

    // Collect pool of candidate tracks from upstream feed + curated fallback mixes
    let mut feed_tracks: Vec<Track> = Vec::new();
    let mut feed_listen_items: Vec<HomeItem> = Vec::new();
    let mut feed_mix_tracks: Vec<Track> = Vec::new();

    for sec in &base_sections {
        if is_listen_again_section(sec) {
            feed_listen_items.extend(sec.items.iter().cloned());
        } else if is_song_mixes_section(sec) {
            for item in &sec.items {
                if let HomeItem::Track(t) = item {
                    feed_mix_tracks.push(t.clone());
                }
            }
        }
        for item in &sec.items {
            if let HomeItem::Track(t) = item {
                feed_tracks.push(t.clone());
            }
        }
    }

    let curated_tracks: Vec<Track> = fallback_sections
        .iter()
        .flat_map(|s| s.items.iter())
        .filter_map(|i| match i {
            HomeItem::Track(t) => Some(t.clone()),
            HomeItem::Collection { .. } => None,
        })
        .collect();

    // 1. Build Section 0: "Listen again" (local recent plays -> liked -> upstream listen again -> feed/curated tracks)
    let mut listen_items: Vec<HomeItem> = Vec::new();
    let mut seen_listen_ids: HashSet<String> = HashSet::new();

    let push_listen_track = |t: &Track, out: &mut Vec<HomeItem>, seen: &mut HashSet<String>| {
        if !t.id.is_empty() && seen.insert(t.id.clone()) {
            out.push(HomeItem::Track(t.clone()));
        }
    };

    for t in recent_tracks {
        push_listen_track(t, &mut listen_items, &mut seen_listen_ids);
    }
    for t in liked_tracks {
        push_listen_track(t, &mut listen_items, &mut seen_listen_ids);
    }
    for item in &feed_listen_items {
        let key = match item {
            HomeItem::Track(t) => t.id.clone(),
            HomeItem::Collection { browse_id, .. } => browse_id.clone(),
        };
        if !key.is_empty() && seen_listen_ids.insert(key) {
            listen_items.push(item.clone());
        }
    }
    for t in &feed_tracks {
        if listen_items.len() >= 10 {
            break;
        }
        push_listen_track(t, &mut listen_items, &mut seen_listen_ids);
    }
    for t in &curated_tracks {
        if listen_items.len() >= 8 {
            break;
        }
        push_listen_track(t, &mut listen_items, &mut seen_listen_ids);
    }

    // If a mood pill is active, bubble mood-aligned items to the front (keeping the #1 most recent play if present)
    if let Some(mood) = active_mood {
        let pinned_first = if !recent_tracks.is_empty() && !listen_items.is_empty() {
            Some(listen_items.remove(0))
        } else {
            None
        };
        listen_items.sort_by(|a, b| {
            let score = |it: &HomeItem| match it {
                HomeItem::Track(t) => mood_affinity_score(
                    mood,
                    &t.title,
                    &t.artist_display(),
                    t.album.as_ref().map(|a| a.title.as_str()).unwrap_or(""),
                ),
                HomeItem::Collection {
                    title, subtitle, ..
                } => mood_affinity_score(mood, title, "", subtitle),
            };
            score(b).cmp(&score(a))
        });
        if let Some(first) = pinned_first {
            listen_items.insert(0, first);
        }
    }
    listen_items.truncate(12);

    // 2. Build Section 1: "Song mixes" (compact 3-column mix rows personalized for mood + taste)
    let mut mix_candidates: Vec<Track> = Vec::new();
    let mut seen_mix_ids: HashSet<String> = HashSet::new();
    let mut push_mix = |t: &Track| {
        if !t.id.is_empty() && seen_mix_ids.insert(t.id.clone()) {
            mix_candidates.push(t.clone());
        }
    };

    for t in &feed_mix_tracks {
        push_mix(t);
    }
    // Blend additional feed & curated mix songs so mixes feel fresh and never duplicate Listen again's top item first
    for t in &curated_tracks {
        if !recent_tracks.first().is_some_and(|r| r.id == t.id) {
            push_mix(t);
        }
    }
    for t in &feed_tracks {
        push_mix(t);
    }
    for t in liked_tracks {
        push_mix(t);
    }
    for t in recent_tracks {
        push_mix(t);
    }

    if let Some(mood) = active_mood {
        mix_candidates.sort_by(|a, b| {
            let sa = mood_affinity_score(
                mood,
                &a.title,
                &a.artist_display(),
                a.album.as_ref().map(|x| x.title.as_str()).unwrap_or(""),
            );
            let sb = mood_affinity_score(
                mood,
                &b.title,
                &b.artist_display(),
                b.album.as_ref().map(|x| x.title.as_str()).unwrap_or(""),
            );
            sb.cmp(&sa)
        });
    }
    mix_candidates.truncate(9);
    let song_mix_items: Vec<HomeItem> = mix_candidates.into_iter().map(HomeItem::Track).collect();

    let mut out = vec![
        HomeSection {
            id: "listen-again".into(),
            title: "Listen again".into(),
            items: listen_items,
        },
        HomeSection {
            id: "song-mixes".into(),
            title: "Song mixes".into(),
            items: song_mix_items,
        },
    ];

    // 3. Append remaining upstream sections (excluding duplicate listen-again / song-mixes)
    let mut has_mixed_for_you = false;
    let mut has_similar_to = false;
    for sec in base_sections {
        if is_listen_again_section(&sec) || is_song_mixes_section(&sec) {
            continue;
        }
        let tl = sec.title.to_lowercase();
        if tl.contains("mixed for you") || tl.contains("daily discover") {
            has_mixed_for_you = true;
        }
        if tl.starts_with("similar to") {
            has_similar_to = true;
        }
        if !sec.items.is_empty() {
            out.push(sec);
        }
    }

    // Ensure "Mixed for you" exists for logged-out personalization
    if !has_mixed_for_you
        && let Some(mut discover) = fallback_sections
            .iter()
            .find(|s| s.id == "daily-discover")
            .cloned()
    {
        discover.id = "mixed-for-you".into();
        discover.title = "Mixed for you".into();
        out.insert(2.min(out.len()), discover);
    }

    // Add dynamic "Similar to <Artist>" shelf derived from local recent or liked artist
    let recent_seed_artist = recent_tracks
        .first()
        .and_then(|t| t.artists.first())
        .map(|a| a.name.clone())
        .filter(|n| !n.trim().is_empty());
    let liked_seed_artist = liked_tracks
        .first()
        .and_then(|t| t.artists.first())
        .map(|a| a.name.clone())
        .filter(|n| !n.trim().is_empty());

    let dynamic_artist = if let Some(artist_name) = recent_seed_artist {
        let target = format!("similar to {}", artist_name.to_lowercase());
        if out.iter().any(|s| s.title.to_lowercase() == target) {
            None
        } else {
            Some(artist_name)
        }
    } else if !has_similar_to {
        liked_seed_artist
    } else {
        None
    };

    if let Some(artist_name) = dynamic_artist {
        let mut sim_items: Vec<HomeItem> = Vec::new();
        let mut seen_sim: HashSet<String> = HashSet::new();
        for t in feed_tracks.iter().chain(curated_tracks.iter()) {
            if seen_sim.insert(t.id.clone()) {
                sim_items.push(HomeItem::Track(t.clone()));
            }
            if sim_items.len() >= 6 {
                break;
            }
        }
        if !sim_items.is_empty() {
            out.push(HomeSection {
                id: "similar-to-artist".into(),
                title: format!("Similar to {artist_name}"),
                items: sim_items,
            });
        }
    }

    out
}

#[derive(Clone)]
pub struct CatalogSlice {
    pub raw_home_sections: Vec<HomeSection>,
    pub home_sections: Vec<HomeSection>,
    pub explore_sections: Vec<HomeSection>,
    pub explore_page: Option<ExplorePage>,
    pub explore_loading: bool,
    pub explore_error: Option<String>,
    pub home_mood_chips: Vec<MoodCategory>,
    pub mood_playlists: Vec<LibraryCollectionRef>,
    pub home_loading: bool,
    pub home_error: Option<String>,
    pub selected_mood: Option<String>,
    pub section_pages: HashMap<String, usize>,
    pub search_query: String,
    pub search_filter: SearchFilter,
    pub search_history: Vec<String>,
    pub search_all_tracks: Vec<Track>,
    pub search_results: Vec<Track>,
    pub search_albums: Vec<Playlist>,
    pub search_suggestions: Vec<String>,
    pub search_continuation: Option<String>,
    pub search_plays: HashMap<String, String>,
    pub search_generation: u64,
    pub collection_generation: u64,
    pub mood_generation: u64,
    pub search_loading: bool,
    pub search_error: Option<String>,
    pub selected_collection: Option<Playlist>,
    pub collection_loading: bool,
    pub collection_error: Option<String>,
    pub collection_search_query: String,
    pub collection_sort_asc: bool,
    pub entity_history: Vec<EntityRoute>,
    pub entity_pos: usize,
    pub entity_generation: u64,
    pub entity_loading: bool,
    pub entity_error: Option<String>,
    pub active_artist: Option<ArtistDetail>,
    pub active_album: Option<AlbumDetail>,
    pub album_offline_progress: CollectionOfflineProgress,
}

impl Default for CatalogSlice {
    fn default() -> Self {
        Self::new(super::is_fixture_mode())
    }
}

impl CatalogSlice {
    pub fn new(fixture: bool) -> Self {
        let raw_home_sections = if fixture {
            fixture_home_sections()
        } else {
            Vec::new()
        };
        let home_sections = if fixture {
            let liked: Vec<Track> = fixture_tracks()
                .into_iter()
                .filter(|t| t.is_liked)
                .collect();
            personalize_home_sections(&raw_home_sections, &[], &liked, None)
        } else {
            Vec::new()
        };
        let initial_search = if fixture {
            fixture_tracks()
        } else {
            Vec::new()
        };

        Self {
            raw_home_sections,
            home_sections,
            explore_sections: Vec::new(),
            explore_page: None,
            explore_loading: false,
            explore_error: None,
            home_mood_chips: Vec::new(),
            mood_playlists: Vec::new(),
            home_loading: !fixture,
            home_error: None,
            selected_mood: None,
            section_pages: HashMap::new(),
            search_query: String::new(),
            search_filter: SearchFilter::All,
            search_history: Vec::new(),
            search_all_tracks: initial_search.clone(),
            search_results: initial_search,
            search_albums: Vec::new(),
            search_suggestions: Vec::new(),
            search_continuation: None,
            search_plays: HashMap::new(),
            search_generation: 0,
            collection_generation: 0,
            mood_generation: 0,
            search_loading: false,
            search_error: None,
            selected_collection: None,
            collection_loading: false,
            collection_error: None,
            collection_search_query: String::new(),
            collection_sort_asc: false,
            entity_history: Vec::new(),
            entity_pos: 0,
            entity_generation: 0,
            entity_loading: false,
            entity_error: None,
            active_artist: None,
            active_album: None,
            album_offline_progress: CollectionOfflineProgress::Unpinned,
        }
    }

    pub fn repersonalize_home(&mut self, recent_tracks: &[Track], liked_tracks: &[Track]) {
        if self.raw_home_sections.is_empty() && self.home_loading {
            return;
        }
        self.home_sections = personalize_home_sections(
            &self.raw_home_sections,
            recent_tracks,
            liked_tracks,
            self.selected_mood.as_deref(),
        );
    }

    pub fn apply_home_loaded(
        &mut self,
        res: Result<Vec<HomeSection>, String>,
        recent_tracks: &[Track],
        liked_tracks: &[Track],
    ) {
        self.home_loading = false;
        match res {
            Ok(sections) => {
                self.raw_home_sections = sections;
                self.home_sections = personalize_home_sections(
                    &self.raw_home_sections,
                    recent_tracks,
                    liked_tracks,
                    self.selected_mood.as_deref(),
                );
                self.home_error = None;
            }
            Err(err) => {
                self.home_error = Some(err);
            }
        }
    }

    pub fn apply_home_mood_loaded(
        &mut self,
        mood: Option<String>,
        chips: Vec<MoodCategory>,
        res: Result<Vec<HomeSection>, String>,
        recent_tracks: &[Track],
        liked_tracks: &[Track],
    ) {
        self.home_loading = false;
        if !chips.is_empty() {
            self.home_mood_chips = chips;
        }
        match res {
            Ok(sections) => {
                self.selected_mood = mood;
                self.raw_home_sections = sections;
                self.home_sections = personalize_home_sections(
                    &self.raw_home_sections,
                    recent_tracks,
                    liked_tracks,
                    self.selected_mood.as_deref(),
                );
                self.home_error = None;
            }
            Err(err) => {
                self.home_error = Some(err);
            }
        }
    }

    pub fn apply_explore_loaded(&mut self, res: Result<Vec<HomeSection>, String>) {
        if let Ok(sections) = res {
            self.explore_sections = sections;
        }
    }

    pub fn apply_explore_page(&mut self, res: Result<ExplorePage, String>) {
        self.explore_loading = false;
        match res {
            Ok(page) => {
                self.explore_error = None;
                if !page.charts.is_empty() {
                    self.explore_sections = page.charts.clone();
                }
                if !page.moods_and_genres.is_empty() && self.home_mood_chips.is_empty() {
                    self.home_mood_chips = page.moods_and_genres.clone();
                }
                self.explore_page = Some(page);
            }
            Err(err) => {
                self.explore_error = Some(err);
            }
        }
    }

    pub fn apply_album_loaded_gen(&mut self, generation: u64, res: Result<AlbumDetail, String>) {
        if self.entity_generation != generation {
            return;
        }
        self.entity_loading = false;
        match res {
            Ok(album) => {
                self.active_album = Some(album);
                self.entity_error = None;
            }
            Err(err) => {
                self.entity_error = Some(err);
            }
        }
    }

    pub fn apply_artist_loaded_gen(&mut self, generation: u64, res: Result<ArtistDetail, String>) {
        if self.entity_generation != generation {
            return;
        }
        self.entity_loading = false;
        match res {
            Ok(artist) => {
                self.active_artist = Some(artist);
                self.entity_error = None;
            }
            Err(err) => {
                self.entity_error = Some(err);
            }
        }
    }

    pub fn apply_mood_playlists(
        &mut self,
        mood: Option<String>,
        res: Result<Vec<LibraryCollectionRef>, String>,
    ) {
        self.apply_mood_playlists_gen(self.mood_generation, mood, res);
    }

    pub fn apply_mood_playlists_gen(
        &mut self,
        generation: u64,
        mood: Option<String>,
        res: Result<Vec<LibraryCollectionRef>, String>,
    ) {
        if self.mood_generation != generation {
            return;
        }
        self.selected_mood = mood;
        if let Ok(playlists) = res {
            self.mood_playlists = playlists;
        }
    }

    pub fn apply_search_suggestions(&mut self, prefix: &str, suggestions: Vec<String>) {
        if self.search_query == prefix {
            self.search_suggestions = suggestions;
        }
    }

    /// Records a search query in MRU-deduplicated local history (capped at 50 entries).
    pub fn record_search_history(&mut self, query: &str) {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return;
        }
        self.search_history
            .retain(|q| !q.eq_ignore_ascii_case(trimmed));
        self.search_history.insert(0, trimmed.to_owned());
        self.search_history.truncate(50);
    }

    pub fn remove_search_history_item(&mut self, query: &str) {
        self.search_history.retain(|q| q != query);
    }

    pub fn clear_search_history(&mut self) {
        self.search_history.clear();
    }

    pub fn set_home_mood_chips(&mut self, chips: Vec<MoodCategory>) {
        self.home_mood_chips = chips;
    }

    pub fn apply_search_loaded(
        &mut self,
        query: &str,
        result: Result<SearchResults, String>,
        plays: HashMap<String, String>,
    ) {
        self.apply_search_loaded_gen(self.search_generation, query, result, plays);
    }

    pub fn apply_search_loaded_gen(
        &mut self,
        generation: u64,
        query: &str,
        result: Result<SearchResults, String>,
        plays: HashMap<String, String>,
    ) {
        if self.search_generation != generation || self.search_query != query {
            return;
        }
        self.search_loading = false;
        match result {
            Ok(res) => {
                self.search_all_tracks = res.tracks;
                self.search_albums = res.albums;
                self.search_continuation = res.continuation;
                self.search_plays = plays;
                self.search_results =
                    filter_tracks_for_mode(&self.search_all_tracks, self.search_filter);
                self.search_error = None;
            }
            Err(err) => {
                self.search_error = Some(err);
            }
        }
    }

    pub fn append_search_page(&mut self, query: &str, result: Result<SearchResults, String>) {
        self.append_search_page_gen(self.search_generation, query, result);
    }

    pub fn append_search_page_gen(
        &mut self,
        generation: u64,
        query: &str,
        result: Result<SearchResults, String>,
    ) {
        if self.search_generation != generation || self.search_query != query {
            return;
        }
        self.search_loading = false;
        if let Ok(res) = result {
            let mut seen_tracks: HashSet<String> = self
                .search_all_tracks
                .iter()
                .map(|t| t.id.clone())
                .collect();
            for track in res.tracks {
                if !track.id.is_empty() && seen_tracks.insert(track.id.clone()) {
                    self.search_all_tracks.push(track);
                }
            }
            let mut seen_albums: HashSet<String> =
                self.search_albums.iter().map(|a| a.id.clone()).collect();
            for album in res.albums {
                if !album.id.is_empty() && seen_albums.insert(album.id.clone()) {
                    self.search_albums.push(album);
                }
            }
            self.search_continuation = res.continuation;
            self.search_results =
                filter_tracks_for_mode(&self.search_all_tracks, self.search_filter);
            self.search_error = None;
        }
    }

    pub fn set_search_filter(&mut self, filter: SearchFilter) {
        self.search_filter = filter;
        self.search_results = filter_tracks_for_mode(&self.search_all_tracks, filter);
    }

    pub fn search_result_ids(&self) -> Vec<SharedString> {
        self.search_results
            .iter()
            .map(|t| SharedString::from(t.id.clone()))
            .collect()
    }

    pub fn run_fixture_search(&mut self, query: String) {
        self.search_query = query.clone();
        self.search_loading = false;
        self.search_error = None;
        let ql = query.to_lowercase();
        let mut seen_ids = HashSet::new();
        let mut pool: Vec<Track> = Vec::new();
        for t in fixture_tracks() {
            if seen_ids.insert(t.id.clone()) {
                pool.push(t);
            }
        }
        let mut matched_albums: Vec<Playlist> = Vec::new();
        let mut seen_album_ids = HashSet::new();
        for sec in &self.home_sections {
            for item in &sec.items {
                match item {
                    HomeItem::Track(t) => {
                        if seen_ids.insert(t.id.clone()) {
                            pool.push(t.clone());
                        }
                    }
                    HomeItem::Collection {
                        browse_id,
                        title,
                        subtitle,
                        artwork_url,
                    } => {
                        let matches_col = ql.is_empty()
                            || title.to_lowercase().contains(&ql)
                            || subtitle.to_lowercase().contains(&ql);
                        if matches_col && seen_album_ids.insert(browse_id.clone()) {
                            matched_albums.push(Playlist {
                                id: browse_id.clone(),
                                title: title.clone(),
                                subtitle: Some(subtitle.clone()),
                                artwork_url: artwork_url.clone(),
                                tracks: Vec::new(),
                            });
                        }
                    }
                }
            }
        }
        let matched: Vec<Track> = pool
            .into_iter()
            .filter(|t| {
                ql.is_empty()
                    || t.title.to_lowercase().contains(&ql)
                    || t.artist_display().to_lowercase().contains(&ql)
                    || t.album
                        .as_ref()
                        .is_some_and(|a| a.title.to_lowercase().contains(&ql))
            })
            .collect();
        self.search_all_tracks = matched;
        self.search_albums = matched_albums;
        self.search_results = filter_tracks_for_mode(&self.search_all_tracks, self.search_filter);
    }

    pub fn begin_live_search(&mut self, query: String) {
        self.search_query = query.clone();
        self.search_error = None;
        self.search_generation = self.search_generation.wrapping_add(1);
        if query.is_empty() {
            self.search_loading = false;
            self.search_all_tracks.clear();
            self.search_results.clear();
            self.search_albums.clear();
        } else {
            self.search_loading = true;
        }
    }

    pub fn shift_section_page(
        &mut self,
        section_id: &str,
        delta: isize,
        total_items: usize,
        page_size: usize,
    ) {
        if total_items == 0 || page_size == 0 {
            return;
        }
        let max_page = total_items.saturating_sub(1) / page_size;
        let cur = self.section_pages.get(section_id).copied().unwrap_or(0) as isize;
        let next = (cur + delta).clamp(0, max_page as isize) as usize;
        self.section_pages.insert(section_id.to_owned(), next);
    }

    pub fn sidebar_playlists(&self, liked_count: usize) -> Vec<SidebarPlaylist> {
        let mut out = vec![SidebarPlaylist {
            id: "FEmusic_liked_videos".into(),
            title: "Liked Music".into(),
            subtitle: format!("Auto playlist • {liked_count} tracks"),
            artwork_url: None,
            is_liked_auto: true,
        }];
        for sec in &self.home_sections {
            for item in &sec.items {
                if let HomeItem::Collection {
                    browse_id,
                    title,
                    subtitle,
                    artwork_url,
                } = item
                    && !out.iter().any(|p| p.id == *browse_id)
                {
                    out.push(SidebarPlaylist {
                        id: browse_id.clone(),
                        title: title.clone(),
                        subtitle: subtitle.clone(),
                        artwork_url: artwork_url.clone(),
                        is_liked_auto: false,
                    });
                }
            }
        }
        out
    }

    pub fn open_collection(
        &mut self,
        fixture: bool,
        browse_id: String,
        title: String,
        subtitle: String,
        artwork_url: Option<String>,
    ) {
        self.collection_generation = self.collection_generation.wrapping_add(1);
        self.collection_loading = !fixture;
        self.collection_error = None;
        self.collection_search_query.clear();
        self.collection_sort_asc = false;
        self.selected_collection = Some(Playlist {
            id: browse_id,
            title,
            subtitle: Some(subtitle),
            artwork_url,
            tracks: if fixture {
                fixture_tracks()
            } else {
                Vec::new()
            },
        });
    }

    pub fn apply_collection_loaded_gen(&mut self, generation: u64, playlist: Playlist) -> bool {
        if self.collection_generation != generation || self.selected_collection.is_none() {
            return false;
        }
        self.collection_loading = false;
        self.collection_error = None;
        self.selected_collection = Some(playlist);
        true
    }

    pub fn apply_collection_error_gen(&mut self, generation: u64, err: String) -> bool {
        if self.collection_generation != generation || self.selected_collection.is_none() {
            return false;
        }
        self.collection_loading = false;
        self.collection_error = Some(err);
        true
    }

    pub fn close_collection(&mut self) {
        self.collection_generation = self.collection_generation.wrapping_add(1);
        self.collection_loading = false;
        self.collection_error = None;
        self.selected_collection = None;
        self.collection_search_query.clear();
    }

    pub fn current_entity_route(&self) -> Option<&EntityRoute> {
        self.entity_history.get(self.entity_pos)
    }

    pub fn push_entity_route(&mut self, route: EntityRoute) {
        if self.entity_history.is_empty() {
            self.entity_history.push(route);
            self.entity_pos = 0;
            return;
        }
        if self.entity_history.get(self.entity_pos) == Some(&route) {
            return;
        }
        self.entity_history.truncate(self.entity_pos + 1);
        self.entity_history.push(route);
        self.entity_pos = self.entity_history.len().saturating_sub(1);
    }

    pub fn can_go_back_entity(&self) -> bool {
        !self.entity_history.is_empty()
    }

    pub fn go_back_entity(&mut self) -> Option<EntityRoute> {
        if self.entity_pos > 0 {
            self.entity_pos -= 1;
            self.entity_history.get(self.entity_pos).cloned()
        } else {
            self.entity_history.clear();
            self.entity_pos = 0;
            None
        }
    }

    pub fn clear_entity_routes(&mut self) {
        self.entity_history.clear();
        self.entity_pos = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_filter_modes_narrow_fixture_results() {
        let mut slice = CatalogSlice::new(true);
        assert!(!slice.search_results.is_empty());
        slice.set_search_filter(SearchFilter::Songs);
        assert!(slice.search_results.iter().all(|t| t.duration_ms > 0));
        slice.set_search_filter(SearchFilter::Albums);
        assert!(
            slice
                .search_results
                .iter()
                .all(|t| t.album.as_ref().is_some_and(|a| !a.title.is_empty()))
        );
    }

    #[test]
    fn section_paging_clamps_to_valid_bounds() {
        let mut slice = CatalogSlice::new(true);
        slice.shift_section_page("quick", -5, 10, 4);
        assert_eq!(slice.section_pages.get("quick").copied(), Some(0));
        slice.shift_section_page("quick", 10, 10, 4);
        assert_eq!(slice.section_pages.get("quick").copied(), Some(2));
    }

    #[test]
    fn logged_out_feed_always_places_listen_again_and_song_mixes_first() {
        let anonymous_raw = vec![HomeSection {
            id: "trending".into(),
            title: "Trending songs".into(),
            items: vec![HomeItem::Collection {
                browse_id: "VLPL_TREND".into(),
                title: "Global Top 100".into(),
                subtitle: "Chart".into(),
                artwork_url: None,
            }],
        }];
        let out = personalize_home_sections(&anonymous_raw, &[], &[], None);
        assert!(out.len() >= 3);
        assert_eq!(out[0].title, "Listen again");
        assert!(!out[0].items.is_empty());
        assert_eq!(out[1].title, "Song mixes");
        assert!(!out[1].items.is_empty());
    }

    #[test]
    fn local_play_history_bubbles_to_top_of_listen_again_and_adds_similar_shelf() {
        let mut played = fixture_tracks()[2].clone();
        played.id = "recent-played-99".into();
        played.title = "Monsoon Echoes".into();
        let out = personalize_home_sections(&fixture_home_sections(), &[played.clone()], &[], None);
        assert_eq!(out[0].title, "Listen again");
        assert!(
            matches!(&out[0].items[0], HomeItem::Track(t) if t.id == "recent-played-99"),
            "expected recently played track first, got {:?}",
            out[0].items[0]
        );
        assert!(
            out.iter().any(|s| s.title.starts_with("Similar to ")),
            "expected dynamic Similar to <Artist> shelf for locally played track"
        );
    }

    #[test]
    fn mood_selection_keeps_listen_again_and_song_mixes_first_and_personalizes() {
        let out = personalize_home_sections(&fixture_home_sections(), &[], &[], Some("Romance"));
        assert_eq!(out[0].title, "Listen again");
        assert_eq!(out[1].title, "Song mixes");
        assert!(!out[0].items.is_empty());
        assert!(!out[1].items.is_empty());
    }
}
