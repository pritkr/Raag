//! Adversarial navigation and overlay tests for the mobile shell (390x844).
//!
//! Tests named `bug_*` encode the behavior a user expects and therefore FAIL
//! until the confirmed defect is fixed. They are deliberately left failing:
//! they are the reproduction for the findings in
//! `target/adversarial/ui_navigation.md`. Journey and storm tests assert
//! invariants that must hold today.
//!
//! Run with:
//!   cargo gc test --test adversarial_ui_navigation --offline -- --test-threads=1

use nsh_engine::{ColorScheme, EngineConfig, Environment, Points, Root, Size};
use nsh_testing::Headless;

fn start() -> Headless {
    resonance::store::enable_fixture_mode(true);
    let environment = Environment {
        color_scheme: ColorScheme::Dark,
        ..Environment::default()
    };
    Headless::start(EngineConfig {
        viewport: Size::new(Points(390.0), Points(844.0)),
        environment,
        ..EngineConfig::new(Root::of::<resonance::App>())
    })
    .expect("headless mobile engine starts cleanly")
}

fn assert_shows(app: &Headless, needle: &str, context: &str) -> Result<(), String> {
    if app.screen().shows(needle) {
        Ok(())
    } else {
        Err(format!(
            "{context}: expected `{needle}` on screen; on screen: {:?}",
            app.screen().texts()
        ))
    }
}

fn assert_hidden(app: &Headless, needle: &str, context: &str) -> Result<(), String> {
    if app.screen().shows(needle) {
        Err(format!(
            "{context}: `{needle}` should be gone; on screen: {:?}",
            app.screen().texts()
        ))
    } else {
        Ok(())
    }
}

fn assert_input_empty(app: &Headless, selector: &str, context: &str) -> Result<(), String> {
    match app.screen().input_field_text(selector)? {
        Some(value) if value.is_empty() => Ok(()),
        other => Err(format!("{context}: expected an empty input, got {other:?}")),
    }
}

fn start_playing() -> Result<Headless, String> {
    let mut app = start();
    app.wait_for("Listen again")?;
    app.press("Nocturne Telemetry")?;
    app.wait_for("Play")?;
    app.press("Play")?;
    app.wait_for("label:Pause")?;
    Ok(app)
}

fn is_playing(app: &Headless) -> bool {
    app.screen().matches("label:Pause").unwrap_or(false)
}

fn open_auth_sheet(app: &mut Headless) -> Result<(), String> {
    app.press("id:nav-settings")?;
    app.wait_for("YouTube Music Account")?;
    app.press("Sign in")?;
    app.wait_for("Sign in to YouTube Music")?;
    Ok(())
}

fn open_video_home(app: &mut Headless) -> Result<(), String> {
    app.press("id:mode-switch-video")?;
    app.wait_for("id:screen-video-home")?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Confirmed bugs (these fail today)
// ---------------------------------------------------------------------------

/// Bug 1: a collection opened from Library is forced onto the Home tab, so
/// Back clears the collection but leaves the synthetic Home history entry.
#[test]
fn bug_back_from_library_playlist_returns_to_library() -> Result<(), String> {
    let mut app = start();
    app.wait_for("Listen again")?;
    app.press("id:nav-library")?;
    app.wait_for("New playlist")?;
    app.press("Late Night Vibes")?;
    app.wait_for("Back")?;
    app.press("Back")?;
    assert_shows(
        &app,
        "New playlist",
        "Back from a Library playlist must return to Library",
    )
}

/// Bug 1 (same root cause, Explore origin): open a playlist from Explore and
/// press Back; the shell lands on Home instead of Explore.
#[test]
fn bug_back_from_explore_collection_returns_to_explore() -> Result<(), String> {
    let mut app = start();
    app.wait_for("Listen again")?;
    app.press("id:nav-explore")?;
    app.wait_for("New releases for you")?;
    app.press("My Supermix")?;
    app.wait_for("Back")?;
    app.press("Back")?;
    assert_shows(
        &app,
        "New releases for you",
        "Back from an Explore collection must return to Explore",
    )
}

/// Bug 2: with a collection open the Home tab is already "active" (forced by
/// `open_collection`), and tapping Home does not leave the collection.
#[test]
fn bug_home_tab_leaves_open_collection() -> Result<(), String> {
    let mut app = start();
    app.wait_for("Listen again")?;
    app.press("id:nav-library")?;
    app.wait_for("New playlist")?;
    app.press("Late Night Vibes")?;
    app.wait_for("Back")?;
    app.press("id:nav-home")?;
    assert_shows(
        &app,
        "Listen again",
        "Tapping Home while a collection is open must show the Home feed",
    )
}

/// Bug 3: Escape is swallowed while a text input has focus, although the
/// palette itself promises "Esc to close".
#[test]
fn bug_escape_closes_command_palette_while_typing() -> Result<(), String> {
    let mut app = start();
    app.wait_for("Listen again")?;
    app.press_key("mod+p")?;
    app.wait_for("Command Palette")?;
    app.type_text("id:command-palette-input", "lib")?;
    app.press_key("escape")?;
    assert_hidden(
        &app,
        "Command Palette",
        "Escape must close the command palette while its input is focused",
    )
}

/// Bug 3 (second repro): the auth sheet cannot be dismissed with Escape after
/// typing a cookie, even though Escape is its documented dismissal.
#[test]
fn bug_escape_closes_auth_sheet_while_typing() -> Result<(), String> {
    let mut app = start();
    app.wait_for("Listen again")?;
    open_auth_sheet(&mut app)?;
    app.press("Advanced: Paste Cookie Header")?;
    app.type_text("id:auth-cookie-input", "SID=abc")?;
    app.press_key("escape")?;
    assert_hidden(
        &app,
        "Sign in to YouTube Music",
        "Escape must close the auth sheet while the cookie input is focused",
    )
}

/// Bug 4: cancelling the Add to Playlist sheet leaves the typed playlist name
/// behind, so the next invocation starts with a stale draft.
#[test]
fn bug_add_to_playlist_draft_is_cleared_on_cancel() -> Result<(), String> {
    let mut app = start();
    app.wait_for("Listen again")?;
    app.press("Track Actions >> nth=0")?;
    app.press("Add to Playlist…")?;
    app.wait_for("Add to Playlist")?;
    app.type_text("id:new-playlist-title-input", "My Mix")?;
    app.press("Cancel")?;
    assert_hidden(&app, "Add to Playlist", "Cancel must close the sheet")?;
    app.press("Track Actions >> nth=0")?;
    app.press("Add to Playlist…")?;
    assert_input_empty(
        &app,
        "id:new-playlist-title-input",
        "Reopening Add to Playlist after Cancel must not restore the old draft",
    )
}

/// Bug 5: toggling the command palette closed and open keeps the old query, so
/// the next invocation opens pre-filtered with stale text.
#[test]
fn bug_command_palette_query_resets_when_reopened() -> Result<(), String> {
    let mut app = start();
    app.wait_for("Listen again")?;
    app.press_key("mod+p")?;
    app.type_text("id:command-palette-input", "lib")?;
    app.press_key("mod+p")?;
    assert_hidden(&app, "Command Palette", "mod+p must close the palette")?;
    app.press_key("mod+p")?;
    assert_input_empty(
        &app,
        "id:command-palette-input",
        "Reopening the palette must start with an empty query",
    )
}

// ---------------------------------------------------------------------------
// Journeys that behave correctly today
// ---------------------------------------------------------------------------

#[test]
fn journey_search_album_entity_back_returns_to_search() -> Result<(), String> {
    let mut app = start();
    app.wait_for("Listen again")?;
    app.press("id:nav-search")?;
    app.wait_for("Search")?;
    app.type_text("id:search-input", "Nocturne")?;
    app.press("Nocturne Telemetry")?;
    app.wait_for("Back")?;
    app.press("Back")?;
    assert_shows(
        &app,
        "Top result",
        "Back from a searched album must return to Search",
    )
}

#[test]
fn journey_now_playing_collapse_returns_to_playlist() -> Result<(), String> {
    let mut app = start();
    app.wait_for("Listen again")?;
    app.press("id:nav-library")?;
    app.wait_for("New playlist")?;
    app.press("Late Night Vibes")?;
    app.wait_for("Play")?;
    app.press("Play")?;
    app.wait_for("label:Pause")?;
    app.press("id:mini-player-open")?;
    app.wait_for("Now Playing")?;
    app.press_key("escape")?;
    assert_shows(
        &app,
        "Late Night Vibes",
        "Collapsing Now Playing opened from a playlist must return to the playlist",
    )
}

#[test]
fn journey_lyrics_round_trip() -> Result<(), String> {
    let mut app = start_playing()?;
    app.press("id:mini-player-open")?;
    app.wait_for("Now Playing")?;
    app.press("Open Lyrics")?;
    app.wait_for("Lyrics")?;
    app.press("id:mini-player-open")?;
    assert_shows(
        &app,
        "Now Playing",
        "Mini player must reopen Now Playing from Lyrics",
    )
}

#[test]
fn journey_sleep_timer_sheet_escape() -> Result<(), String> {
    let mut app = start_playing()?;
    app.press("id:mini-player-open")?;
    app.wait_for("Now Playing")?;
    app.press("Sleep Timer")?;
    app.wait_for("Sleep Timer")?;
    if app.screen().count("id:modal-sheet-panel")? == 0 {
        return Err("Sleep Timer did not open a sheet panel".to_owned());
    }
    app.press_key("escape")?;
    if app.screen().count("id:modal-sheet-panel")? != 0 {
        return Err("Escape did not close the Sleep Timer sheet".to_owned());
    }
    Ok(())
}

#[test]
fn journey_track_action_sheet_escape() -> Result<(), String> {
    let mut app = start();
    app.wait_for("Listen again")?;
    app.press("Track Actions >> nth=0")?;
    app.wait_for("Add to Playlist…")?;
    app.press_key("escape")?;
    assert_hidden(
        &app,
        "Add to Playlist…",
        "Escape must close the track action sheet",
    )
}

#[test]
fn journey_auth_sheet_escape_without_focus() -> Result<(), String> {
    let mut app = start();
    app.wait_for("Listen again")?;
    open_auth_sheet(&mut app)?;
    app.press_key("escape")?;
    assert_hidden(
        &app,
        "Sign in to YouTube Music",
        "Escape must close the auth sheet when no input is focused",
    )
}

#[test]
fn journey_command_palette_action_navigates() -> Result<(), String> {
    let mut app = start();
    app.wait_for("Listen again")?;
    app.press_key("mod+p")?;
    app.type_text("id:command-palette-input", "library")?;
    app.press("id:cmd-palette-nav-library")?;
    assert_shows(
        &app,
        "New playlist",
        "The palette's Library action must reach Library",
    )
}

#[test]
fn journey_mode_switch_round_trip() -> Result<(), String> {
    let mut app = start_playing()?;
    open_video_home(&mut app)?;
    app.press("id:mode-switch-music")?;
    if app.screen().count("id:screen-video-home")? != 0 {
        return Err("Switching Video -> Music left the video shell mounted".to_owned());
    }
    assert_shows(
        &app,
        "Video",
        "The music shell must still expose the Video mode switch",
    )
}

#[test]
fn journey_video_watch_and_bottom_nav() -> Result<(), String> {
    let mut app = start();
    app.wait_for("Listen again")?;
    open_video_home(&mut app)?;
    let title = app
        .screen()
        .texts()
        .into_iter()
        .find(|t| t.contains("Inside Embedded libmpv"))
        .map(str::to_owned)
        .ok_or_else(|| "fixture video card missing".to_owned())?;
    app.press(&format!("{title} >> nth=0"))?;
    app.wait_for("id:screen-video-watch")?;
    app.press("id:nav-video-home")?;
    assert_shows(
        &app,
        "Recommended videos, live sessions & deep dives",
        "Video Home nav must leave Watch",
    )
}

#[test]
fn journey_shorts_comments_toggle() -> Result<(), String> {
    let mut app = start();
    app.wait_for("Listen again")?;
    open_video_home(&mut app)?;
    app.press("id:nav-video-shorts")?;
    app.wait_for("id:screen-video-shorts")?;
    app.press("id:shorts-comments-btn")?;
    if app.screen().count("id:shorts-comments-drawer")? == 0 {
        return Err("comments drawer did not open".to_owned());
    }
    app.press("id:shorts-comments-close")?;
    if app.screen().count("id:shorts-comments-drawer")? != 0 {
        return Err("comments drawer did not close".to_owned());
    }
    Ok(())
}

#[test]
fn journey_queue_screen_renders() -> Result<(), String> {
    let mut app = start_playing()?;
    app.press("id:nav-queue")?;
    app.wait_for("UP NEXT")?;
    assert_shows(&app, "UP NEXT", "Queue screen must render the up-next list")
}

#[test]
fn journey_playing_state_survives_navigation() -> Result<(), String> {
    let mut app = start_playing()?;
    app.press("id:nav-library")?;
    app.wait_for("New playlist")?;
    if !is_playing(&app) {
        return Err("playback stopped after switching to Library".to_owned());
    }
    app.press("id:nav-home")?;
    assert_shows(&app, "Listen again", "Home nav must work from Library")
}

// ---------------------------------------------------------------------------
// Seeded press storms
// ---------------------------------------------------------------------------

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 33
    }
}

const PRESS_POOL: &[&str] = &[
    "id:nav-home",
    "id:nav-explore",
    "id:nav-search",
    "id:nav-library",
    "id:nav-settings",
    "id:nav-queue",
    "id:mini-player-open",
    "id:mode-switch-video",
    "id:mode-switch-music",
    "id:nav-video-home",
    "id:nav-video-subscriptions",
    "id:nav-video-shorts",
    "id:nav-video-trending",
    "id:nav-video-library",
    "Home",
    "Explore",
    "Search",
    "Library",
    "Video",
    "Music",
    "Play",
    "Pause",
    "Back",
    "Cancel",
    "Done",
    "Close",
    "Lyrics",
    "Up Next",
    "Related",
    "Open Lyrics",
    "Sleep Timer",
    "Playback Speed",
    "Track Actions",
    "Shuffle",
    "Start Radio",
    "Pin Offline",
    "Clear search",
    "Load more results",
    "Autoplay similar songs",
    "Offline Mode",
    "Account",
    "Playback",
    "Appearance",
    "General",
    "Connections",
    "About",
    "Keyboard shortcuts",
    "Queue",
    "Sign in",
    "Refresh",
    "Toggle Like",
    "Next Track",
    "Previous Track",
    "Dismiss sheet",
    "Nocturne Telemetry",
    "Late Night Vibes",
    "My Supermix",
];

fn press_if_present(app: &mut Headless, selector: &str) -> bool {
    let count = app.screen().count(selector).unwrap_or(0);
    if count == 0 {
        return false;
    }
    let target = if count > 1 {
        format!("{selector} >> nth=0")
    } else {
        selector.to_owned()
    };
    app.press(&target).is_ok()
}

fn recover_to_home(app: &mut Headless, step: usize) -> Result<(), String> {
    // Two Escapes must clear every modal/overlay reachable without text focus.
    app.press_key("escape")?;
    app.press_key("escape")?;
    if app.screen().count("id:command-palette-overlay")? > 0 {
        return Err(format!(
            "step {step}: command palette stuck open after Escape"
        ));
    }
    if app.screen().count("id:modal-sheet-panel")? > 0 {
        return Err(format!("step {step}: modal sheet stuck open after Escape"));
    }

    for _ in 0..8 {
        if app.screen().shows("Listen again") {
            return Ok(());
        }
        if app.screen().count("id:nav-video-home")? > 0 {
            if !press_if_present(app, "id:mode-switch-music") {
                let _ = app.press("id:nav-video-home");
            }
            continue;
        }
        if press_if_present(app, "Back") {
            continue;
        }
        if press_if_present(app, "id:nav-home") {
            continue;
        }
        let _ = app.press_key("escape");
    }

    if app.screen().shows("Listen again") {
        Ok(())
    } else {
        Err(format!(
            "step {step}: could not recover to Home; on screen: {:?}",
            app.screen().texts()
        ))
    }
}

fn storm(seed: u64, steps: usize) -> Result<(), String> {
    let mut app = start();
    app.wait_for("Listen again")?;
    let mut rng = Lcg(seed);

    for step in 0..steps {
        let selector = PRESS_POOL[(rng.next() as usize) % PRESS_POOL.len()];
        press_if_present(&mut app, selector);

        if app.screen().texts().is_empty() {
            return Err(format!(
                "step {step}: screen went blank after pressing `{selector}`"
            ));
        }

        if step % 20 == 19 {
            recover_to_home(&mut app, step)?;
        }
    }
    Ok(())
}

#[test]
fn storm_seed_raag() -> Result<(), String> {
    storm(0x1234_5678_9abc_def0, 120)
}

#[test]
fn storm_seed_neon() -> Result<(), String> {
    storm(0xdead_beef_cafe_babe, 150)
}

#[test]
fn storm_seed_monsoon() -> Result<(), String> {
    storm(0x0bad_f00d_5eed_1234, 200)
}
