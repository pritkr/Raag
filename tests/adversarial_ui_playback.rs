//! Adversarial headless UI journeys for playback surfaces (Now Playing,
//! mini-player, queue, video watch controls, sheets reached from playback).
//!
//! Fixture mode, 390x844. Assertions use only rendered labels / test ids.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use
)]

use std::time::Duration;

use nsh_engine::{EngineConfig, Points, Root, Size};
use nsh_testing::Headless;

fn start() -> Headless {
    resonance::store::enable_fixture_mode(true);
    Headless::start(EngineConfig {
        viewport: Size::new(Points(390.0), Points(844.0)),
        ..EngineConfig::new(Root::of::<resonance::App>())
    })
    .expect("headless engine starts cleanly")
}

fn open_now_playing() -> Result<Headless, String> {
    let mut app = start();
    app.wait_for("Listen again")?;
    app.press("id:mini-player-open")?;
    app.wait_for("Now Playing")?;
    app.wait_for("label:Pause")?;
    Ok(app)
}

fn open_video() -> Result<Headless, String> {
    let mut app = start();
    app.wait_for("Listen again")?;
    app.press("id:mode-switch-video")?;
    let title = app
        .screen()
        .texts()
        .into_iter()
        .find(|t| t.contains("Inside Embedded libmpv"))
        .map(str::to_owned)
        .ok_or_else(|| "video home did not render fixture video".to_owned())?;
    app.press(&format!("{title} >> nth=0"))?;
    app.wait_for("id:screen-video-watch")?;
    Ok(app)
}

fn ensure_video_controls(app: &mut Headless) -> Result<(), String> {
    if app
        .screen()
        .matches("id:video-controls-bar")
        .unwrap_or(false)
    {
        Ok(())
    } else {
        app.press("id:video-surface-tap-target")
    }
}

const FIRST_TITLE: &str =
    "Midnight Reflections Across the Neon Boulevard of Eternal Synthesized Echo";
const LAST_TITLE: &str = "Subterranean Pulse";
const SECOND_TITLE: &str = "\u{591c}\u{306b}\u{99c6}\u{3051}\u{308b} \u{1f319}\u{2728} \u{2014} Tokyo Midnight Synthwave (2026 Remaster)";

#[test]
fn next_at_last_track_while_paused_does_not_restart_or_play() -> Result<(), String> {
    let mut app = open_now_playing()?;
    for _ in 0..3 {
        app.press("label:Next Track")?;
    }
    app.wait_for(LAST_TITLE)?;
    app.press("+15s")?;
    app.wait_for("0:15")?;
    app.press("label:Pause")?;
    app.wait_for("label:Play")?;
    app.press("label:Next Track")?;
    app.wait_for_within("label:Play", Duration::from_secs(2))?;
    assert!(
        app.screen().shows("0:15"),
        "position must not reset on next-at-end"
    );
    assert!(app.screen().shows(LAST_TITLE));
    Ok(())
}

#[test]
fn previous_at_first_track_while_paused_does_not_restart_or_play() -> Result<(), String> {
    let mut app = open_now_playing()?;
    for _ in 0..6 {
        app.press_key("left")?;
    }
    app.wait_for("0:00")?;
    app.press("label:Pause")?;
    app.wait_for("label:Play")?;
    app.press("label:Previous Track")?;
    app.wait_for_within("label:Play", Duration::from_secs(2))?;
    assert!(app.screen().shows(FIRST_TITLE));
    Ok(())
}

#[test]
fn jump_to_current_queue_row_while_paused_preserves_position_and_paused_state() -> Result<(), String>
{
    let mut app = open_now_playing()?;
    app.press("+15s")?;
    app.wait_for("0:41")?;
    app.press("label:Pause")?;
    app.wait_for("label:Play")?;
    app.press("Up Next Queue")?;
    app.wait_for("Queue")?;
    app.press(&format!("{FIRST_TITLE} >> nth=1"))?;
    app.wait_for_within("label:Play", Duration::from_secs(2))?;
    app.press("id:mini-player-open")?;
    app.wait_for_within("0:41", Duration::from_secs(2))?;
    Ok(())
}

#[test]
fn mute_then_unmute_restores_previous_volume() -> Result<(), String> {
    let mut app = open_now_playing()?;
    app.press("label:Decrease Volume")?;
    app.wait_for("Volume 90%")?;
    app.press("label:Mute")?;
    app.wait_for("Volume 0%")?;
    app.press("label:Unmute")?;
    app.wait_for_within("Volume 90%", Duration::from_secs(2))?;
    Ok(())
}

#[test]
fn escape_on_video_watch_returns_to_video_home() -> Result<(), String> {
    let mut app = open_video()?;
    app.press_key("escape")?;
    app.wait_for_within("id:screen-video-home", Duration::from_secs(2))?;
    Ok(())
}

#[test]
fn pip_button_is_available_on_mobile_video() -> Result<(), String> {
    let mut app = open_video()?;
    ensure_video_controls(&mut app)?;
    assert!(
        app.screen().matches("id:video-pip-btn").unwrap_or(false),
        "PiP button must be reachable on the 390px video watch surface (controls bar present: {})",
        app.screen()
            .matches("id:video-controls-bar")
            .unwrap_or(false)
    );
    Ok(())
}

#[test]
fn space_on_video_home_without_active_video_does_not_pause_background_music() -> Result<(), String>
{
    let mut app = start();
    app.wait_for("Listen again")?;
    app.press("id:mode-switch-video")?;
    app.press_key("space")?;
    app.press("id:mode-switch-music")?;
    app.press("id:mini-player-open")?;
    app.wait_for_within("label:Pause", Duration::from_secs(2))?;
    Ok(())
}

#[test]
fn closing_background_video_bar_dismisses_it() -> Result<(), String> {
    let mut app = open_video()?;
    ensure_video_controls(&mut app)?;
    app.press("id:video-skip-forward-btn")?;
    app.press("id:nav-video-home")?;
    app.wait_for("id:video-background-mini-bar")?;
    app.press("id:video-mini-close")?;
    app.wait_for_gone("id:video-background-mini-bar", Duration::from_secs(2))?;
    Ok(())
}

#[test]
fn escape_on_lyrics_returns_to_now_playing() -> Result<(), String> {
    let mut app = open_now_playing()?;
    app.press("Open Lyrics")?;
    app.wait_for("Lyrics")?;
    app.press_key("escape")?;
    app.wait_for_within("Now Playing", Duration::from_secs(2))?;
    Ok(())
}

#[test]
fn rapid_play_pause_x10_keeps_exactly_one_transport_control() -> Result<(), String> {
    let mut app = open_now_playing()?;
    let one_control = |a: &Headless| {
        a.screen().matches("label:Play").unwrap_or(false)
            != a.screen().matches("label:Pause").unwrap_or(false)
    };
    assert!(one_control(&app), "exactly one of Play/Pause must render");
    for _ in 0..5 {
        app.press("label:Pause")?;
        assert!(one_control(&app));
        app.press("label:Play")?;
        assert!(one_control(&app));
    }
    app.wait_for("label:Pause")?;
    Ok(())
}

#[test]
fn rapid_next_x10_never_panics_and_stays_on_last_track() -> Result<(), String> {
    let mut app = open_now_playing()?;
    for _ in 0..10 {
        app.press("label:Next Track")?;
    }
    app.wait_for(LAST_TITLE)?;
    app.wait_for("label:Pause")?;
    Ok(())
}

#[test]
fn seek_pills_clamp_at_both_ends_without_changing_track_or_pause_state() -> Result<(), String> {
    let mut app = open_now_playing()?;
    app.press("\u{2212}15s")?;
    app.press("\u{2212}15s")?;
    app.wait_for("0:00")?;
    app.press("+15s")?;
    app.wait_for("0:15")?;
    app.press("label:Pause")?;
    for _ in 0..20 {
        app.press("+15s")?;
    }
    app.wait_for("4:04")?;
    app.wait_for("label:Play")?;
    assert!(app.screen().shows(FIRST_TITLE));
    Ok(())
}

#[test]
fn keyboard_transport_journey_on_now_playing() -> Result<(), String> {
    let mut app = open_now_playing()?;
    app.press_key("space")?;
    app.wait_for("label:Play")?;
    app.press_key("space")?;
    app.wait_for("label:Pause")?;
    app.press_key("right")?;
    app.wait_for("0:31")?;
    app.press_key("left")?;
    app.wait_for("0:26")?;
    app.press_key("n")?;
    app.wait_for("label:Pause")?;
    app.press_key("p")?;
    app.wait_for(FIRST_TITLE)?;
    app.press_key("m")?;
    app.wait_for("Volume 0%")?;
    app.press_key("m")?;
    app.wait_for("Volume 100%")?;
    Ok(())
}

#[test]
fn queue_remove_undo_and_clear_up_next_journey() -> Result<(), String> {
    let mut app = open_now_playing()?;
    app.press("Up Next Queue")?;
    app.wait_for("Queue")?;
    app.wait_for("4 tracks in queue \u{2022} 15:26 total")?;
    app.press("label:Remove from Queue >> nth=1")?;
    app.wait_for("3 tracks in queue \u{2022} 11:48 total")?;
    app.press("id:toast-action-btn")?;
    app.wait_for("4 tracks in queue \u{2022} 15:26 total")?;
    app.on_dialog(|d| {
        assert!(
            d.title
                .as_deref()
                .unwrap_or_default()
                .contains("Clear upcoming")
        );
        nsh_testing::DialogAnswer::Press("Clear Up Next".to_owned())
    });
    app.press("Clear Up Next")?;
    app.wait_for("1 track in queue \u{2022} 4:04 total")?;
    app.press("id:toast-action-btn")?;
    app.wait_for("4 tracks in queue \u{2022} 15:26 total")?;
    // Reorder: move the first row down, then move it back up.
    app.press("label:Move Down >> nth=0")?;
    {
        let texts = app.screen().texts();
        let t2 = texts.iter().position(|t| *t == SECOND_TITLE);
        let t1_list = texts
            .iter()
            .enumerate()
            .filter(|(_, t)| **t == FIRST_TITLE)
            .nth(1)
            .map(|(i, _)| i);
        assert!(
            t2.is_some() && t1_list.is_some() && t2.unwrap() < t1_list.unwrap(),
            "Move Down must reorder rows: t2={t2:?} t1_list={t1_list:?}"
        );
    }
    app.press("id:dismiss-toast")?;
    app.press("label:Move Up >> nth=1")?;
    {
        let texts = app.screen().texts();
        let t2 = texts.iter().position(|t| *t == SECOND_TITLE);
        let t1_list = texts
            .iter()
            .enumerate()
            .filter(|(_, t)| **t == FIRST_TITLE)
            .nth(1)
            .map(|(i, _)| i);
        assert!(
            t2.is_some() && t1_list.is_some() && t1_list.unwrap() < t2.unwrap(),
            "Move Up must restore row order"
        );
    }
    Ok(())
}

#[test]
fn sheets_from_now_playing_open_escape_and_keep_the_same_track() -> Result<(), String> {
    let mut app = open_now_playing()?;
    app.press("label:Sleep Timer")?;
    app.wait_for("id:sleep-timer-sheet")?;
    app.press("End of current track")?;
    app.wait_for_gone("id:sleep-timer-sheet", Duration::from_secs(2))?;
    app.press("label:Sleep Timer")?;
    app.wait_for("id:sleep-timer-sheet")?;
    app.press("label:Done \u{2014} Close sleep timer")?;
    app.wait_for_gone("id:sleep-timer-sheet", Duration::from_secs(2))?;
    app.press("label:Sleep Timer")?;
    app.wait_for("id:sleep-timer-sheet")?;
    app.press_key("escape")?;
    app.wait_for_gone("id:sleep-timer-sheet", Duration::from_secs(2))?;
    assert!(app.screen().shows(FIRST_TITLE));
    app.wait_for("label:Pause")?;
    Ok(())
}

#[test]
fn video_watch_controls_menus_captions_and_audio_only_journey() -> Result<(), String> {
    let mut app = open_video()?;
    ensure_video_controls(&mut app)?;
    app.press("id:video-skip-forward-btn")?;
    app.wait_for_within("id:video-hud-skip", Duration::from_secs(2))?;
    ensure_video_controls(&mut app)?;
    app.press("id:video-captions-btn")?;
    app.wait_for("id:video-caption-menu")?;
    app.press("label:English")?;
    app.wait_for("id:video-caption-overlay")?;
    ensure_video_controls(&mut app)?;
    app.press("id:video-quality-btn")?;
    app.wait_for("id:video-quality-menu")?;
    app.press("label:Quality Audio Only")?;
    app.wait_for("Audio-Only Mode")?;
    ensure_video_controls(&mut app)?;
    app.press("id:video-quality-btn")?;
    app.wait_for("id:video-quality-menu")?;
    app.press("720p")?;
    app.wait_for_gone("Audio-Only Mode", Duration::from_secs(2))?;
    ensure_video_controls(&mut app)?;
    app.press("id:video-speed-btn")?;
    app.wait_for("id:video-speed-menu")?;
    app.press_key("escape")?;
    app.wait_for_gone("id:video-speed-menu", Duration::from_secs(2))?;
    ensure_video_controls(&mut app)?;
    app.press_key("m")?;
    app.press_key("m")?;
    ensure_video_controls(&mut app)?;
    app.press("id:video-fullscreen-btn")?;
    app.press("id:video-fullscreen-btn")?;
    assert!(
        app.screen()
            .matches("id:screen-video-watch")
            .unwrap_or(false)
    );
    Ok(())
}

#[test]
fn mode_switch_x10_keeps_music_playing_and_never_panics() -> Result<(), String> {
    let mut app = start();
    app.wait_for("Listen again")?;
    for _ in 0..10 {
        app.press("id:mode-switch-video")?;
        app.press("id:mode-switch-music")?;
    }
    app.wait_for("Listen again")?;
    app.press("id:mini-player-open")?;
    app.wait_for("label:Pause")?;
    Ok(())
}

#[test]
fn repeat_and_shuffle_labels_cycle_on_now_playing_and_queue() -> Result<(), String> {
    let mut app = open_now_playing()?;
    app.press("label:Repeat Mode")?;
    app.wait_for("label:Repeat Mode (All)")?;
    app.press("label:Repeat Mode (All)")?;
    app.wait_for("label:Repeat Mode (One)")?;
    app.press("label:Repeat Mode (One)")?;
    app.wait_for("label:Repeat Mode")?;
    app.press("label:Shuffle")?;
    app.wait_for("label:Shuffle (On)")?;
    app.press("Up Next Queue")?;
    app.wait_for("Shuffle: On")?;
    app.press("Shuffle: On")?;
    app.wait_for("Shuffle: Off")?;
    Ok(())
}

#[test]
fn now_playing_header_actions_fit_at_390() -> Result<(), String> {
    let app = open_now_playing()?;
    for sel in [
        "label:Collapse Now Playing",
        "label:Sleep Timer",
        "label:Playback Speed",
        "label:Track Actions",
    ] {
        assert_eq!(
            app.screen().count(sel).unwrap_or(0),
            1,
            "{sel} must be visible and tappable at 390px"
        );
    }
    Ok(())
}
