//! Navigation, sidebar/panel chrome, and global status toast slice (`UiSlice`).

use std::sync::Arc;

use resonance_contract::{SleepTimerState, Track};

/// Optional inline action button (e.g. "Undo") attached to the floating status toast.
#[derive(Clone)]
pub struct StatusToastAction {
    pub label: &'static str,
    pub on_action: Arc<dyn Fn() + Send + Sync>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SleepTimerMode {
    #[default]
    Off,
    Countdown {
        ends_at_unix_ms: u64,
        duration_secs: u64,
    },
    EndOfTrack,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SleepTimerTickAction {
    None,
    FadeVolume(f32),
    PauseAndRestoreVolume(f32),
}

/// Deterministic sleep timer controller with 3-second gentle fade-out and volume restoration.
#[derive(Debug, Clone, Default)]
pub struct SleepTimerController {
    pub mode: SleepTimerMode,
    pub saved_volume: Option<f32>,
    pub fade_started: bool,
}

impl SleepTimerController {
    pub const FADE_WINDOW_MS: u64 = 3_000;

    pub fn set_countdown(&mut self, duration_secs: u64, now_unix_ms: u64, current_volume: f32) {
        if duration_secs == 0 {
            self.mode = SleepTimerMode::Off;
            self.saved_volume = None;
            self.fade_started = false;
            return;
        }
        if self.saved_volume.is_none() {
            self.saved_volume = Some(current_volume);
        }
        self.fade_started = false;
        self.mode = SleepTimerMode::Countdown {
            ends_at_unix_ms: now_unix_ms.saturating_add(duration_secs.saturating_mul(1000)),
            duration_secs,
        };
    }

    pub fn extend_minutes(&mut self, add_secs: u64, now_unix_ms: u64) {
        if let SleepTimerMode::Countdown {
            ends_at_unix_ms,
            duration_secs,
        } = &mut self.mode
        {
            let base = (*ends_at_unix_ms).max(now_unix_ms);
            *ends_at_unix_ms = base.saturating_add(add_secs.saturating_mul(1000));
            *duration_secs = duration_secs.saturating_add(add_secs);
            self.fade_started = false;
        }
    }

    pub fn set_end_of_track(&mut self, current_volume: f32) {
        if self.saved_volume.is_none() {
            self.saved_volume = Some(current_volume);
        }
        self.fade_started = false;
        self.mode = SleepTimerMode::EndOfTrack;
    }

    /// Cancels any active sleep timer and returns the saved volume if fade had attenuated it.
    pub fn cancel(&mut self) -> Option<f32> {
        let restore = if self.fade_started {
            self.saved_volume
        } else {
            None
        };
        self.mode = SleepTimerMode::Off;
        self.saved_volume = None;
        self.fade_started = false;
        restore
    }

    pub fn tick(&mut self, now_unix_ms: u64) -> SleepTimerTickAction {
        let SleepTimerMode::Countdown {
            ends_at_unix_ms, ..
        } = self.mode
        else {
            return SleepTimerTickAction::None;
        };

        let remaining_ms = ends_at_unix_ms.saturating_sub(now_unix_ms);
        let saved = self.saved_volume.unwrap_or(1.0);

        if remaining_ms == 0 {
            self.mode = SleepTimerMode::Off;
            self.saved_volume = None;
            self.fade_started = false;
            return SleepTimerTickAction::PauseAndRestoreVolume(saved);
        }

        if remaining_ms <= Self::FADE_WINDOW_MS {
            self.fade_started = true;
            let factor = (remaining_ms as f32 / Self::FADE_WINDOW_MS as f32).clamp(0.0, 1.0);
            return SleepTimerTickAction::FadeVolume(saved * factor);
        }

        SleepTimerTickAction::None
    }

    pub fn on_track_ended(&mut self) -> SleepTimerTickAction {
        if self.mode == SleepTimerMode::EndOfTrack {
            let saved = self.saved_volume.unwrap_or(1.0);
            self.mode = SleepTimerMode::Off;
            self.saved_volume = None;
            self.fade_started = false;
            SleepTimerTickAction::PauseAndRestoreVolume(saved)
        } else {
            SleepTimerTickAction::None
        }
    }

    pub fn state(&self, now_unix_ms: u64) -> SleepTimerState {
        match self.mode {
            SleepTimerMode::Off => SleepTimerState::Off,
            SleepTimerMode::EndOfTrack => SleepTimerState::EndOfTrack,
            SleepTimerMode::Countdown {
                ends_at_unix_ms, ..
            } => {
                let rem_secs = ends_at_unix_ms.saturating_sub(now_unix_ms).div_ceil(1000);
                SleepTimerState::Countdown {
                    remaining_secs: rem_secs,
                }
            }
        }
    }

    pub fn badge_label(&self, now_unix_ms: u64) -> Option<String> {
        match self.state(now_unix_ms) {
            SleepTimerState::Off => None,
            SleepTimerState::EndOfTrack => Some("End of track".to_owned()),
            SleepTimerState::Countdown { remaining_secs } => {
                let mins = remaining_secs / 60;
                let secs = remaining_secs % 60;
                Some(format!("{mins:02}:{secs:02}"))
            }
        }
    }

    /// Synchronizes UI sleep-timer presentation from authoritative [`PlaybackController`] state.
    pub fn sync_from_authoritative(&mut self, state: SleepTimerState, now_unix_ms: u64) {
        match state {
            SleepTimerState::Off => {
                self.mode = SleepTimerMode::Off;
                self.saved_volume = None;
                self.fade_started = false;
            }
            SleepTimerState::EndOfTrack => {
                self.mode = SleepTimerMode::EndOfTrack;
                self.fade_started = false;
            }
            SleepTimerState::Countdown { remaining_secs } => {
                let prev_duration = match self.mode {
                    SleepTimerMode::Countdown { duration_secs, .. } => {
                        duration_secs.max(remaining_secs)
                    }
                    _ => remaining_secs,
                };
                self.mode = SleepTimerMode::Countdown {
                    ends_at_unix_ms: now_unix_ms
                        .saturating_add(remaining_secs.saturating_mul(1000)),
                    duration_secs: prev_duration,
                };
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AppTab {
    #[default]
    Home,
    Explore,
    Search,
    Queue,
    NowPlaying,
    Lyrics,
    Library,
    ListenTogether,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DesktopSidePanel {
    #[default]
    Queue,
    Lyrics,
    Related,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NowPlayingTab {
    #[default]
    Lyrics,
    UpNext,
    Related,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsSection {
    #[default]
    Account,
    Playback,
    Lyrics,
    Appearance,
    Connections,
    General,
    KeyboardShortcuts,
    About,
}

impl SettingsSection {
    pub fn all() -> &'static [Self] {
        &[
            Self::Account,
            Self::Playback,
            Self::Lyrics,
            Self::Appearance,
            Self::Connections,
            Self::General,
            Self::KeyboardShortcuts,
            Self::About,
        ]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Account => "Account",
            Self::Playback => "Playback",
            Self::Lyrics => "Lyrics",
            Self::Appearance => "Appearance",
            Self::Connections => "Connections",
            Self::General => "General",
            Self::KeyboardShortcuts => "Keyboard shortcuts",
            Self::About => "About",
        }
    }

    pub fn test_id(self) -> &'static str {
        match self {
            Self::Account => "settings-tab-account",
            Self::Playback => "settings-tab-playback",
            Self::Lyrics => "settings-tab-lyrics",
            Self::Appearance => "settings-tab-appearance",
            Self::Connections => "settings-tab-connections",
            Self::General => "settings-tab-general",
            Self::KeyboardShortcuts => "settings-tab-shortcuts",
            Self::About => "settings-tab-about",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VideoTab {
    #[default]
    VideoHome,
    Subscriptions,
    Shorts,
    Trending,
    Watch,
    Channel,
    VideoSearch,
    VideoLibrary,
}

#[derive(Clone)]
pub struct UiSlice {
    pub app_mode: resonance_contract::AppMode,
    pub active_video_tab: VideoTab,
    pub video_nav_history: Vec<VideoTab>,
    pub video_nav_pos: usize,
    pub active_tab: AppTab,
    pub nav_history: Vec<AppTab>,
    pub nav_pos: usize,
    /// Tab a collection was opened from, so Back can restore it even when
    /// Home was already on the history stack.
    pub collection_origin: Option<AppTab>,
    pub sidebar_collapsed: bool,
    pub desktop_side_panel_open: bool,
    pub desktop_side_panel: DesktopSidePanel,
    pub now_playing_tab: NowPlayingTab,
    pub settings_section: SettingsSection,
    pub settings_search_query: String,
    pub search_dropdown_open: bool,
    pub miniplayer_open: bool,
    pub volume_popover_open: bool,
    pub status_banner: Option<String>,
    pub status_banner_action: Option<StatusToastAction>,
    pub active_track_sheet: Option<(Track, Option<String>)>,
    pub add_to_playlist_track: Option<Track>,
    pub text_input_focused: bool,
    pub sleep_timer_sheet_open: bool,
    pub speed_sheet_open: bool,
    pub command_palette_open: bool,
    pub sleep_timer: SleepTimerController,
}

impl Default for UiSlice {
    fn default() -> Self {
        let initial_mode = if cfg!(test) || super::is_fixture_mode() {
            resonance_contract::AppMode::Music
        } else {
            resonance_contract::AppMode::Video
        };
        Self {
            app_mode: initial_mode,
            active_video_tab: VideoTab::VideoHome,
            video_nav_history: vec![VideoTab::VideoHome],
            video_nav_pos: 0,
            active_tab: AppTab::Home,
            nav_history: vec![AppTab::Home],
            nav_pos: 0,
            collection_origin: None,
            sidebar_collapsed: false,
            desktop_side_panel_open: false,
            desktop_side_panel: DesktopSidePanel::Queue,
            now_playing_tab: NowPlayingTab::Lyrics,
            settings_section: SettingsSection::Account,
            settings_search_query: String::new(),
            search_dropdown_open: false,
            miniplayer_open: false,
            volume_popover_open: false,
            status_banner: None,
            status_banner_action: None,
            active_track_sheet: None,
            add_to_playlist_track: None,
            text_input_focused: false,
            sleep_timer_sheet_open: false,
            speed_sheet_open: false,
            command_palette_open: false,
            sleep_timer: SleepTimerController::default(),
        }
    }
}

impl UiSlice {
    pub fn set_app_mode(&mut self, mode: resonance_contract::AppMode) {
        self.app_mode = mode;
    }

    pub fn set_video_tab(&mut self, tab: VideoTab) {
        if self.active_video_tab != tab {
            self.video_nav_history.truncate(self.video_nav_pos + 1);
            self.video_nav_history.push(tab);
            self.video_nav_pos = self.video_nav_history.len().saturating_sub(1);
            self.active_video_tab = tab;
        }
    }

    pub fn set_tab(&mut self, tab: AppTab) {
        if self.active_tab != tab {
            self.nav_history.truncate(self.nav_pos + 1);
            self.nav_history.push(tab);
            self.nav_pos = self.nav_history.len().saturating_sub(1);
            self.active_tab = tab;
        }
    }

    pub fn can_go_back(&self, has_selected_collection: bool) -> bool {
        if self.app_mode == resonance_contract::AppMode::Video {
            self.video_nav_pos > 0
        } else {
            has_selected_collection || self.nav_pos > 0
        }
    }

    pub fn can_go_forward(&self) -> bool {
        if self.app_mode == resonance_contract::AppMode::Video {
            self.video_nav_pos + 1 < self.video_nav_history.len()
        } else {
            self.nav_pos + 1 < self.nav_history.len()
        }
    }

    pub fn go_back(&mut self) {
        if self.app_mode == resonance_contract::AppMode::Video {
            if self.video_nav_pos > 0 {
                self.video_nav_pos -= 1;
                self.active_video_tab = self.video_nav_history[self.video_nav_pos];
            }
        } else if self.nav_pos > 0 {
            self.nav_pos -= 1;
            self.active_tab = self.nav_history[self.nav_pos];
        }
    }

    pub fn go_forward(&mut self) {
        if self.app_mode == resonance_contract::AppMode::Video {
            if self.video_nav_pos + 1 < self.video_nav_history.len() {
                self.video_nav_pos += 1;
                self.active_video_tab = self.video_nav_history[self.video_nav_pos];
            }
        } else if self.nav_pos + 1 < self.nav_history.len() {
            self.nav_pos += 1;
            self.active_tab = self.nav_history[self.nav_pos];
        }
    }

    pub fn toggle_sidebar(&mut self) {
        self.sidebar_collapsed = !self.sidebar_collapsed;
    }

    pub fn toggle_desktop_side_panel(&mut self, panel: DesktopSidePanel) {
        if self.desktop_side_panel_open && self.desktop_side_panel == panel {
            self.desktop_side_panel_open = false;
        } else {
            self.desktop_side_panel = panel;
            self.desktop_side_panel_open = true;
        }
    }

    pub fn set_desktop_side_panel(&mut self, panel: DesktopSidePanel) {
        self.desktop_side_panel = panel;
        self.desktop_side_panel_open = true;
    }

    pub fn set_status_banner(&mut self, msg: impl Into<String>) {
        self.status_banner = Some(msg.into());
        self.status_banner_action = None;
    }

    pub fn set_status_banner_with_action(
        &mut self,
        msg: impl Into<String>,
        label: &'static str,
        on_action: Arc<dyn Fn() + Send + Sync>,
    ) {
        self.status_banner = Some(msg.into());
        self.status_banner_action = Some(StatusToastAction { label, on_action });
    }

    pub fn dismiss_banner(&mut self) {
        self.status_banner = None;
        self.status_banner_action = None;
    }

    pub fn toggle_volume_popover(&mut self) {
        self.volume_popover_open = !self.volume_popover_open;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_history_back_forward_and_truncate() {
        let mut ui = UiSlice::default();
        assert!(!ui.can_go_back(false));
        ui.set_tab(AppTab::Search);
        ui.set_tab(AppTab::Library);
        assert_eq!(ui.active_tab, AppTab::Library);
        assert!(ui.can_go_back(false));
        ui.go_back();
        assert_eq!(ui.active_tab, AppTab::Search);
        assert!(ui.can_go_forward());
        ui.set_tab(AppTab::Settings);
        assert!(!ui.can_go_forward());
        assert_eq!(ui.active_tab, AppTab::Settings);
    }

    #[test]
    fn desktop_side_panel_toggles_cleanly() {
        let mut ui = UiSlice::default();
        assert!(!ui.desktop_side_panel_open);
        ui.toggle_desktop_side_panel(DesktopSidePanel::Queue);
        assert!(ui.desktop_side_panel_open);
        assert_eq!(ui.desktop_side_panel, DesktopSidePanel::Queue);
        ui.toggle_desktop_side_panel(DesktopSidePanel::Queue);
        assert!(!ui.desktop_side_panel_open);
        ui.toggle_desktop_side_panel(DesktopSidePanel::Lyrics);
        assert!(ui.desktop_side_panel_open);
        assert_eq!(ui.desktop_side_panel, DesktopSidePanel::Lyrics);
    }
}
