import Foundation
import Security
import os

/// Secrets of the accounts, the Anisette identity of this Mac, its pairing
/// records with the devices and the private keys of the imported profiles,
/// kept in a single Keychain item: the app is signed ad hoc, so macOS asks
/// again for access to each item after every update.
final class SecretStore: SigningKeyStore, AnisetteIdentityStore,
    PairingRecordStore, @unchecked Sendable
{
    private struct Secrets: Codable {
        var anisette: StoredIdentity?
        var accounts: [String: AccountSecrets] = [:]
        /// By UDID. Optional: older items don't have it.
        var devices: [String: DeviceSecrets]?
        /// By UUID of the imported profile. Optional: older items don't
        /// have it.
        var provisioningProfiles: [String: ProfileSecrets]?

        enum CodingKeys: String, CodingKey {
            case anisette, accounts, devices
            case provisioningProfiles = "provisioning_profiles"
        }
    }

    private struct ProfileSecrets: Codable {
        /// The private key of the certificate of the profile, in PKCS#8 PEM.
        var privateKey: String

        enum CodingKeys: String, CodingKey {
            case privateKey = "private_key"
        }
    }

    private struct DeviceSecrets: Codable {
        /// Remote pairing record of this Mac with the device, which apps
        /// such as SideStore take as their pairing file.
        var pairingRecord: Data?

        enum CodingKeys: String, CodingKey {
            case pairingRecord = "pairing_record"
        }
    }

    private struct StoredIdentity: Codable {
        var deviceID: String
        var provisioningData: Data
        /// Version of the provisioning that created it: missing from the
        /// identities provisioned before versions, all outdated.
        var version: UInt32?

        enum CodingKeys: String, CodingKey {
            case deviceID = "device_id"
            case provisioningData = "provisioning_data"
            case version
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

    /// Forgets the Anisette identity if it was provisioned by another
    /// version than `anisetteIdentityVersion()`, which Apple may refuse.
    /// Returns whether it was forgotten.
    func removeOutdatedAnisetteIdentity() throws -> Bool {
        let outdated = try withSecrets { secrets in
            secrets.anisette.map { $0.version != anisetteIdentityVersion() }
                ?? false
        }
        if outdated {
            try removeAnisetteIdentity()
        }
        return outdated
    }

    // MARK: AnisetteIdentityStore

    func anisetteIdentity() -> AnisetteIdentity? {
        do {
            return try withSecrets { secrets in
                secrets.anisette.map {
                    AnisetteIdentity(
                        deviceId: $0.deviceID,
                        provisioningData: $0.provisioningData,
                        version: $0.version ?? 0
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
                    provisioningData: identity.provisioningData,
                    version: identity.version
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

    // MARK: PairingRecordStore

    func pairingRecord(udid: String) -> Data? {
        do {
            return try withSecrets { $0.devices?[udid]?.pairingRecord }
        } catch {
            Logger.secrets.error("Cannot read the pairing record: \(error)")
            return nil
        }
    }

    func savePairingRecord(udid: String, record: Data) {
        do {
            try updateSecrets { secrets in
                var devices = secrets.devices ?? [:]
                devices[udid, default: DeviceSecrets()].pairingRecord = record
                secrets.devices = devices
            }
        } catch {
            Logger.secrets.error("Cannot save the pairing record: \(error)")
        }
    }

    /// Forgets the pairing records of every device: Sideroad pairs again
    /// the next time it installs a pairing file.
    func removePairingRecords() throws {
        try updateSecrets { $0.devices = nil }
    }

    // MARK: Imported profiles

    /// The private key of the certificate of the imported profile `uuid`.
    func profileKey(uuid: String) throws -> String? {
        try withSecrets { $0.provisioningProfiles?[uuid]?.privateKey }
    }

    func saveProfileKey(_ key: String, uuid: String) throws {
        try updateSecrets { secrets in
            var profiles = secrets.provisioningProfiles ?? [:]
            profiles[uuid] = ProfileSecrets(privateKey: key)
            secrets.provisioningProfiles = profiles
        }
    }

    func removeProfileKey(uuid: String) throws {
        try updateSecrets { $0.provisioningProfiles?[uuid] = nil }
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
