//! Thin [`EngineCommand`] dispatcher routing commands to focused domain handlers
//! under `src/live_engine/handlers/`.

use super::{AppEngine, EngineCommand};

impl AppEngine {
    /// Dispatches a typed [`EngineCommand`] onto the background Tokio runtime.
    pub fn dispatch(&self, cmd: EngineCommand) {
        match cmd {
            // Catalog & Search
            EngineCommand::LoadHome
            | EngineCommand::LoadHomeWithMood { .. }
            | EngineCommand::LoadExplore
            | EngineCommand::LoadMoodPlaylists { .. }
            | EngineCommand::LoadAlbumEntity { .. }
            | EngineCommand::LoadArtistEntity { .. }
            | EngineCommand::LoadRelatedTracks { .. }
            | EngineCommand::Search { .. }
            | EngineCommand::SearchSuggestions { .. }
            | EngineCommand::SearchContinuation { .. }
            | EngineCommand::BrowseCollection { .. } => self.dispatch_catalog(cmd),

            // Playback, Queue & DSP (strict FIFO serial actor prevents concurrent command races)
            EngineCommand::PlayTrack(_)
            | EngineCommand::PlayQueue { .. }
            | EngineCommand::PlayNext(_)
            | EngineCommand::PlayLast(_)
            | EngineCommand::NextTrack
            | EngineCommand::PreviousTrack
            | EngineCommand::JumpQueue(_)
            | EngineCommand::MoveQueueItem { .. }
            | EngineCommand::RemoveQueueItem(_)
            | EngineCommand::ClearUpNext
            | EngineCommand::ClearQueue
            | EngineCommand::TogglePlayPause
            | EngineCommand::Pause
            | EngineCommand::SeekMs(_)
            | EngineCommand::SetVolume(_)
            | EngineCommand::SetShuffle(_)
            | EngineCommand::SetRepeatMode(_)
            | EngineCommand::SetAutoplayRadio(_)
            | EngineCommand::SetSponsorBlock(_)
            | EngineCommand::SetSleepTimer(_)
            | EngineCommand::SetPlaybackSpeed { .. }
            | EngineCommand::UpdateDsp(_) => {
                if self.playback_tx.send(cmd).is_err() {
                    log::warn!("playback command actor channel closed");
                }
            }

            // Auth, Config, Cache, Settings & Optimistic Mutations
            EngineCommand::SignIn(_)
            | EngineCommand::SignOut
            | EngineCommand::StartTvOAuth
            | EngineCommand::CancelTvOAuth
            | EngineCommand::LaunchAndroidWebViewSignIn
            | EngineCommand::RefreshRemoteConfig
            | EngineCommand::RefreshPoToken
            | EngineCommand::ClearCaches
            | EngineCommand::PersistSettings { .. }
            | EngineCommand::SetAtrSync(_)
            | EngineCommand::SyncIntegrations(_)
            | EngineCommand::SetLike { .. }
            | EngineCommand::EditPlaylist { .. }
            | EngineCommand::CreatePlaylist { .. }
            | EngineCommand::RenamePlaylist { .. }
            | EngineCommand::DeletePlaylist { .. }
            | EngineCommand::ReportAtr(_) => self.dispatch_account_and_system(cmd),

            // Offline Vault
            EngineCommand::EnqueueDownload(_)
            | EngineCommand::PauseDownload(_)
            | EngineCommand::ResumeDownload(_)
            | EngineCommand::CancelDownload(_)
            | EngineCommand::DeleteDownload(_)
            | EngineCommand::PinCollection { .. }
            | EngineCommand::UnpinCollection(_) => self.dispatch_vault(cmd),

            // Local Media
            EngineCommand::LoadLocalMedia
            | EngineCommand::AddLocalFolder(_)
            | EngineCommand::RemoveLocalFolder(_)
            | EngineCommand::RescanLocalMedia => self.dispatch_local_media(cmd),

            // Listen Together Rooms
            EngineCommand::CreateRoom { .. }
            | EngineCommand::JoinRoom { .. }
            | EngineCommand::LeaveRoom
            | EngineCommand::VoteSkipRoom
            | EngineCommand::SendRoomReaction(_)
            | EngineCommand::KickRoomParticipant(_)
            | EngineCommand::TransferRoomHost(_)
            | EngineCommand::SuggestRoomTrack(_)
            | EngineCommand::RemoveRoomTrack(_)
            | EngineCommand::MoveRoomTrack { .. }
            | EngineCommand::SetRoomQueuePermission(_) => self.dispatch_rooms(cmd),

            // LAN Casting
            EngineCommand::StartCastDiscovery
            | EngineCommand::StopCastDiscovery
            | EngineCommand::ConnectCastDevice(_)
            | EngineCommand::DisconnectCast
            | EngineCommand::SetCastVolume(_) => self.dispatch_cast(cmd),

            // Signed Auto-Updater
            EngineCommand::CheckForUpdates { .. }
            | EngineCommand::DownloadUpdate(_)
            | EngineCommand::CancelUpdateDownload
            | EngineCommand::InstallUpdateOnQuit
            | EngineCommand::RestartToInstallUpdate => self.dispatch_updater(cmd),

            // YouTube Video On-Device Extraction & Embedded Video Player
            EngineCommand::LoadVideoHome
            | EngineCommand::LoadTrending(_)
            | EngineCommand::LoadShorts
            | EngineCommand::SearchVideos { .. }
            | EngineCommand::VideoSearchSuggestions { .. }
            | EngineCommand::OpenVideo { .. }
            | EngineCommand::LoadVideoComments { .. }
            | EngineCommand::LoadChannel { .. }
            | EngineCommand::ToggleSubscribeChannel(_)
            | EngineCommand::ImportSubscriptionsJson(_)
            | EngineCommand::SaveVideoProgress { .. }
            | EngineCommand::ClearWatchHistory
            | EngineCommand::EnqueueVideoDownload { .. }
            | EngineCommand::TogglePauseVideoDownload(_)
            | EngineCommand::DeleteVideoDownload(_)
            | EngineCommand::VideoPlayer(_) => self.dispatch_video(cmd),
        }
    }
}
