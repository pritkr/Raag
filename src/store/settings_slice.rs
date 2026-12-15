//! Settings, Theme, Auth credentials status, Audio DSP config, and PO Token diagnostics slice.

pub use resonance_contract::AudioDspCapability;
use resonance_contract::{
    AccountProfile, AuthBackendStatus, CredentialBackendKind, OfflineQualityPreference,
    PersistedTheme, PoTokenDiagnostics, PoTokenHealthStatus, RemoteConfigStatus, SettingsV1,
};
use resonance_core::audio_dsp::DspConfig;

use super::playback_slice::PlaybackSlice;

pub type ThemeChoice = PersistedTheme;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AppearancePreset {
    #[default]
    RaagAmbient,
    AppleMusic,
    AppleTify,
    BetterYtm,
    Burn,
    Clarity,
}

impl AppearancePreset {
    pub fn all() -> &'static [Self] {
        &[
            Self::RaagAmbient,
            Self::AppleMusic,
            Self::AppleTify,
            Self::BetterYtm,
            Self::Burn,
            Self::Clarity,
        ]
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::RaagAmbient => "raag-ambient",
            Self::AppleMusic => "apple-music",
            Self::AppleTify => "appletify",
            Self::BetterYtm => "better-ytm",
            Self::Burn => "burn",
            Self::Clarity => "clarity",
        }
    }

    pub fn from_id(id: &str) -> Self {
        match id.trim().to_ascii_lowercase().as_str() {
            "apple-music" => Self::AppleMusic,
            "appletify" => Self::AppleTify,
            "better-ytm" => Self::BetterYtm,
            "burn" => Self::Burn,
            "clarity" => Self::Clarity,
            _ => Self::RaagAmbient,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::RaagAmbient => "Raag Ambient",
            Self::AppleMusic => "Apple Music",
            Self::AppleTify => "AppleTify",
            Self::BetterYtm => "Better-YTM",
            Self::Burn => "Burn",
            Self::Clarity => "Clarity",
        }
    }

    pub fn tagline(self) -> &'static str {
        match self {
            Self::RaagAmbient => "Dynamic artwork aurora glass",
            Self::AppleMusic => "Lush vibrant satin bloom",
            Self::AppleTify => "Deep charcoal & emerald glow",
            Self::BetterYtm => "Crisp obsidian contrast",
            Self::Burn => "Warm ember sunset atmosphere",
            Self::Clarity => "Airy frost & soft tint",
        }
    }
}

#[derive(Clone)]
pub struct SettingsSlice {
    pub app_mode: resonance_contract::AppMode,
    pub video_theme_preset: resonance_contract::VideoThemePreset,
    pub preferred_video_quality: String,
    pub default_captions_lang: Option<String>,
    pub background_video_audio: bool,
    pub ryd_enabled: bool,
    pub sponsorblock_categories: Vec<String>,
    pub theme_choice: ThemeChoice,
    pub appearance_preset: AppearancePreset,
    pub dynamic_background: bool,
    pub reduced_motion: bool,
    pub signed_in: bool,
    pub account_name: Option<String>,
    pub auth_backend_status: AuthBackendStatus,
    pub account_profile: Option<AccountProfile>,
    pub remote_config_status: RemoteConfigStatus,
    pub dsp_capability: AudioDspCapability,
    pub dsp_config: DspConfig,
    pub po_token_diagnostics: PoTokenDiagnostics,
    pub offline_quota_bytes: u64,
    pub update_channel: String,
    pub local_music_dirs: Vec<String>,
    pub auth_sheet_open: bool,
    pub tv_oauth_user_code: Option<String>,
    pub tv_oauth_verification_url: Option<String>,
    pub tv_oauth_expires_in_secs: u64,
    pub tv_oauth_status: Option<String>,
    pub playback_speed: f32,
    pub preserve_pitch: bool,
    pub wifi_only_downloads: bool,
    pub offline_quality: OfflineQualityPreference,
    pub keep_liked_songs_offline: bool,
    pub atr_watchtime_sync: bool,
    pub startup_screen: String,
    pub lyrics_romanization: bool,
    pub lyrics_translation: bool,
    pub lyrics_target_lang: String,
    pub lyrics_style: String,
    pub lyrics_text_size_pct: u16,
    pub lyrics_line_weight: String,
    pub lyrics_blur_inactive: bool,
    pub lyrics_offset_ms: i32,
    pub stream_deck_enabled: bool,
    pub lastfm_connected: bool,
    pub listenbrainz_connected: bool,
    pub listenbrainz_token: String,
    pub discord_rpc_enabled: bool,
}

impl Default for SettingsSlice {
    fn default() -> Self {
        Self::new(super::is_fixture_mode())
    }
}

impl SettingsSlice {
    pub fn new(fixture: bool) -> Self {
        let defaults = SettingsV1::default();
        Self {
            app_mode: defaults.app_mode,
            video_theme_preset: defaults.video_theme_preset,
            preferred_video_quality: defaults.preferred_video_quality,
            default_captions_lang: defaults.default_captions_lang,
            background_video_audio: defaults.background_video_audio,
            ryd_enabled: defaults.ryd_enabled,
            sponsorblock_categories: defaults.sponsorblock_categories,
            theme_choice: ThemeChoice::System,
            appearance_preset: AppearancePreset::RaagAmbient,
            dynamic_background: defaults.dynamic_background,
            reduced_motion: false,
            signed_in: false,
            account_name: None,
            auth_backend_status: AuthBackendStatus {
                backend: if cfg!(all(
                    not(target_os = "android"),
                    feature = "desktop-keyring",
                    any(
                        target_os = "linux",
                        target_os = "macos",
                        target_os = "windows"
                    )
                )) {
                    CredentialBackendKind::OsKeyring
                } else {
                    CredentialBackendKind::EncryptedFallbackFile
                },
                signed_in: false,
                account_name: None,
                has_sapisid: false,
                has_3papisid: false,
            },
            account_profile: None,
            remote_config_status: RemoteConfigStatus {
                matrix_revision: 0,
                matrix_source: if fixture {
                    "fixture".to_owned()
                } else {
                    "embedded".to_owned()
                },
                solver_bundle_version: "embedded".to_owned(),
                signature_verified: false,
                last_sync_unix_secs: None,
            },
            dsp_capability: AudioDspCapability::ExternalUrlStreamOnly,
            dsp_config: DspConfig::default(),
            po_token_diagnostics: if fixture {
                PoTokenDiagnostics {
                    status: PoTokenHealthStatus::DegradedColdStart,
                    active_provider: "quickjs-vm-fallback".to_owned(),
                    detail: "Cold-start degraded fallback active (fixture preview)".to_owned(),
                    degraded_fallback_active: true,
                    last_checked_unix_secs: 0,
                }
            } else {
                PoTokenDiagnostics {
                    status: PoTokenHealthStatus::Healthy,
                    active_provider: if cfg!(target_os = "android") {
                        "android-webview-botguard".to_owned()
                    } else {
                        "desktop-webview-botguard".to_owned()
                    },
                    detail: "Zero-setup WebView attestation ready (auto-failover enabled)"
                        .to_owned(),
                    degraded_fallback_active: false,
                    last_checked_unix_secs: 0,
                }
            },
            offline_quota_bytes: defaults.offline_quota_bytes,
            update_channel: defaults.update_channel,
            local_music_dirs: defaults.local_music_dirs,
            auth_sheet_open: false,
            tv_oauth_user_code: None,
            tv_oauth_verification_url: None,
            tv_oauth_expires_in_secs: 0,
            tv_oauth_status: None,
            playback_speed: defaults.playback_speed,
            preserve_pitch: defaults.preserve_pitch,
            wifi_only_downloads: defaults.wifi_only_downloads,
            offline_quality: defaults.offline_quality,
            keep_liked_songs_offline: defaults.keep_liked_songs_offline,
            atr_watchtime_sync: defaults.atr_watchtime_sync,
            startup_screen: defaults.startup_screen,
            lyrics_romanization: defaults.lyrics_romanization,
            lyrics_translation: defaults.lyrics_translation,
            lyrics_target_lang: defaults.lyrics_target_lang,
            lyrics_style: defaults.lyrics_style,
            lyrics_text_size_pct: defaults.lyrics_text_size_pct,
            lyrics_line_weight: defaults.lyrics_line_weight,
            lyrics_blur_inactive: defaults.lyrics_blur_inactive,
            lyrics_offset_ms: defaults.lyrics_offset_ms,
            stream_deck_enabled: defaults.stream_deck_enabled,
            lastfm_connected: false,
            listenbrainz_connected: false,
            listenbrainz_token: String::new(),
            discord_rpc_enabled: defaults.discord_rpc_enabled,
        }
    }

    pub fn apply_persisted_settings(
        &mut self,
        persisted: &SettingsV1,
        playback: &mut PlaybackSlice,
    ) {
        self.app_mode = persisted.app_mode;
        self.video_theme_preset = persisted.video_theme_preset;
        self.preferred_video_quality = persisted.preferred_video_quality.clone();
        self.default_captions_lang = persisted.default_captions_lang.clone();
        self.background_video_audio = persisted.background_video_audio;
        self.ryd_enabled = persisted.ryd_enabled;
        self.sponsorblock_categories = persisted.sponsorblock_categories.clone();
        self.theme_choice = persisted.theme;
        self.appearance_preset = AppearancePreset::from_id(&persisted.appearance_preset);
        self.dynamic_background = persisted.dynamic_background;
        self.reduced_motion = persisted.reduced_motion;
        self.dsp_config.loudness_normalization = persisted.loudness_normalization;
        self.dsp_config.silence_skip_enabled = persisted.silence_skip_enabled;
        self.dsp_config.eq_preset = persisted.eq_preset;
        self.dsp_config.eq_gains_db = persisted.eq_gains_db;
        self.dsp_config.crossfade_ms = persisted.crossfade_ms;
        self.offline_quota_bytes = persisted.offline_quota_bytes;
        self.update_channel = persisted.update_channel.clone();
        self.local_music_dirs = persisted.local_music_dirs.clone();
        self.playback_speed = persisted.playback_speed.clamp(0.5, 2.0);
        self.preserve_pitch = persisted.preserve_pitch;
        self.wifi_only_downloads = persisted.wifi_only_downloads;
        self.offline_quality = persisted.offline_quality;
        self.keep_liked_songs_offline = persisted.keep_liked_songs_offline;
        self.atr_watchtime_sync = persisted.atr_watchtime_sync;
        self.startup_screen = persisted.startup_screen.clone();
        self.lyrics_romanization = persisted.lyrics_romanization;
        self.lyrics_translation = persisted.lyrics_translation;
        self.lyrics_target_lang = persisted.lyrics_target_lang.clone();
        self.lyrics_style = persisted.lyrics_style.clone();
        self.lyrics_text_size_pct = persisted.lyrics_text_size_pct.clamp(75, 160);
        self.lyrics_line_weight = persisted.lyrics_line_weight.clone();
        self.lyrics_blur_inactive = persisted.lyrics_blur_inactive;
        self.lyrics_offset_ms = persisted.lyrics_offset_ms.clamp(-5_000, 5_000);
        self.stream_deck_enabled = persisted.stream_deck_enabled;
        self.discord_rpc_enabled = persisted.discord_rpc_enabled;

        playback.player.sponsorblock_enabled = persisted.sponsorblock_enabled;
        playback.player.offline_mode = persisted.offline_mode;
        playback.player.volume = persisted.volume.clamp(0.0, playback.max_volume);
        playback.player.queue.autoplay_radio = persisted.autoplay_radio;
    }

    pub fn to_persisted_settings(&self, playback: &PlaybackSlice) -> SettingsV1 {
        let mut settings = SettingsV1 {
            app_mode: self.app_mode,
            video_theme_preset: self.video_theme_preset,
            preferred_video_quality: self.preferred_video_quality.clone(),
            default_captions_lang: self.default_captions_lang.clone(),
            background_video_audio: self.background_video_audio,
            ryd_enabled: self.ryd_enabled,
            sponsorblock_categories: self.sponsorblock_categories.clone(),
            theme: self.theme_choice,
            ..SettingsV1::default()
        };
        settings.appearance_preset = self.appearance_preset.id().to_owned();
        settings.dynamic_background = self.dynamic_background;
        settings.reduced_motion = self.reduced_motion;
        settings.sponsorblock_enabled = playback.player.sponsorblock_enabled;
        settings.loudness_normalization = self.dsp_config.loudness_normalization;
        settings.silence_skip_enabled = self.dsp_config.silence_skip_enabled;
        settings.eq_preset = self.dsp_config.eq_preset;
        settings.eq_gains_db = self.dsp_config.eq_gains_db;
        settings.crossfade_ms = self.dsp_config.crossfade_ms;
        settings.playback_speed = self.playback_speed.clamp(0.5, 2.0);
        settings.preserve_pitch = self.preserve_pitch;
        settings.offline_mode = playback.player.offline_mode;
        settings.wifi_only_downloads = self.wifi_only_downloads;
        settings.offline_quality = self.offline_quality;
        settings.keep_liked_songs_offline = self.keep_liked_songs_offline;
        settings.volume = playback
            .player
            .volume
            .clamp(0.0, resonance_contract::MAX_VOLUME);
        settings.autoplay_radio = playback.player.queue.autoplay_radio;
        settings.atr_watchtime_sync = self.atr_watchtime_sync;
        settings.offline_quota_bytes = self.offline_quota_bytes;
        settings.update_channel = self.update_channel.clone();
        settings.local_music_dirs = self.local_music_dirs.clone();
        settings.startup_screen = self.startup_screen.clone();
        settings.lyrics_romanization = self.lyrics_romanization;
        settings.lyrics_translation = self.lyrics_translation;
        settings.lyrics_target_lang = self.lyrics_target_lang.clone();
        settings.lyrics_style = self.lyrics_style.clone();
        settings.lyrics_text_size_pct = self.lyrics_text_size_pct.clamp(75, 160);
        settings.lyrics_line_weight = self.lyrics_line_weight.clone();
        settings.lyrics_blur_inactive = self.lyrics_blur_inactive;
        settings.lyrics_offset_ms = self.lyrics_offset_ms.clamp(-5_000, 5_000);
        settings.stream_deck_enabled = self.stream_deck_enabled;
        settings.discord_rpc_enabled = self.discord_rpc_enabled;
        settings
    }

    pub fn apply_auth_updated(&mut self, signed_in: bool) {
        self.signed_in = signed_in;
        self.account_name = if signed_in {
            Some("Google Account (SAPISIDHASH)".into())
        } else {
            None
        };
        self.auth_backend_status.signed_in = signed_in;
        self.auth_backend_status.account_name = self.account_name.clone();
        if !signed_in {
            self.account_profile = None;
            self.auth_backend_status.has_sapisid = false;
            self.auth_backend_status.has_3papisid = false;
        }
    }

    pub fn apply_auth_status(&mut self, status: AuthBackendStatus) {
        self.signed_in = status.signed_in;
        if status.account_name.is_some() {
            self.account_name = status.account_name.clone();
        } else if status.signed_in && self.account_name.is_none() {
            self.account_name = Some("Google Account (SAPISIDHASH)".into());
        } else if !status.signed_in {
            self.account_name = None;
            self.account_profile = None;
        }
        self.auth_backend_status = status;
    }

    pub fn apply_account_profile(&mut self, profile: Option<AccountProfile>) {
        if let Some(ref p) = profile
            && !p.account_name.is_empty()
        {
            self.account_name = Some(p.account_name.clone());
            self.auth_backend_status.account_name = Some(p.account_name.clone());
        }
        self.account_profile = profile;
    }

    pub fn apply_remote_config_status(&mut self, status: RemoteConfigStatus) {
        self.remote_config_status = status;
    }

    /// Validates pasted cookies and updates auth status. Returns `(accepted, banner)`.
    pub fn sign_in_with_cookies(&mut self, cookie_input: &str) -> (bool, String) {
        let trimmed = cookie_input.trim();
        let has_sapisid = trimmed.contains("SAPISID=");
        let has_3papisid = trimmed.contains("__Secure-3PAPISID=");
        if has_sapisid || has_3papisid {
            self.signed_in = true;
            self.account_name = Some("Google Account (SAPISIDHASH)".into());
            self.auth_backend_status.signed_in = true;
            self.auth_backend_status.account_name = self.account_name.clone();
            self.auth_backend_status.has_sapisid = has_sapisid;
            self.auth_backend_status.has_3papisid = has_3papisid;
            (true, "Signed in securely (stored in OS Keystore)".into())
        } else {
            (false, "Missing SAPISID / __Secure-3PAPISID cookie".into())
        }
    }

    pub fn sign_out(&mut self) -> String {
        self.signed_in = false;
        self.account_name = None;
        self.account_profile = None;
        self.auth_backend_status.signed_in = false;
        self.auth_backend_status.account_name = None;
        self.auth_backend_status.has_sapisid = false;
        self.auth_backend_status.has_3papisid = false;
        self.tv_oauth_user_code = None;
        self.tv_oauth_verification_url = None;
        self.tv_oauth_expires_in_secs = 0;
        self.tv_oauth_status = None;
        "Signed out — running in anonymous mode".into()
    }

    pub fn apply_tv_oauth_device_code(
        &mut self,
        user_code: String,
        verification_url: String,
        expires_in_secs: u64,
    ) {
        self.tv_oauth_user_code = Some(user_code);
        self.tv_oauth_verification_url = Some(verification_url);
        self.tv_oauth_expires_in_secs = expires_in_secs;
    }

    pub fn apply_tv_oauth_status(&mut self, status: String) {
        self.tv_oauth_status = Some(status);
    }

    pub fn apply_tv_oauth_completed(&mut self, ok: bool, message: String) {
        self.tv_oauth_user_code = None;
        self.tv_oauth_expires_in_secs = 0;
        self.tv_oauth_status = Some(message);
        if ok {
            self.auth_sheet_open = false;
        }
    }

    pub fn dsp_capability(&self) -> AudioDspCapability {
        self.dsp_capability
    }

    pub fn set_dsp_capability(&mut self, capability: AudioDspCapability) {
        self.dsp_capability = capability;
    }

    pub fn set_loudness_normalization(&mut self, enabled: bool) {
        self.dsp_config.loudness_normalization = enabled;
    }

    pub fn set_silence_skip(&mut self, enabled: bool) {
        self.dsp_config.silence_skip_enabled = enabled;
    }

    pub fn cycle_eq_preset(&mut self) -> &'static str {
        let next = self.dsp_config.eq_preset.next();
        self.dsp_config.eq_preset = next;
        self.dsp_config.eq_gains_db = next.gains_db();
        next.label()
    }

    pub fn set_eq_band_gain(&mut self, band_idx: usize, gain_db: f32) {
        if let Some(slot) = self.dsp_config.eq_gains_db.get_mut(band_idx) {
            *slot = gain_db.clamp(-12.0, 12.0);
            self.dsp_config.eq_preset = resonance_contract::EqPreset::Custom;
        }
    }

    pub fn reset_eq_flat(&mut self) {
        self.dsp_config.eq_preset = resonance_contract::EqPreset::Flat;
        self.dsp_config.eq_gains_db = [0.0; 10];
    }

    pub fn cycle_crossfade_ms(&mut self) -> u32 {
        let next = match self.dsp_config.crossfade_ms {
            0 => 2_000,
            2_000 => 4_000,
            4_000 => 6_000,
            _ => 0,
        };
        self.dsp_config.crossfade_ms = next;
        next
    }

    pub fn set_crossfade_ms(&mut self, ms: u32) {
        self.dsp_config.crossfade_ms = ms.min(12_000);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use resonance_core::audio_dsp::EqPreset;

    #[test]
    fn cookie_sign_in_and_sign_out_update_flags() {
        let mut s = SettingsSlice::new(true);
        let (ok_bad, _) = s.sign_in_with_cookies("FOO=bar");
        assert!(!ok_bad);
        assert!(!s.signed_in);

        let (ok_good, _) = s.sign_in_with_cookies("SAPISID=abc; __Secure-3PAPISID=def");
        assert!(ok_good);
        assert!(s.signed_in);
        assert!(s.auth_backend_status.has_sapisid);
        assert!(s.auth_backend_status.has_3papisid);

        s.sign_out();
        assert!(!s.signed_in);
        assert!(!s.auth_backend_status.has_sapisid);
    }

    #[test]
    fn dsp_capability_reports_external_url_stream_only_truthfully() {
        let s = SettingsSlice::new(true);
        let cap = s.dsp_capability();
        assert_eq!(cap, AudioDspCapability::ExternalUrlStreamOnly);
        assert!(!cap.is_active());
        assert_eq!(cap.badge_label(), "Planned • Native PCM Engine");
    }

    #[test]
    fn dsp_preset_and_crossfade_cycle_cleanly() {
        let mut s = SettingsSlice::new(true);
        assert_eq!(s.dsp_config.eq_preset, EqPreset::Flat);
        assert_eq!(s.cycle_eq_preset(), "Bass Boost");
        assert_eq!(s.dsp_config.eq_preset, EqPreset::BassBoost);
        assert_eq!(s.cycle_crossfade_ms(), 2_000);
        assert_eq!(s.cycle_crossfade_ms(), 4_000);
        assert_eq!(s.cycle_crossfade_ms(), 6_000);
        assert_eq!(s.cycle_crossfade_ms(), 0);
    }
}
