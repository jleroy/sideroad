import ArgumentParser
import Foundation

struct ProfilesCommand: AsyncParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "profiles",
        abstract: "Manage the third-party provisioning profiles used to sign apps.",
        subcommands: [
            ListProfilesCommand.self,
            ImportProfileCommand.self,
            RenameProfileCommand.self,
            RemoveProfileCommand.self,
        ],
        defaultSubcommand: ListProfilesCommand.self
    )
}

struct ListProfilesCommand: AsyncParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "list",
        abstract: "List the provisioning profiles imported in Sideroad."
    )

    @MainActor
    func run() async throws {
        let profiles = ProfilesModel(secrets: AccountsModel().secrets)
        printProfiles(profiles.profiles)
    }
}

struct ImportProfileCommand: AsyncParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "import",
        abstract: "Import a provisioning profile and its private key."
    )

    @Argument(help: "The provisioning profile: a .mobileprovision file.")
    var profile: String

    @Argument(help: "The certificate of the profile with its private key: a .p12 file.")
    var p12Bundle: String

    @Flag(help: "Read the certificate password from the standard input.")
    var passwordStdin = false

    @MainActor
    func run() async throws {
        let profiles = ProfilesModel(secrets: AccountsModel().secrets)
        let profileURL = URL(filePath: absolutePath(profile))
        let pkcs12URL = URL(filePath: absolutePath(p12Bundle))
        for path in [profileURL, pkcs12URL].map({ $0.path(percentEncoded: false) })
        where !FileManager.default.fileExists(atPath: path) {
            throw CommandFailure("No file at “\(path)”.")
        }
        var password = passwordStdin ? readLine() ?? "" : ""
        let title = String(localized: "The provisioning profile could not be imported.")
        let info: ProfileInfo
        do {
            info = try await profiles.add(profile: profileURL, pkcs12: pkcs12URL, password: password)
        } catch SideroadError.CertificatePasswordRequired where !passwordStdin {
            guard isatty(STDIN_FILENO) != 0 else {
                throw CommandFailure("The certificate needs a password. Use --password-stdin to give it.")
            }
            password = readPassword(prompt: "Certificate password: ")
            do {
                info = try await profiles.add(profile: profileURL, pkcs12: pkcs12URL, password: password)
            } catch {
                throw CommandFailure(title: title, error: error)
            }
        } catch {
            throw CommandFailure(title: title, error: error)
        }
        printProfiles(profiles.profiles.filter { $0.id == info.uuid })
    }

    /// Reads a password in the terminal, without showing it.
    private func readPassword(prompt: String) -> String {
        var buffer = [CChar](repeating: 0, count: 1024)
        guard let line = readpassphrase(prompt, &buffer, buffer.count, RPP_ECHO_OFF) else {
            return ""
        }
        defer { buffer.withUnsafeMutableBufferPointer { _ = memset_s($0.baseAddress, $0.count, 0, $0.count) } }
        return String(cString: line)
    }
}

struct RenameProfileCommand: AsyncParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "rename",
        abstract: "Rename a provisioning profile in Sideroad."
    )

    @Argument(help: "ID of the provisioning profile: see 'sideroad profiles'.")
    var id: String

    @Argument(help: "The new name of the profile.")
    var name: String?

    @Flag(help: "Restore the original name of the profile.")
    var reset = false

    func validate() throws {
        if reset, name != nil {
            throw ValidationError("Give either a new name or --reset, not both.")
        }
        if !reset, name?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ?? true {
            throw ValidationError("Give the new name of the profile, or --reset.")
        }
    }

    @MainActor
    func run() async throws {
        let profiles = ProfilesModel(secrets: AccountsModel().secrets)
        let profile = try findProfile(id, in: profiles)
        profiles.rename(profile.id, to: reset ? nil : name)
        printProfiles(profiles.profiles.filter { $0.id == profile.id })
    }
}

struct RemoveProfileCommand: AsyncParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "remove",
        abstract: "Remove a provisioning profile."
    )

    @Argument(help: "ID of the provisioning profile: see 'sideroad profiles'.")
    var id: String

    @MainActor
    func run() async throws {
        let profiles = ProfilesModel(secrets: AccountsModel().secrets)
        let profile = try findProfile(id, in: profiles)
        do {
            try profiles.remove(profile)
        } catch {
            throw CommandFailure(
                title: String(localized: "The provisioning profile could not be removed."),
                error: error
            )
        }
        print("Removed “\(profile.name)”.")
    }
}

@MainActor
private func findProfile(_ id: String, in profiles: ProfilesModel) throws -> ProfilesModel.SavedProfile {
    guard let profile = profiles.profiles.first(where: { $0.id.caseInsensitiveCompare(id) == .orderedSame }) else {
        throw CommandFailure("No provisioning profile has the ID \(id): see 'sideroad profiles'.")
    }
    return profile
}

@MainActor
private func printProfiles(_ profiles: [ProfilesModel.SavedProfile]) {
    printTable(
        ["ID", "Name", "Team", "Expires", "Devices"],
        profiles.map { profile in
            let info = profile.info
            return [
                info.uuid,
                profile.name,
                "\(info.teamName) (\(info.teamId))",
                info.expiration?.formatted(date: .abbreviated, time: .omitted) ?? "",
                info.allDevices ? "all" : String(info.devices.count),
            ]
        }
    )
}
