// SPDX-License-Identifier: GPL-3.0-or-later
#if os(iOS)
import Foundation
import Security

/// Persists Resonance's serialized `AuthSession` in iOS Keychain Services
/// using `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly` (never backed up to iCloud).
public enum RaagKeychainBridge {
    private static let service = "dev.resonance.ytmusic.auth"
    private static let account = "youtube_music_session"

    public static func loadSessionJSON() -> String? {
        let query: [CFString: Any] = [
            kSecClass: kSecClassGenericPassword,
            kSecAttrService: service,
            kSecAttrAccount: account,
            kSecReturnData: true,
            kSecMatchLimit: kSecMatchLimitOne,
        ]
        var result: AnyObject?
        let status = SecItemCopyMatching(query as CFDictionary, &result)
        guard status == errSecSuccess, let data = result as? Data else {
            return nil
        }
        return String(data: data, encoding: .utf8)
    }

    @discardableResult
    public static func saveSessionJSON(_ json: String) -> Bool {
        guard let data = json.data(using: .utf8) else { return false }
        _ = clearSession()
        let attrs: [CFString: Any] = [
            kSecClass: kSecClassGenericPassword,
            kSecAttrService: service,
            kSecAttrAccount: account,
            kSecValueData: data,
            kSecAttrAccessible: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
        ]
        return SecItemAdd(attrs as CFDictionary, nil) == errSecSuccess
    }

    @discardableResult
    public static func clearSession() -> Bool {
        let query: [CFString: Any] = [
            kSecClass: kSecClassGenericPassword,
            kSecAttrService: service,
            kSecAttrAccount: account,
        ]
        let status = SecItemDelete(query as CFDictionary)
        return status == errSecSuccess || status == errSecItemNotFound
    }
}
#endif
