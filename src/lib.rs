//! Raag — 100% Pure Rust YouTube Music client built on Native Shell (`nsh.dev`).
//!
//! Targets Android (API 26+) and Desktop with zero TSX in the app.

pub mod live_engine;
#[path = "../platform/mod.rs"]
pub mod platform;
pub mod screens;
pub mod store;
pub mod ui;
pub mod updater;

use nsh_base::theme;
use nsh_core::desktop::{TitleBarOptions, TitleBarStyle, WindowAttributes};
use nsh_core::element::desktop::window as app_window;
use nsh_core::prelude::*;

#[native_module("resonance/native")]
fn native(_registry: &mut Registry) {}

fn desktop_window_attributes() -> WindowAttributes {
    let mut attrs = WindowAttributes::default();
    if cfg!(target_os = "macos") {
        let mut tb = TitleBarOptions::default();
        tb.style = TitleBarStyle::Hidden;
        tb.height = Some(px(44.0));
        tb.controls_offset = Some(point(px(16.0), px(14.0)));
        attrs.title_bar = Some(tb);
    }
    attrs
}

/// QA smoke hook: `--open-video <id>` opens the Watch screen shortly after boot.
///
/// Packaging smoke tests pass this flag to exercise real decode/playback without
/// driving the UI (locked screens, headless runners). A normal launch never sees it.
fn qa_open_video_from_args() {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--open-video" {
            if let Some(video_id) = args.next().filter(|id| !id.is_empty()) {
                spawn(async move {
                    timer(std::time::Duration::from_millis(2_500)).await;
                    store::open_video(video_id);
                });
            }
            return;
        }
    }
}

/// Root Pure Rust NSH component referenced by `nsh.json` (`"root": "App"`).
///
/// On Desktop (NSH window model v2), the host window is invisible and the app
/// declares its visible main window via `app_window()`. Off Desktop (Android/iOS),
/// `app_window()` renders its content directly in the app's single surface.
#[component]
pub fn App() -> impl IntoElement {
    platform::nsh_audio::mount_nsh_audio_driver();
    store::mount_live_engine_bridge();
    static QA_LAUNCH_HOOK: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    if QA_LAUNCH_HOOK.set(()).is_ok() {
        qa_open_video_from_args();
    }

    app_window()
        .id("main")
        .title("Raag")
        .default_size(size(px(1240.0), px(820.0)))
        .restore_bounds(true)
        .attributes(desktop_window_attributes())
        .content(|| {
            crate::ui::controls::register_global_shortcuts();

            view()
                .flex_1()
                .bg(crate::ui::tokens::app_canvas_bg)
                .text_color(move || theme().foreground)
                .child(screens::shell::app_shell())
        })
}
