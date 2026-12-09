// SPDX-License-Identifier: GPL-3.0-or-later
#if os(iOS)
import AVFoundation
import Foundation
import MediaPlayer
import RaagFFI
import UIKit

/// Manages `AVAudioSession` background playback, `AVPlayer` loopback streaming,
/// `MPRemoteCommandCenter` lock-screen/Bluetooth/CarPlay controls, and `MPNowPlayingInfoCenter`.
public final class RaagAudioSessionManager {
    public static let shared = RaagAudioSessionManager()

    private let player = AVPlayer()
    private let queue = DispatchQueue(label: "dev.resonance.ytmusic.ios.audio")
    private var remoteConfigured = false
    private var observersInstalled = false
    private var artworkTask: URLSessionDataTask?
    private var lastArtworkURL: String?

    private init() {
        player.automaticallyWaitsToMinimizeStalling = true
        player.allowsExternalPlayback = true
    }

    @discardableResult
    public func activateAudioSession() -> Bool {
        let session = AVAudioSession.sharedInstance()
        do {
            try session.setCategory(
                .playback,
                mode: .default,
                policy: .longFormAudio,
                options: [.allowAirPlay, .allowBluetoothA2DP]
            )
            try session.setActive(true)
            installObserversIfNeeded()
            configureRemoteCommandsIfNeeded()
            return true
        } catch {
            return false
        }
    }

    public func loadAndPlay(urlString: String, title: String, artist: String, durationMs: UInt64) -> Bool {
        guard let url = URL(string: urlString) else { return false }
        _ = activateAudioSession()
        DispatchQueue.main.async {
            let item = AVPlayerItem(url: url)
            self.player.replaceCurrentItem(with: item)
            self.player.play()
        }
        updateNowPlaying(
            title: title,
            artist: artist,
            album: "",
            artworkURL: nil,
            durationMs: durationMs,
            positionMs: 0,
            playing: true
        )
        return true
    }

    public func setPlaying(_ playing: Bool) -> Bool {
        DispatchQueue.main.async {
            if playing {
                self.player.play()
            } else {
                self.player.pause()
            }
        }
        return true
    }

    public func seek(positionMs: UInt64) -> Bool {
        let target = CMTime(value: Int64(positionMs), timescale: 1000)
        DispatchQueue.main.async {
            self.player.seek(to: target, toleranceBefore: .zero, toleranceAfter: .zero)
        }
        return true
    }

    public func setVolume(_ volume: Float) -> Bool {
        let clamped = max(0.0, min(1.0, volume))
        DispatchQueue.main.async {
            self.player.volume = clamped
        }
        return true
    }

    public func stop() -> Bool {
        DispatchQueue.main.async {
            self.player.pause()
            self.player.replaceCurrentItem(with: nil)
            MPNowPlayingInfoCenter.default().nowPlayingInfo = nil
        }
        return true
    }

    public func updateNowPlaying(
        title: String,
        artist: String,
        album: String,
        artworkURL: String?,
        durationMs: UInt64,
        positionMs: UInt64,
        playing: Bool
    ) {
        DispatchQueue.main.async {
            var info = MPNowPlayingInfoCenter.default().nowPlayingInfo ?? [:]
            info[MPMediaItemPropertyTitle] = title
            info[MPMediaItemPropertyArtist] = artist
            if !album.isEmpty {
                info[MPMediaItemPropertyAlbumTitle] = album
            }
            info[MPMediaItemPropertyPlaybackDuration] = Double(durationMs) / 1000.0
            info[MPNowPlayingInfoPropertyElapsedPlaybackTime] = Double(positionMs) / 1000.0
            info[MPNowPlayingInfoPropertyPlaybackRate] = playing ? 1.0 : 0.0
            MPNowPlayingInfoCenter.default().nowPlayingInfo = info

            if let art = artworkURL, !art.isEmpty, art != self.lastArtworkURL, let url = URL(string: art) {
                self.lastArtworkURL = art
                self.artworkTask?.cancel()
                self.artworkTask = URLSession.shared.dataTask(with: url) { data, _, _ in
                    guard let data, let image = UIImage(data: data) else { return }
                    let artwork = MPMediaItemArtwork(boundsSize: image.size) { _ in image }
                    DispatchQueue.main.async {
                        var updated = MPNowPlayingInfoCenter.default().nowPlayingInfo ?? [:]
                        updated[MPMediaItemPropertyArtwork] = artwork
                        MPNowPlayingInfoCenter.default().nowPlayingInfo = updated
                    }
                }
                self.artworkTask?.resume()
            }
        }
    }

    private func installObserversIfNeeded() {
        guard !observersInstalled else { return }
        observersInstalled = true
        let nc = NotificationCenter.default
        nc.addObserver(
            forName: AVAudioSession.interruptionNotification,
            object: nil,
            queue: .main
        ) { note in
            guard let info = note.userInfo,
                  let typeVal = info[AVAudioSessionInterruptionTypeKey] as? UInt,
                  let type = AVAudioSession.InterruptionType(rawValue: typeVal) else { return }
            switch type {
            case .began:
                _ = raag_ios_dispatch_media_command(8, -1)
            case .ended:
                let optVal = (info[AVAudioSessionInterruptionOptionKey] as? UInt) ?? 0
                let opts = AVAudioSession.InterruptionOptions(rawValue: optVal)
                if opts.contains(.shouldResume) {
                    _ = raag_ios_dispatch_media_command(9, -1)
                }
            @unknown default:
                break
            }
        }
        nc.addObserver(
            forName: AVAudioSession.routeChangeNotification,
            object: nil,
            queue: .main
        ) { note in
            guard let info = note.userInfo,
                  let reasonVal = info[AVAudioSessionRouteChangeReasonKey] as? UInt,
                  let reason = AVAudioSession.RouteChangeReason(rawValue: reasonVal) else { return }
            if reason == .oldDeviceUnavailable {
                _ = raag_ios_dispatch_media_command(10, -1)
            }
        }
    }

    private func configureRemoteCommandsIfNeeded() {
        guard !remoteConfigured else { return }
        remoteConfigured = true
        let center = MPRemoteCommandCenter.shared()
        center.playCommand.isEnabled = true
        center.playCommand.addTarget { _ in
            raag_ios_dispatch_media_command(1, -1) ? .success : .commandFailed
        }
        center.pauseCommand.isEnabled = true
        center.pauseCommand.addTarget { _ in
            raag_ios_dispatch_media_command(2, -1) ? .success : .commandFailed
        }
        center.togglePlayPauseCommand.isEnabled = true
        center.togglePlayPauseCommand.addTarget { _ in
            raag_ios_dispatch_media_command(3, -1) ? .success : .commandFailed
        }
        center.nextTrackCommand.isEnabled = true
        center.nextTrackCommand.addTarget { _ in
            raag_ios_dispatch_media_command(4, -1) ? .success : .commandFailed
        }
        center.previousTrackCommand.isEnabled = true
        center.previousTrackCommand.addTarget { _ in
            raag_ios_dispatch_media_command(5, -1) ? .success : .commandFailed
        }
        center.changePlaybackPositionCommand.isEnabled = true
        center.changePlaybackPositionCommand.addTarget { event in
            guard let posEvent = event as? MPChangePlaybackPositionCommandEvent else {
                return .commandFailed
            }
            let ms = Int64(max(0.0, posEvent.positionTime * 1000.0))
            return raag_ios_dispatch_media_command(6, ms) ? .success : .commandFailed
        }
        center.stopCommand.isEnabled = true
        center.stopCommand.addTarget { _ in
            raag_ios_dispatch_media_command(7, -1) ? .success : .commandFailed
        }
    }
}
#endif
