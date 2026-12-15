//! Adversarial QA: music/video exclusivity journeys (fixture mode, headless).
//!
//! Asserted only through rendered labels/ids.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use nsh_engine::{EngineConfig, Points, Root, Size};
use nsh_testing::Headless;

fn start(w: f32, h: f32) -> Headless {
    resonance::store::enable_fixture_mode(true);
    Headless::start(EngineConfig {
        viewport: Size::new(Points(w), Points(h)),
        ..EngineConfig::new(Root::of::<resonance::App>())
    })
    .expect("headless engine starts cleanly")
}

fn start_music(app: &mut Headless) -> Result<(), String> {
    app.wait_for("Listen again")?;
    app.press("Nocturne Telemetry")?;
    app.wait_for("Play")?;
    app.press("Play")?;
    app.wait_for("label:Pause")?;
    Ok(())
}

fn open_fixture_video(app: &mut Headless) -> Result<(), String> {
    app.press("id:mode-switch-video")?;
    let video_title = {
        app.screen()
            .texts()
            .into_iter()
            .find(|text| text.contains("Inside Embedded libmpv"))
            .map(str::to_owned)
    }
    .ok_or_else(|| "video home did not render the fixture video".to_owned())?;
    app.press(&format!("{video_title} >> nth=0"))?;
    app.wait_for("id:screen-video-watch")?;
    Ok(())
}

fn assert_music_transport(app: &mut Headless, expected: &str) -> Result<(), String> {
    let _ = app.press_key("escape");
    app.press("id:mode-switch-music")?;
    app.press("id:mini-player-open")?;
    app.wait_for(&format!("label:{expected}"))
}

#[test]
fn space_on_video_home_without_a_video_does_not_pause_music() -> Result<(), String> {
    let mut app = start(390.0, 844.0);
    start_music(&mut app)?;
    app.press("id:mode-switch-video")?;
    app.press_key("space")?;
    assert_music_transport(&mut app, "Pause")
}

#[test]
fn surface_tap_resume_of_video_pauses_music() -> Result<(), String> {
    let mut app = start(1200.0, 800.0);
    start_music(&mut app)?;
    open_fixture_video(&mut app)?;
    app.press("id:video-play-pause-btn")?;
    assert_music_transport(&mut app, "Play")?;
    app.press("label:Play")?;
    app.wait_for("label:Pause")?;
    let _ = app.press_key("escape");
    app.press("id:mode-switch-video")?;
    app.wait_for("id:screen-video-watch")?;
    app.press("id:video-surface-tap-target")?;
    assert_music_transport(&mut app, "Play")
}

#[test]
fn command_palette_next_track_in_video_mode_does_not_start_music() -> Result<(), String> {
    let mut app = start(1200.0, 800.0);
    start_music(&mut app)?;
    open_fixture_video(&mut app)?;
    app.press_key("mod+p")?;
    app.press("Next Track")?;
    assert_music_transport(&mut app, "Play")
}
