import ArgumentParser
import Foundation

struct InstallCommand: AsyncParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "install",
        abstract: "Sign an app and install it on a device or on this Mac."
    )

    @Argument(help: "The .ipa or .tipa file of the app.")
    var package: String

    @Option(help: "UDID of the device, or of this Mac: see 'sideroad devices'.")
    var device: String

    @OptionGroup var signing: SigningArguments

    @Flag(help: "Move a Mac app of the same name to the Trash without asking.")
    var replace = false

    func validate() throws {
        try signing.validate()
        if signing.method == .unsigned {
            throw ValidationError("The unsigned method only exports the app. Choose another signing method to install it.")
        }
    }

    @MainActor
    func run() async throws {
        let accounts = AccountsModel()
        let profiles = ProfilesModel(secrets: accounts.secrets)
        let target = try await connectedDevice(device)
        if target.kind == .mac, signing.method == .adHoc {
            throw CommandFailure(String(localized: "Macs only open apps signed with an Apple Account."))
        }
        let opened = try await openApp(package)
        var options = try signing.options(for: opened, action: .install)
        options.action = .install
        let replacesMacApp = try target.kind == .mac && confirmReplacement(of: opened)

        let title = String(localized: "The app could not be installed on “\(target.displayName)”.")
        _ = try await runInstallation(
            title: title,
            accounts: accounts,
            account: try await signing.signingAccount(accounts: accounts),
            profile: try signing.signingProfile(profiles: profiles, device: target.udid),
            package: opened,
            options: options,
            device: TargetDevice(udid: target.udid, name: target.name, replaceMacApp: replacesMacApp)
        )
        print("Installed “\(opened.info().name)” on “\(target.displayName)”.")
    }

    /// Whether to replace the Mac app in the way, if any: asks, unless
    /// `--replace`. Fails when the answer is no, or can't be asked.
    private func confirmReplacement(of package: AppPackage) throws -> Bool {
        guard let path = package.macAppInTheWay() else { return false }
        if replace { return true }
        let name = URL(filePath: path).lastPathComponent
        guard isatty(STDIN_FILENO) != 0 else {
            throw CommandFailure("A Mac app named “\(name)” is already in the Applications folder. Add --replace to move it to the Trash and install the app.")
        }
        printError("“\(path)” isn’t an iOS app. It will be moved to the Trash, then the app will be installed.")
        printError("Replace “\(name)”? [y/N] ", terminator: "")
        guard let answer = readLine()?.lowercased(), ["y", "yes"].contains(answer) else {
            throw ExitCode.failure
        }
        return true
    }
}

struct ExportCommand: AsyncParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "export",
        abstract: "Sign an app, or only change it, and save it as an .ipa file."
    )

    @Argument(help: "The .ipa or .tipa file of the app.")
    var package: String

    @Option(name: .shortAndLong, help: "Where to save the app.")
    var output: String

    @Option(help: "UDID of a device to register in the team, so that the app can be installed on it later (apple-account only).")
    var device: String?

    @OptionGroup var signing: SigningArguments

    func validate() throws {
        try signing.validate()
        if signing.method == .unmodified {
            throw ValidationError("The app would be the same as its file. Choose another signing method to export it.")
        }
        if signing.method == .unsigned, !signing.hasChanges {
            throw ValidationError("Without changes, the app would be the same as its file. Change it with --name, --bundle-id, --version, --icon, --force or --tweak.")
        }
        if device != nil, signing.method != .appleAccount {
            throw ValidationError("--device only applies to the apple-account method.")
        }
    }

    @MainActor
    func run() async throws {
        let accounts = AccountsModel()
        let profiles = ProfilesModel(secrets: accounts.secrets)
        // As in the app, this Mac is never registered for an exported app.
        let target = try await device.asyncMap { try await connectedDevice($0) }
            .flatMap { $0.kind == .mac ? nil : $0 }
        let opened = try await openApp(package)
        var options = try signing.options(for: opened, action: .export)
        options.action = .export

        let result = try await runInstallation(
            title: String(localized: "The app could not be exported."),
            accounts: accounts,
            account: try await signing.signingAccount(accounts: accounts),
            profile: try signing.signingProfile(profiles: profiles, device: nil),
            package: opened,
            options: options,
            device: target.map { TargetDevice(udid: $0.udid, name: $0.name, replaceMacApp: false) }
        )
        guard let exported = result.exportedPath else {
            throw CommandFailure(String(localized: "The app could not be exported."))
        }
        let destination = URL(filePath: absolutePath(output))
        do {
            if FileManager.default.fileExists(atPath: destination.path(percentEncoded: false)) {
                try FileManager.default.removeItem(at: destination)
            }
            try FileManager.default.copyItem(at: URL(filePath: exported), to: destination)
        } catch {
            throw CommandFailure(title: String(localized: "The app could not be exported."), error: error)
        }
        print("Exported “\(destination.path(percentEncoded: false))”.")
    }
}

/// How to sign the app, and the changes to make to it: the options of the
/// app's editor.
struct SigningArguments: ParsableArguments {
    enum Method: String, CaseIterable, ExpressibleByArgument {
        case appleAccount = "apple-account"
        case profile
        case adHoc = "ad-hoc"
        case unsigned
        case unmodified

        var mode: SigningMode {
            switch self {
            case .appleAccount: .appleAccount
            case .profile: .profile
            case .adHoc: .adHoc
            case .unsigned: .unsigned
            case .unmodified: .unmodified
            }
        }
    }

    enum Feature: String, CaseIterable, ExpressibleByArgument {
        case fileSharing = "file-sharing"
        case gameMode = "game-mode"
        case proMotion = "pro-motion"
        case liquidGlass = "liquid-glass"
    }

    @Option(help: "How to sign the app.")
    var method: Method = .appleAccount

    @Option(help: "Address of the Apple Account that signs the app (apple-account only): see 'sideroad accounts'.")
    var account: String?

    @Option(help: "ID of the team that signs the app (apple-account only): see 'sideroad teams'.")
    var team: String?

    @Option(help: "ID of the provisioning profile that signs the app (profile only): see 'sideroad profiles'.")
    var profile: String?

    @Option(help: "New name of the app.")
    var name: String?

    @Option(name: .customLong("bundle-id"), help: "New bundle identifier of the app.")
    var bundleIdentifier: String?

    @Option(help: "New version of the app.")
    var version: String?

    @Option(help: "New icon of the app: an image file.")
    var icon: String?

    @Option(name: .customLong("force"), help: "A feature to force. Can be repeated.")
    var features: [Feature] = []

    @Option(name: .customLong("tweak"), help: "A .deb, .dylib, .framework, .bundle or .appex file to inject into the app. Can be repeated.")
    var tweaks: [String] = []

    @Option(help: "An entitlements file whose entitlements are added to those of the app (apple-account only).")
    var entitlements: String?

    @Flag(help: "Register the app extensions too, not only the app (apple-account only). Each one uses an App ID.")
    var registerAppExtensions = false

    func validate() throws {
        if method == .profile {
            guard profile != nil else {
                throw ValidationError("Choose the provisioning profile that signs the app with --profile.")
            }
        } else if profile != nil {
            throw ValidationError("--profile only applies to the profile method.")
        }
        if method == .appleAccount {
            guard account != nil, team != nil else {
                throw ValidationError("Choose the account and the team that sign the app with --account and --team.")
            }
        } else {
            if account != nil || team != nil {
                throw ValidationError("--account and --team only apply to the apple-account method.")
            }
            if entitlements != nil || registerAppExtensions {
                throw ValidationError("--entitlements and --register-app-extensions only apply to the apple-account method.")
            }
        }
        if entitlements != nil, registerAppExtensions {
            throw ValidationError("--entitlements doesn't apply with --register-app-extensions.")
        }
        if method == .unmodified, hasChanges {
            throw ValidationError("The unmodified method installs the app as it is: it can't be changed.")
        }
    }

    /// Whether the app is changed, not only signed.
    var hasChanges: Bool {
        name != nil || bundleIdentifier != nil || version != nil
            || icon != nil || !features.isEmpty || !tweaks.isEmpty
    }

    /// The options of the app, as chosen in the editor of the app.
    func options(for package: AppPackage, action: PackageAction) throws -> SigningOptions {
        if registerAppExtensions, package.info().extensionCount == 0 {
            throw CommandFailure("The app has no app extensions to register.")
        }
        if let entitlements {
            try checkEntitlements(at: absolutePath(entitlements))
        }
        var options = package.defaultOptions()
        options.mode = method.mode
        options.action = action
        options.name = name
        options.bundleIdentifier = bundleIdentifier
        options.version = version
        options.iconPath = icon.map(absolutePath)
        options.entitlementsPath = entitlements.map(absolutePath)
        options.tweaks = tweaks.map(absolutePath)
        options.forceFileSharing = features.contains(.fileSharing)
        options.forceGameMode = features.contains(.gameMode)
        options.forceProMotion = features.contains(.proMotion)
        options.forceLiquidGlass = features.contains(.liquidGlass)
        options.registerAppExtensions = registerAppExtensions
        return options
    }

    /// The account and team chosen, which must have been added in the app.
    @MainActor
    func signingAccount(accounts: AccountsModel) async throws -> SigningAccount? {
        guard method == .appleAccount, let account, let team else { return nil }
        guard var found = accounts.accounts.first(where: { $0.canonicalName == account }) else {
            throw CommandFailure("No account has the address \(account): see 'sideroad accounts'.")
        }
        await accounts.refreshExpiredTeams(of: found)
        found = accounts.accounts.first { $0.id == found.id } ?? found
        guard found.teams.contains(where: { $0.id == team }) else {
            throw CommandFailure("The account \(account) has no team \(team): see 'sideroad teams'.")
        }
        do {
            return try accounts.signingContext(chosen: TeamChoice(accountID: found.id, teamID: team))
        } catch {
            throw CommandFailure(title: "The app could not be signed.", error: error)
        }
    }

    /// The provisioning profile chosen, which must have been imported, and
    /// allow the `device` to install on.
    @MainActor
    func signingProfile(profiles: ProfilesModel, device: String?) throws -> SigningProfile? {
        guard method == .profile, let profile else { return nil }
        guard let found = profiles.profiles.first(where: { $0.id.caseInsensitiveCompare(profile) == .orderedSame }) else {
            throw CommandFailure("No provisioning profile has the ID \(profile): see 'sideroad profiles'.")
        }
        if let device, !profiles.available(for: device).contains(where: { $0.id == found.id }) {
            throw CommandFailure(String(localized: "The provisioning profile doesn’t include this device."))
        }
        do {
            return try profiles.signingProfile(id: found.id)
        } catch {
            throw CommandFailure(title: "The app could not be signed.", error: error)
        }
    }

    /// The editor of the app only takes a dictionary of entitlements.
    private func checkEntitlements(at path: String) throws {
        let name = URL(filePath: path).lastPathComponent
        guard let data = FileManager.default.contents(atPath: path),
              (try? PropertyListSerialization.propertyList(from: data, format: nil)) is [String: Any]
        else {
            throw CommandFailure(
                String(localized: "“\(name)” isn’t a valid entitlements file.") + " "
                    + String(localized: "Choose a property list that contains a dictionary of entitlements.")
            )
        }
    }
}

// MARK: - Running

/// Signs the app, then installs or exports it, showing the progress.
/// Ctrl-C cancels it, as long as it can be.
@MainActor
func runInstallation(
    title: String,
    accounts: AccountsModel,
    account: SigningAccount?,
    profile: SigningProfile?,
    package: AppPackage,
    options: SigningOptions,
    device: TargetDevice?
) async throws -> InstallResult {
    let cancellation = InstallCancellation()
    signal(SIGINT, SIG_IGN)
    let interruption = DispatchSource.makeSignalSource(signal: SIGINT, queue: .main)
    interruption.setEventHandler {
        if !cancellation.cancel() {
            let step: InstallStep = options.action == .export ? .exporting : .installing
            printError("\n" + String(localized: step.cannotCancel ?? ""))
        }
    }
    interruption.resume()
    defer { interruption.cancel() }

    let progress = ProgressPrinter()
    defer { progress.finish() }
    do {
        return try await accounts.backend.installPackage(
            package: package,
            options: options,
            account: account,
            profile: profile,
            device: device,
            progress: progress,
            cancellation: cancellation
        )
    } catch SideroadError.Cancelled {
        progress.finish()
        printError("Canceled.")
        throw ExitCode(130)
    } catch {
        progress.finish()
        throw CommandFailure(title: title, error: error)
    }
}

/// Shows the steps on one line of the standard error, replaced at each step
/// in a terminal.
private final class ProgressPrinter: InstallProgress, @unchecked Sendable {
    private let lock = NSLock()
    private let isTerminal = isatty(STDERR_FILENO) != 0
    private var lastLine = ""
    private var isShowing = false

    func update(step: InstallStep, fraction: Double, transfer: Transfer?) {
        guard step != .finished else { return }
        let line = transfer?.title ?? String(localized: step.title)
        lock.withLock {
            guard line != lastLine else { return }
            lastLine = line
            if isTerminal {
                FileHandle.standardError.write(Data("\r\u{1B}[K\(line)".utf8))
                isShowing = true
            } else if transfer == nil {
                FileHandle.standardError.write(Data("\(line)\n".utf8))
            }
        }
    }

    /// Clears the line of the last step.
    func finish() {
        lock.withLock {
            if isShowing {
                FileHandle.standardError.write(Data("\r\u{1B}[K".utf8))
                isShowing = false
            }
        }
    }
}

// MARK: - Helpers

/// The connected device with this UDID, which can be this Mac.
func connectedDevice(_ udid: String) async throws -> DeviceInfo {
    let devices: [DeviceInfo]
    do {
        devices = try await connectedDevices(macName: DeviceInfo.computerName ?? "")
    } catch {
        throw CommandFailure(title: "The devices could not be listed.", error: error)
    }
    guard let device = devices.first(where: { $0.udid.caseInsensitiveCompare(udid) == .orderedSame })
    else {
        throw CommandFailure("No connected device has the UDID \(udid): see 'sideroad devices'.")
    }
    return device
}

func openApp(_ path: String) async throws -> AppPackage {
    let path = absolutePath(path)
    guard FileManager.default.fileExists(atPath: path) else {
        throw CommandFailure("No file at “\(path)”.")
    }
    do {
        return try await openPackage(path: path)
    } catch {
        throw CommandFailure(
            title: String(localized: "The app could not be opened."),
            error: error
        )
    }
}

/// Paths are relative to the current directory, as in any command.
func absolutePath(_ path: String) -> String {
    URL(filePath: path).absoluteURL.standardizedFileURL.path(percentEncoded: false)
}

func printError(_ message: String, terminator: String = "\n") {
    FileHandle.standardError.write(Data((message + terminator).utf8))
}

private extension Optional {
    func asyncMap<T>(_ transform: (Wrapped) async throws -> T) async rethrows -> T? {
        guard let self else { return nil }
        return try await transform(self)
    }
}
