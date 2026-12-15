//! Headless journey: transport actions that start music must pause a playing
//! video, so the two engines never overlap.
//!
//! The video state is observed indirectly but soundly: the global `space`
//! shortcut toggles video playback. If `Next Track` left the video playing,
//! Space pauses it and music keeps playing. Because `Next Track` pauses the
//! video, Space starts it again and music is paused instead.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use nsh_engine::{EngineConfig, Points, Root, Size};
use nsh_testing::Headless;

#[test]
fn next_track_pauses_a_playing_video() -> Result<(), String> {
    resonance::store::enable_fixture_mode(true);
    let mut app = Headless::start(EngineConfig {
        viewport: Size::new(Points(390.0), Points(844.0)),
        ..EngineConfig::new(Root::of::<resonance::App>())
    })
    .expect("headless engine starts cleanly");

    // Start music from the Home collection card.
    app.wait_for("Listen again")?;
    app.press("Nocturne Telemetry")?;
    app.wait_for("Play")?;
    app.press("Play")?;
    app.wait_for("label:Pause")?;

    // Open the fixture video; video playback starts and pauses music.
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

    app.press("id:mode-switch-music")?;
    app.press("id:mini-player-open")?;
    app.wait_for("label:Play")?;

    // Next starts the following track and must pause the video.
    app.press("label:Next Track")?;
    app.wait_for("label:Pause")?;

    // The mobile header (with the mode switcher) is hidden on Now Playing, so
    // leave it before switching back to video.
    app.press_key("escape")?;

    // Space toggles video playback. If the video were still playing, this would
    // pause it and leave music playing; because Next paused it, this starts the
    // video and pauses music again.
    app.press("id:mode-switch-video")?;
    app.press_key("space")?;
    app.press("id:mode-switch-music")?;
    app.press("id:mini-player-open")?;
    app.wait_for("label:Play")?;

    Ok(())
}
