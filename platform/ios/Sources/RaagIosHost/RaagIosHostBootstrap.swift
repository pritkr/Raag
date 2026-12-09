// SPDX-License-Identifier: GPL-3.0-or-later
#if os(iOS)
import Foundation
import RaagFFI
import UIKit

/// Installs the Swift iOS host callback table into Rust `platform/ios.rs` at app startup.
/// Call `RaagIosHostBootstrap.installBridge()` from `UIApplicationDelegate.didFinishLaunchingWithOptions`.
public enum RaagIosHostBootstrap {
    public static func installBridge() {
        var table = IosHostCallbackTable()

        table.activate_audio_session = {
            RaagAudioSessionManager.shared.activateAudioSession()
        }
        table.load_and_play_url = { urlPtr, titlePtr, artistPtr, durationMs in
            guard let urlPtr, let titlePtr, let artistPtr else { return false }
            return RaagAudioSessionManager.shared.loadAndPlay(
                urlString: String(cString: urlPtr),
                title: String(cString: titlePtr),
                artist: String(cString: artistPtr),
                durationMs: durationMs
            )
        }
        table.set_playing = { playing in
            RaagAudioSessionManager.shared.setPlaying(playing)
        }
        table.seek_ms = { positionMs in
            RaagAudioSessionManager.shared.seek(positionMs: positionMs)
        }
        table.set_volume = { volume in
            RaagAudioSessionManager.shared.setVolume(volume)
        }
        table.stop_playback = {
            RaagAudioSessionManager.shared.stop()
        }
        table.update_now_playing = { titlePtr, artistPtr, albumPtr, artPtr, durationMs, positionMs, playing in
            let title = titlePtr.map { String(cString: $0) } ?? ""
            let artist = artistPtr.map { String(cString: $0) } ?? ""
            let album = albumPtr.map { String(cString: $0) } ?? ""
            let art = artPtr.map { String(cString: $0) }
            RaagAudioSessionManager.shared.updateNowPlaying(
                title: title,
                artist: artist,
                album: album,
                artworkURL: art,
                durationMs: durationMs,
                positionMs: positionMs,
                playing: playing
            )
        }
        table.keychain_load = { outBuf, bufLen in
            guard let outBuf, bufLen > 1, let json = RaagKeychainBridge.loadSessionJSON() else {
                return -1
            }
            return Self.writeCString(json, to: outBuf, maxLen: bufLen)
        }
        table.keychain_save = { jsonPtr in
            guard let jsonPtr else { return false }
            return RaagKeychainBridge.saveSessionJSON(String(cString: jsonPtr))
        }
        table.keychain_clear = {
            RaagKeychainBridge.clearSession()
        }
        table.app_attest_mint = { bindingPtr, outBuf, bufLen in
            guard let bindingPtr, let outBuf, bufLen > 1 else { return -1 }
            let binding = String(cString: bindingPtr)
            guard let token = RaagAppAttestBridge.shared.mintAttestationToken(binding: binding) else {
                return -1
            }
            return Self.writeCString(token, to: outBuf, maxLen: bufLen)
        }
        table.carplay_update_tab = { tabPtr, jsonPtr in
            guard let tabPtr, let jsonPtr else { return }
            RaagCarPlaySceneDelegate.updateTab(
                tabId: String(cString: tabPtr),
                tracksJSON: String(cString: jsonPtr)
            )
        }
        table.copy_to_pasteboard = { textPtr in
            guard let textPtr else { return false }
            let text = String(cString: textPtr)
            DispatchQueue.main.async {
                UIPasteboard.general.string = text
            }
            return true
        }

        raag_ios_register_host_callbacks(table)
    }

    private static func writeCString(_ value: String, to outBuf: UnsafeMutablePointer<CChar>, maxLen: Int) -> Int {
        let utf8 = Array(value.utf8)
        guard utf8.count < maxLen else { return -1 }
        for (i, byte) in utf8.enumerated() {
            outBuf[i] = CChar(bitPattern: byte)
        }
        outBuf[utf8.count] = 0
        return utf8.count
    }
}
#endif
