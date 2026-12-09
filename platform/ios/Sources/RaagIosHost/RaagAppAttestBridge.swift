// SPDX-License-Identifier: GPL-3.0-or-later
#if os(iOS)
import CryptoKit
import DeviceCheck
import Foundation

/// Hardware-backed `DCAppAttestService` / iOSGuard attestation hook for `IosAppAttestPoTokenProvider`.
///
/// Generates and caches a Secure Enclave App Attest key ID in UserDefaults (non-secret handle)
/// and produces base64url-encoded hardware assertions bound to the requested content binding.
public final class RaagAppAttestBridge {
    public static let shared = RaagAppAttestBridge()

    private let defaultsKey = "dev.resonance.ytmusic.app_attest_key_id"
    private let lock = NSLock()
    private var cachedKeyId: String?

    private init() {
        cachedKeyId = UserDefaults.standard.string(forKey: defaultsKey)
    }

    /// Synchronously mints an App Attest assertion token for the given content binding.
    /// Returns `nil` on Simulator or unsupported devices so Rust falls back cleanly.
    public func mintAttestationToken(binding: String) -> String? {
        let service = DCAppAttestService.shared
        guard service.isSupported else {
            return nil
        }

        let keyId = ensureKeyId(service: service)
        guard let activeKeyId = keyId else {
            return nil
        }

        let payload = Data(binding.utf8)
        let hash = Data(SHA256.hash(data: payload))
        let semaphore = DispatchSemaphore(value: 0)
        var assertionToken: String?

        service.generateAssertion(activeKeyId, clientDataHash: hash) { data, _ in
            if let data {
                assertionToken = Self.base64UrlEncode(data)
            }
            semaphore.signal()
        }
        _ = semaphore.wait(timeout: .now() + 4.0)
        return assertionToken
    }

    private func ensureKeyId(service: DCAppAttestService) -> String? {
        lock.lock()
        if let existing = cachedKeyId, !existing.isEmpty {
            lock.unlock()
            return existing
        }
        lock.unlock()

        let semaphore = DispatchSemaphore(value: 0)
        var generated: String?
        service.generateKey { keyId, _ in
            generated = keyId
            semaphore.signal()
        }
        _ = semaphore.wait(timeout: .now() + 4.0)

        if let generated, !generated.isEmpty {
            lock.lock()
            cachedKeyId = generated
            UserDefaults.standard.set(generated, forKey: defaultsKey)
            lock.unlock()
        }
        return generated
    }

    private static func base64UrlEncode(_ data: Data) -> String {
        data.base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
    }
}
#endif
