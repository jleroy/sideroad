import AppKit
import Observation

/// Signing options of an opened app, and the signing in progress.
@MainActor
@Observable
final class SigningSession {
    enum Phase: Equatable {
        case idle
        /// `transfer` is set while sending the app to the device.
        case working(InstallStep, fraction: Double, transfer: Transfer?)
        /// Installed on the device with this name.
        case installed(deviceName: String)
        /// Signed and saved as an `.ipa` file.
        case exported(URL)
    }

    let opened: OpenedPackage
    var options: SigningOptions
    /// Team chosen in the Team menu for this app, which replaces the default
    /// team.
    var team: TeamChoice?
    /// UUID of the provisioning profile chosen in the Profile menu.
    var profileID: String?
    /// What signing with the chosen profile changes in the entitlements of
    /// the app, once read.
    private(set) var profileChanges: ProfileChanges?
    private var profileChangesID: String?
    private var isReadingProfileChanges = false

    /// Whether the changes of the profile `id` are read, so that they are
    /// shown before the app is signed.
    func hasReadProfileChanges(of id: String?) -> Bool {
        profileChangesID == id && !isReadingProfileChanges
    }
    private(set) var phase = Phase.idle
    /// Entitlements in the chosen entitlements file.
    private(set) var entitlementKeys: [String] = []
    var presentedError: PresentedError?
    /// The user cancelled the installation, which stops at the next step.
    private(set) var isCancelling = false

    private var cancellation: InstallCancellation?

    /// A Mac app that installing on this Mac would replace, until the user
    /// decides.
    struct MacAppReplacement: Equatable {
        /// Such as "/Applications/MyApp.app".
        let path: String
        let device: DeviceInfo

        var fileName: String { URL(filePath: path).lastPathComponent }
    }

    var macAppToReplace: MacAppReplacement?

    init(opened: OpenedPackage) {
        self.opened = opened
        var options = opened.package.defaultOptions()
        options.mode = .preferred
        self.options = options
        if let path = options.entitlementsPath {
            entitlementKeys = (try? Self.entitlementKeys(at: URL(filePath: path))) ?? []
        }
    }

    // MARK: Entitlements

    /// Uses the entitlements file, if it is a valid one.
    func chooseEntitlements(at url: URL) {
        do {
            entitlementKeys = try Self.entitlementKeys(at: url)
            options.entitlementsPath = url.path(percentEncoded: false)
        } catch {
            presentedError = PresentedError(
                title: String(localized: "“\(url.lastPathComponent)” isn’t a valid entitlements file."),
                message: String(localized: "Choose a property list that contains a dictionary of entitlements.")
            )
        }
    }

    func clearEntitlements() {
        options.entitlementsPath = nil
        entitlementKeys = []
    }

    private static func entitlementKeys(at url: URL) throws -> [String] {
        let data = try Data(contentsOf: url)
        guard let entitlements = try PropertyListSerialization.propertyList(from: data, format: nil)
            as? [String: Any]
        else {
            throw CocoaError(.propertyListReadCorrupt)
        }
        return entitlements.keys.sorted()
    }

    /// Hides the result of the last installation.
    func dismissResult() {
        guard !isWorking else { return }
        phase = .idle
    }

    var isWorking: Bool {
        if case .working = phase { true } else { false }
    }

    /// Whether the installation can still be canceled: not during its last
    /// step.
    var canCancel: Bool {
        guard case .working(let step, _, _) = phase, !isCancelling else { return false }
        return ![.installing, .exporting, .finished].contains(step)
    }

    /// Cancels the installation, and goes back to the options.
    func cancel() {
        guard canCancel, cancellation?.cancel() == true else { return }
        isCancelling = true
    }

    /// Signs the app, then installs it on the device. On this Mac, first asks
    /// whether to replace a Mac app of the same name.
    func install(
        on device: DeviceInfo,
        replacingMacApp: Bool = false,
        accounts: AccountsModel,
        profiles: ProfilesModel
    ) {
        if device.kind == .mac, !replacingMacApp,
           let path = opened.package.macAppInTheWay()
        {
            macAppToReplace = MacAppReplacement(path: path, device: device)
            return
        }
        var options = options
        options.action = .install
        run(
            options,
            accounts: accounts,
            profiles: profiles,
            device: TargetDevice(
                udid: device.udid,
                name: device.name,
                replaceMacApp: replacingMacApp
            ),
            deviceName: device.displayName,
            destination: nil
        )
    }

    /// Installs the app on this Mac, moving the Mac app in the way to the
    /// Trash once the installation can no longer be canceled.
    func replaceMacApp(accounts: AccountsModel, profiles: ProfilesModel) {
        guard let replacement = macAppToReplace else { return }
        macAppToReplace = nil
        install(
            on: replacement.device,
            replacingMacApp: true,
            accounts: accounts,
            profiles: profiles
        )
    }

    /// Asks where to save the app, then signs it and saves it there.
    func export(
        registeringOn device: DeviceInfo?,
        accounts: AccountsModel,
        profiles: ProfilesModel
    ) {
        guard !isWorking else { return }

        let panel = NSSavePanel()
        panel.allowedContentTypes = [.ipa]
        panel.nameFieldStringValue = exportFileName
        panel.canCreateDirectories = true

        Task {
            let response = if let window = NSApp.keyWindow {
                await panel.beginSheetModal(for: window)
            } else {
                await panel.begin()
            }
            guard response == .OK, let destination = panel.url else { return }

            var options = options
            options.action = .export
            run(
                options,
                accounts: accounts,
                profiles: profiles,
                device: device.flatMap { device in
                    device.kind == .mac
                        ? nil
                        : TargetDevice(
                            udid: device.udid,
                            name: device.name,
                            replaceMacApp: false
                        )
                },
                deviceName: nil,
                destination: destination
            )
        }
    }

    /// Default name of the exported file, such as
    /// "com.example.app_1.0.signed.ipa".
    private var exportFileName: String {
        let identifier = options.bundleIdentifier ?? opened.info.bundleIdentifier
        let version = options.version ?? opened.info.version
        let signature = options.mode == .unsigned ? "unsigned" : "signed"
        let base = version.isEmpty ? identifier : "\(identifier)_\(version)"
        return "\(base).\(signature).ipa"
    }

    private func run(
        _ options: SigningOptions,
        accounts: AccountsModel,
        profiles: ProfilesModel,
        device: TargetDevice?,
        deviceName: String?,
        destination: URL?
    ) {
        guard !isWorking else { return }
        phase = .working(.checkingAccount, fraction: 0, transfer: nil)
        isCancelling = false
        let cancellation = InstallCancellation()
        self.cancellation = cancellation

        let (updates, continuation) = AsyncStream<
            (InstallStep, Double, Transfer?)
        >.makeStream()
        let progress = ProgressForwarder(continuation: continuation)
        let package = opened.package

        Task {
            for await (step, fraction, transfer) in updates where isWorking {
                phase = .working(step, fraction: fraction, transfer: transfer)
            }
        }

        let backend = accounts.backend
        let usesAccount = options.mode == .appleAccount
        let signingTeam = usesAccount ? accounts.signingTeam(chosen: team) : nil
        let signingAccount = signingTeam.flatMap { accounts.account(of: $0) }
        let profileID = profileID

        Task {
            defer { continuation.finish() }
            do {
                let result = try await backend.installPackage(
                    package: package,
                    options: options,
                    account: usesAccount ? try accounts.signingContext(chosen: team) : nil,
                    profile: options.mode == .profile ? try profiles.signingProfile(id: profileID) : nil,
                    device: device,
                    progress: progress,
                    cancellation: cancellation
                )
                continuation.finish()
                if let path = result.exportedPath, let destination {
                    try save(URL(filePath: path), to: destination)
                    phase = .exported(destination)
                } else {
                    phase = .installed(deviceName: deviceName ?? "")
                }
            } catch SideroadError.Cancelled {
                phase = .idle
            } catch {
                phase = .idle
                presentedError = PresentedError(
                    title: deviceName.map { String(localized: "The app could not be installed on “\($0)”.") }
                        ?? String(localized: "The app could not be exported."),
                    error: error,
                    account: signingAccount
                )
            }
            if let signingTeam {
                await accounts.reloadLists(of: signingTeam)
            }
        }
    }

    /// Reads what signing with `profile` changes in the entitlements of the
    /// app, unless it is already read.
    func readProfileChanges(of profile: ProfilesModel.SavedProfile?) async {
        guard profile?.id != profileChangesID else { return }
        profileChangesID = profile?.id
        profileChanges = nil
        guard let profile else {
            isReadingProfileChanges = false
            return
        }
        isReadingProfileChanges = true
        let changes = try? await opened.package.profileChanges(profile: profile.data)
        // Another profile may have been chosen meanwhile.
        if profileChangesID == profile.id {
            profileChanges = changes
            isReadingProfileChanges = false
        }
    }

    /// Copies the signed app to where the user chose to save it.
    private func save(_ url: URL, to destination: URL) throws {
        if FileManager.default.fileExists(atPath: destination.path(percentEncoded: false)) {
            try FileManager.default.removeItem(at: destination)
        }
        try FileManager.default.copyItem(at: url, to: destination)
    }
}

/// Progress of the installation, reported by Rust from a background thread.
private final class ProgressForwarder: InstallProgress {
    let continuation: AsyncStream<(InstallStep, Double, Transfer?)>.Continuation

    init(
        continuation: AsyncStream<(InstallStep, Double, Transfer?)>.Continuation
    ) {
        self.continuation = continuation
    }

    func update(step: InstallStep, fraction: Double, transfer: Transfer?) {
        continuation.yield((step, fraction, transfer))
    }
}
