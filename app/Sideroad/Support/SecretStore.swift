import Foundation
import Security
import os

/// Secrets of the accounts and the Anisette identity of this Mac, kept in a
/// single Keychain item: the app is signed ad hoc, so macOS asks again for
/// access to each item after every update.
final class SecretStore: SigningKeyStore, AnisetteIdentityStore,
    @unchecked Sendable
{
    private struct Secrets: Codable {
        var anisette: StoredIdentity?
        var accounts: [String: AccountSecrets] = [:]
    }

    private struct StoredIdentity: Codable {
        var deviceID: String
        var provisioningData: Data

        enum CodingKeys: String, CodingKey {
            case deviceID = "device_id"
            case provisioningData = "provisioning_data"
        }
    }

    private struct AccountSecrets: Codable {
        var gsToken: String
        /// Private keys of the signing certificates, by team ID.
        var signingKeys: [String: String] = [:]

        enum CodingKeys: String, CodingKey {
            case gsToken = "gs_token"
            case signingKeys = "signing_keys"
        }
    }

    enum Failure: Error, LocalizedError {
        case keychain(OSStatus)

        var errorDescription: String? {
            switch self {
            case .keychain(let status):
                let message = SecCopyErrorMessageString(status, nil)
                return (message as String?) ?? "Keychain error \(status)."
            }
        }
    }

    private static let service = "fr.harrycow.Sideroad"
    private static let item = "secrets"

    private let lock = NSLock()
    /// Read once, then kept in memory.
    private var cache: Secrets?

    /// Token from GrandSlam for the account, if saved.
    func gsToken(adsid: String) throws -> String? {
        try withSecrets { $0.accounts[adsid]?.gsToken }
    }

    /// Saves the token of an account signed in, keeping its keys.
    func saveGSToken(_ token: String, adsid: String) throws {
        try updateSecrets { secrets in
            if secrets.accounts[adsid] == nil {
                secrets.accounts[adsid] = AccountSecrets(gsToken: token)
            } else {
                secrets.accounts[adsid]?.gsToken = token
            }
        }
    }

    /// Removes the token and the keys of the account.
    func removeAccount(adsid: String) throws {
        try updateSecrets { $0.accounts[adsid] = nil }
    }

    /// Forgets the Anisette identity, so that a new one is provisioned at
    /// the next use.
    func removeAnisetteIdentity() throws {
        try updateSecrets { $0.anisette = nil }
    }

    // MARK: AnisetteIdentityStore

    func anisetteIdentity() -> AnisetteIdentity? {
        do {
            return try withSecrets { secrets in
                secrets.anisette.map {
                    AnisetteIdentity(
                        deviceId: $0.deviceID,
                        provisioningData: $0.provisioningData
                    )
                }
            }
        } catch {
            Logger.secrets.error("Cannot read the Anisette identity: \(error)")
            return nil
        }
    }

    func saveAnisetteIdentity(identity: AnisetteIdentity) {
        do {
            try updateSecrets {
                $0.anisette = StoredIdentity(
                    deviceID: identity.deviceId,
                    provisioningData: identity.provisioningData
                )
            }
        } catch {
            Logger.secrets.error("Cannot save the Anisette identity: \(error)")
        }
    }

    // MARK: SigningKeyStore

    func signingKey(adsid: String, teamId: String) -> String? {
        do {
            return try withSecrets {
                $0.accounts[adsid]?.signingKeys[teamId]
            }
        } catch {
            Logger.secrets.error("Cannot read the signing key: \(error)")
            return nil
        }
    }

    func saveSigningKey(adsid: String, teamId: String, key: String) {
        do {
            try updateSecrets { $0.accounts[adsid]?.signingKeys[teamId] = key }
        } catch {
            Logger.secrets.error("Cannot save the signing key: \(error)")
        }
    }

    // MARK: Keychain

    private func withSecrets<T>(_ read: (Secrets) -> T) throws -> T {
        lock.lock()
        defer { lock.unlock() }
        return read(try loadedSecrets())
    }

    private func updateSecrets(_ change: (inout Secrets) -> Void) throws {
        lock.lock()
        defer { lock.unlock() }
        var secrets = try loadedSecrets()
        change(&secrets)
        try Self.write(secrets)
        cache = secrets
    }

    /// Call with `lock` held.
    private func loadedSecrets() throws -> Secrets {
        if let cache { return cache }
        let secrets = try Self.read() ?? Secrets()
        cache = secrets
        return secrets
    }

    private static var query: [CFString: Any] {
        [
            kSecClass: kSecClassGenericPassword,
            kSecAttrService: service,
            kSecAttrAccount: item,
        ]
    }

    private static func read() throws -> Secrets? {
        var query = query
        query[kSecReturnData] = true
        var result: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &result)
        switch status {
        case errSecSuccess:
            guard let data = result as? Data else { return nil }
            return try JSONDecoder().decode(Secrets.self, from: data)
        case errSecItemNotFound:
            return nil
        default:
            throw Failure.keychain(status)
        }
    }

    private static func write(_ secrets: Secrets) throws {
        let data = try JSONEncoder().encode(secrets)
        let status = SecItemUpdate(
            query as CFDictionary,
            [kSecValueData: data] as CFDictionary
        )
        switch status {
        case errSecSuccess:
            return
        case errSecItemNotFound:
            var item = query
            item[kSecValueData] = data
            item[kSecAttrLabel] = "Sideroad"
            let status = SecItemAdd(item as CFDictionary, nil)
            if status != errSecSuccess { throw Failure.keychain(status) }
        default:
            throw Failure.keychain(status)
        }
    }
}

extension Logger {
    static let secrets = Logger(
        subsystem: "fr.harrycow.Sideroad",
        category: "secrets"
    )
}
