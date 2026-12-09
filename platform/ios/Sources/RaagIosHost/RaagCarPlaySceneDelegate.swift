// SPDX-License-Identifier: GPL-3.0-or-later
#if os(iOS)
import CarPlay
import Foundation
import RaagFFI

/// Lightweight decodable track summary pushed by Rust `update_ios_carplay_tab`.
private struct CarPlayTrackEntry: Decodable {
    let id: String
    let title: String
    let artists: [CarPlayArtist]?
    let album: String?
}

private struct CarPlayArtist: Decodable {
    let name: String
}

/// Optional CarPlay `CPTemplateApplicationSceneDelegate` surfacing Home, Downloads, Library, and Queue.
public final class RaagCarPlaySceneDelegate: UIResponder, CPTemplateApplicationSceneDelegate {
    private static let lock = NSLock()
    private static var tabTracks: [String: [CarPlayTrackEntry]] = [:]
    private static weak var activeDelegate: RaagCarPlaySceneDelegate?

    private var interfaceController: CPInterfaceController?

    public static func updateTab(tabId: String, tracksJSON: String) {
        guard let data = tracksJSON.data(using: .utf8),
              let decoded = try? JSONDecoder().decode([CarPlayTrackEntry].self, from: data) else {
            return
        }
        lock.lock()
        tabTracks[tabId] = decoded
        let delegate = activeDelegate
        lock.unlock()
        DispatchQueue.main.async {
            delegate?.rebuildRootTemplate()
        }
    }

    public func templateApplicationScene(
        _ templateApplicationScene: CPTemplateApplicationScene,
        didConnect interfaceController: CPInterfaceController
    ) {
        self.interfaceController = interfaceController
        Self.lock.lock()
        Self.activeDelegate = self
        Self.lock.unlock()
        rebuildRootTemplate()
    }

    public func templateApplicationScene(
        _ templateApplicationScene: CPTemplateApplicationScene,
        didDisconnectInterfaceController interfaceController: CPInterfaceController
    ) {
        Self.lock.lock()
        if Self.activeDelegate === self {
            Self.activeDelegate = nil
        }
        Self.lock.unlock()
        self.interfaceController = nil
    }

    private func rebuildRootTemplate() {
        guard let controller = interfaceController else { return }
        let tabs: [(String, String, String)] = [
            ("tab_home", "Home", "house.fill"),
            ("tab_downloads", "Downloads", "arrow.down.circle.fill"),
            ("tab_library", "Library", "music.note.list"),
            ("tab_queue", "Queue", "list.bullet"),
        ]
        let templates: [CPListTemplate] = tabs.map { (id, title, symbol) in
            let entries: [CarPlayTrackEntry]
            Self.lock.lock()
            entries = Self.tabTracks[id] ?? []
            Self.lock.unlock()

            let items: [CPListItem] = entries.prefix(40).map { entry in
                let artistLine = entry.artists?.map(\.name).joined(separator: ", ") ?? ""
                let item = CPListItem(text: entry.title, detailText: artistLine)
                item.handler = { _, completion in
                    _ = raag_ios_dispatch_media_command(1, -1)
                    completion()
                }
                return item
            }
            let section = CPListSection(items: items)
            let list = CPListTemplate(title: title, sections: [section])
            list.tabImage = UIImage(systemName: symbol)
            return list
        }
        controller.setRootTemplate(CPTabBarTemplate(templates: templates), animated: false, completion: nil)
    }
}
#endif
