import Foundation
import Observation
import os

/// Provisioning profiles imported with the private key of their
/// certificate, to sign without an Apple Account: each profile in its own
/// folder of the app's data, named after its UUID, its key in the Keychain,
/// and its settings, such as the name given in Sideroad, in the user
/// defaults.
@MainActor
@Observable
final class ProfilesModel {
    /// A profile saved in the app's data.
    struct SavedProfile: Identifiable {
        let info: ProfileInfo
        /// The `.mobileprovision` file.
        let data: Data
        /// Name given in Sideroad, in place of the one of the profile.
        let customName: String?

        var id: String { info.uuid }

        var name: String { customName ?? info.name }
    }

    /// Settings of a profile, saved in the user defaults by UUID.
    private struct Settings: Codable {
        var name: String?

        var isEmpty: Bool { name == nil }
    }

    private(set) var profiles: [SavedProfile] = []
    var selectedID: String?
    /// Whether the import sheet of the settings is shown.
    var isImporting = false
    var presentedError: PresentedError?

    private let secrets: SecretStore
    private let defaults = UserDefaults.standard
    private static let settingsKey = "profiles"

    /// Where the profiles are saved:
    /// `~/Library/Application Support/Sideroad/Provisioning Profiles`.
    static let directory = URL.applicationSupportDirectory
        .appending(path: "Sideroad/Provisioning Profiles", directoryHint: .isDirectory)

    private static let fileName = "profile.mobileprovision"

    init(secrets: SecretStore) {
        self.secrets = secrets
        load()
    }

    var selectedProfile: SavedProfile? {
        profiles.first { $0.id == selectedID }
    }

    /// The profiles that allow the device `udid`: those of all devices
    /// without one.
    func available(for udid: String?) -> [SavedProfile] {
        guard let udid else { return profiles }
        return profiles.filter { profile in
            profile.info.allDevices
                || profile.info.devices.contains { $0.caseInsensitiveCompare(udid) == .orderedSame }
        }
    }

    /// Reads the saved profiles, sorted by name.
    func load() {
        let settings = loadSettings()
        let folders = (try? FileManager.default.contentsOfDirectory(
            at: Self.directory,
            includingPropertiesForKeys: nil,
            options: .skipsHiddenFiles
        )) ?? []
        profiles = folders.compactMap { folder in
            let url = folder.appending(path: Self.fileName)
            guard let data = try? Data(contentsOf: url) else { return nil }
            do {
                let info = try profileInfo(profile: data)
                return SavedProfile(
                    info: info,
                    data: data,
                    customName: settings[info.uuid]?.name
                )
            } catch {
                Logger.profiles.error("Cannot read \(url.path(percentEncoded: false)): \(error)")
                return nil
            }
        }
        .sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
    }

    /// Gives the profile `id` the name `name` in Sideroad, or its own name
    /// again if `name` is nil, empty or the same.
    func rename(_ id: String, to name: String?) {
        guard let profile = profiles.first(where: { $0.id == id }) else { return }
        let name = name?.trimmingCharacters(in: .whitespacesAndNewlines)
        var settings = loadSettings()
        var profileSettings = settings[id] ?? Settings()
        profileSettings.name = name.flatMap {
            $0.isEmpty || $0 == profile.info.name ? nil : $0
        }
        settings[id] = profileSettings.isEmpty ? nil : profileSettings
        saveSettings(settings)
        load()
    }

    private func loadSettings() -> [String: Settings] {
        guard let data = defaults.data(forKey: Self.settingsKey) else { return [:] }
        do {
            return try JSONDecoder().decode([String: Settings].self, from: data)
        } catch {
            Logger.profiles.error("Cannot read the profile settings: \(error)")
            return [:]
        }
    }

    private func saveSettings(_ settings: [String: Settings]) {
        if settings.isEmpty {
            defaults.removeObject(forKey: Self.settingsKey)
        } else if let data = try? JSONEncoder().encode(settings) {
            defaults.set(data, forKey: Self.settingsKey)
        }
    }

    /// Imports the profile with the private key of the `.p12` file, which
    /// is opened without a password first: fails with
    /// `SideroadError.CertificatePasswordRequired` if it needs one.
    @discardableResult
    func add(profile: URL, pkcs12: URL, password: String) async throws -> ProfileInfo {
        let data = try Data(contentsOf: profile)
        let pkcs12 = try Data(contentsOf: pkcs12)
        let info = try profileInfo(profile: data)
        if profiles.contains(where: { $0.id == info.uuid }) {
            throw Failure.exists
        }
        let imported = try await importProfile(profile: data, pkcs12: pkcs12, password: password)
        let folder = Self.directory.appending(path: imported.info.uuid, directoryHint: .isDirectory)
        try Self.createPrivateFolder(Self.directory)
        try Self.createPrivateFolder(folder)
        let file = folder.appending(path: Self.fileName).path(percentEncoded: false)
        // Only this user can read it: it names the devices and the team.
        guard FileManager.default.createFile(
            atPath: file,
            contents: data,
            attributes: [.posixPermissions: 0o600]
        ) else {
            throw CocoaError(.fileWriteUnknown)
        }
        do {
            try secrets.saveProfileKey(imported.privateKey, uuid: imported.info.uuid)
        } catch {
            try? FileManager.default.removeItem(at: folder)
            throw error
        }
        load()
        selectedID = imported.info.uuid
        return imported.info
    }

    /// Creates `folder` if needed, readable only by this user, as are its
    /// files.
    private static func createPrivateFolder(_ folder: URL) throws {
        let manager = FileManager.default
        try manager.createDirectory(
            at: folder,
            withIntermediateDirectories: true,
            attributes: [.posixPermissions: 0o700]
        )
        // It may exist from before.
        try manager.setAttributes(
            [.posixPermissions: 0o700],
            ofItemAtPath: folder.path(percentEncoded: false)
        )
    }

    /// Removes the profile and its private key.
    func remove(_ profile: SavedProfile) throws {
        try secrets.removeProfileKey(uuid: profile.id)
        let folder = Self.directory.appending(path: profile.id, directoryHint: .isDirectory)
        if FileManager.default.fileExists(atPath: folder.path(percentEncoded: false)) {
            try FileManager.default.removeItem(at: folder)
        }
        var settings = loadSettings()
        settings[profile.id] = nil
        saveSettings(settings)
        load()
        if selectedID == profile.id { selectedID = profiles.first?.id }
    }

    /// The profile `id` and its private key, to sign with.
    func signingProfile(id: String?) throws -> SigningProfile? {
        guard let profile = profiles.first(where: { $0.id == id }) else { return nil }
        guard let key = try secrets.profileKey(uuid: profile.id) else {
            throw Failure.missingKey
        }
        return SigningProfile(profile: profile.data, privateKey: key)
    }

    enum Failure: Error, LocalizedError {
        /// A profile with the same UUID is already imported.
        case exists
        /// The Keychain no longer has the private key of the profile.
        case missingKey

        var errorDescription: String? {
            switch self {
            case .exists:
                String(localized: "This provisioning profile already exists.")
            case .missingKey:
                String(localized: "The private key of this provisioning profile is missing. Remove the profile, then import it again.")
            }
        }
    }
}

extension Logger {
    static let profiles = Logger(
        subsystem: "fr.harrycow.Sideroad",
        category: "profiles"
    )
}
