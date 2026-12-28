import SwiftUI
import UniformTypeIdentifiers

/// Signing options of the opened app, with the buttons to install or export
/// it and their progress.
struct PackageEditor: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openSettings) private var openSettings
    @Environment(AccountsModel.self) private var accounts
    @Environment(ProfilesModel.self) private var profiles
    @Bindable var session: SigningSession

    var body: some View {
        VStack(spacing: 0) {
            SigningForm(session: session)
                .disabled(session.isWorking)
            Divider()
            StatusBar(session: session)
                .padding(.horizontal, 20)
                .padding(.vertical, 14)
        }
        .dropDestination(for: URL.self) { urls, _ in
            guard !session.isWorking, let url = urls.first(where: \.isAppPackage) else { return false }
            model.open(url)
            return true
        }
        .confirmationDialog(
            session.macAppToReplace.map {
                String(localized: "Replace “\($0.fileName)”?")
            } ?? "",
            isPresented: Binding(
                get: { session.macAppToReplace != nil },
                set: { if !$0 { session.macAppToReplace = nil } }
            ),
            presenting: session.macAppToReplace
        ) { _ in
            Button("Replace", role: .destructive) {
                session.replaceMacApp(accounts: accounts, profiles: profiles)
            }
            Button("Cancel", role: .cancel) {}
        } message: { replacement in
            Text("“\(replacement.path)” isn’t an iOS app. It will be moved to the Trash, then the app will be installed.")
        }
        .alert(
            session.presentedError?.title ?? "",
            isPresented: Binding(
                get: { session.presentedError != nil },
                set: { if !$0 { session.presentedError = nil } }
            ),
            presenting: session.presentedError
        ) { error in
            if error.needsAccount {
                Button("Open Settings…") {
                    openSettings()
                }
                Button("Cancel", role: .cancel) {}
            } else if let email = error.signInAgainEmail {
                Button("Sign In Again…") {
                    accounts.signInAgain(email)
                    openSettings()
                }
                Button("Cancel", role: .cancel) {}
            } else if error.showsAppIDs {
                Button("OK") {}
                    .keyboardShortcut(.defaultAction)
                Button("Show App IDs…") {
                    accounts.showSigningTeamList(.appIDs, chosen: session.team)
                    openSettings()
                }
            } else if error.showsCertificates {
                Button("OK") {}
                    .keyboardShortcut(.defaultAction)
                Button("Show Certificates…") {
                    accounts.showSigningTeamList(.certificates, chosen: session.team)
                    openSettings()
                }
            } else {
                Button("OK") {}
            }
        } message: { error in
            Text(error.message)
        }
    }
}

/// Result or progress of the last installation, and the buttons to start one.
private struct StatusBar: View {
    @Environment(AppModel.self) private var model
    @Environment(AccountsModel.self) private var accounts
    @Environment(ProfilesModel.self) private var profiles
    let session: SigningSession

    var body: some View {
        HStack(spacing: 12) {
            switch session.phase {
            case .idle:
                Spacer()
            case .working(let step, let fraction, let transfer):
                ProgressView(value: fraction) {
                    if session.isCancelling {
                        Text("Canceling…")
                    } else if let transfer {
                        Text(transfer.title)
                    } else {
                        Text(step.title)
                    }
                }
                Button("Cancel") {
                    session.cancel()
                }
                .keyboardShortcut(.cancelAction)
                .disabled(!session.canCancel)
                .help(step.cannotCancel.map { Text($0) } ?? Text(verbatim: ""))
            case .installed(let deviceName):
                ResultLabel("Installed on “\(deviceName)”", dismiss: session.dismissResult)
                Spacer()
            case .exported(let url):
                ResultLabel("Exported “\(url.lastPathComponent)”", dismiss: session.dismissResult) {
                    Button("Show in Finder", systemImage: "magnifyingglass.circle.fill") {
                        NSWorkspace.shared.activateFileViewerSelecting([url])
                    }
                    .help("Show in Finder")
                }
                .help(url.path(percentEncoded: false))
                Spacer()
            }

            if !session.isWorking {
                Button("Export…") {
                    session.export(
                        registeringOn: model.selectedDevice,
                        accounts: accounts,
                        profiles: profiles
                    )
                }
                .keyboardShortcut(exportsOnly ? .defaultAction : nil)
                // Unmodified, or unsigned without changes, the app would be
                // the same as the opened file.
                .disabled(session.options.mode == .unmodified || (exportsOnly && !hasChanges) || needsTeam || needsProfile || waitsForProfileChanges)
                .help(exportHelp)
                Button("Install") {
                    if let device = model.selectedDevice {
                        session.install(on: device, accounts: accounts, profiles: profiles)
                    }
                }
                .keyboardShortcut(exportsOnly ? nil : .defaultAction)
                .disabled(model.selectedDevice == nil || exportsOnly || isAdHocOnMac || needsTeam || needsProfile || waitsForProfileChanges)
                .help(installHelp)
            }
        }
        .frame(minHeight: 28)
    }
}

/// Result of the last installation, on one line, with buttons after it.
private struct ResultLabel<Actions: View>: View {
    let title: LocalizedStringKey
    let dismiss: () -> Void
    @ViewBuilder let actions: Actions

    init(_ title: LocalizedStringKey, dismiss: @escaping () -> Void, @ViewBuilder actions: () -> Actions = { EmptyView() }) {
        self.title = title
        self.dismiss = dismiss
        self.actions = actions()
    }

    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: "checkmark.circle.fill")
                .symbolRenderingMode(.multicolor)
            // Translations can be longer: shorten the file name in the middle.
            Text(title)
                .lineLimit(1)
                .truncationMode(.middle)
            Group {
                actions
                Button("Hide", systemImage: "xmark.circle.fill", action: dismiss)
                    .help("Hide this message")
            }
            .labelStyle(.iconOnly)
            .buttonStyle(.borderless)
            .foregroundStyle(.secondary)
        }
    }
}

private extension StatusBar {
    /// An unsigned app can't be installed.
    var exportsOnly: Bool {
        session.options.mode == .unsigned
    }

    /// Whether the user changed the app, not only how it is signed.
    var hasChanges: Bool {
        let options = session.options
        let texts = [options.name, options.bundleIdentifier, options.version, options.iconPath]
        return texts.contains { !($0?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ?? true) }
            || options.forceFileSharing || options.forceGameMode
            || options.forceProMotion || options.forceLiquidGlass
            || !options.tweaks.isEmpty
    }

    /// Macs only open the iOS apps whose signature goes back to Apple.
    var isAdHocOnMac: Bool {
        session.options.mode == .adHoc && model.selectedDevice?.kind == .mac
    }

    /// Signing with an Apple Account needs a team, chosen among several.
    var needsTeam: Bool {
        session.options.mode == .appleAccount
            && accounts.needsTeamChoice(chosen: session.team)
    }

    /// Signing with a profile needs one that allows the selected device.
    var needsProfile: Bool {
        session.options.mode == .profile
            && !profiles.available(for: model.selectedDevice?.udid).contains { $0.id == session.profileID }
    }

    /// The changes of the profile, such as the entitlements it removes, are
    /// shown before the app is signed with it.
    var waitsForProfileChanges: Bool {
        session.options.mode == .profile
            && !session.hasReadProfileChanges(of: session.profileID)
    }

    var installHelp: String {
        if exportsOnly {
            return String(localized: "An unsigned app can’t be installed. Choose another signing method to install it.")
        }
        if needsTeam {
            return String(localized: "Choose a team to sign the app")
        }
        if needsProfile {
            return String(localized: "Choose a provisioning profile to sign the app")
        }
        if isAdHocOnMac {
            return String(localized: "Macs only open apps signed with an Apple Account.")
        }
        return model.selectedDevice.map {
            if session.options.mode == .unmodified {
                return String(localized: "Install the app on “\($0.displayName)” without changing it")
            }
            return String(localized: "Sign the app and install it on “\($0.displayName)”")
        } ?? ""
    }

    var exportHelp: String {
        if session.options.mode == .unmodified {
            return String(localized: "The app would be the same as its file. Choose another signing method to export it.")
        }
        if exportsOnly {
            return hasChanges
                ? String(localized: "Apply the changes and save the app as an .ipa file, without signing it")
                : String(localized: "Change the app to export it.")
        }
        if needsTeam {
            return String(localized: "Choose a team to sign the app")
        }
        if needsProfile {
            return String(localized: "Choose a provisioning profile to sign the app")
        }
        return String(localized: "Sign the app and save it as an .ipa file")
    }
}

// MARK: - Options

private struct SigningForm: View {
    @Environment(AppModel.self) private var model
    @Bindable var session: SigningSession
    /// What the open panel chooses; kept after it closes, for its result.
    @State private var importTarget = ImportTarget.entitlements
    @State private var isImporterPresented = false
    @State private var isEditingInfo = false
    @State private var isEditingFeatures = false

    var body: some View {
        Form {
            Section {
                // The app is installed as it is without signing: show it
                // unchanged, but keep the changes for the other modes.
                PackageHeader(
                    opened: session.opened,
                    options: session.options.mode == .unmodified ? nil : session.options,
                    canEdit: session.options.mode != .unmodified,
                    edit: { isEditingInfo = true },
                    close: { model.closePackage() }
                )
            }

            Section {
                Picker(selection: $session.options.mode) {
                    SigningModeChoices()
                } label: {
                    Text("Method")
                    Text(session.options.mode.explanation)
                }
                if session.options.mode == .appleAccount {
                    TeamPicker(session: session)
                    let extensionCount = Int(session.opened.info.extensionCount)
                    if extensionCount > 0 {
                        Toggle(isOn: $session.options.registerAppExtensions) {
                            Text("Register app extensions")
                            Text(extensionsExplanation(count: extensionCount))
                        }
                    }
                    if !session.options.registerAppExtensions {
                        FileRow(
                            "Entitlements",
                            description: "Add the entitlements of an entitlements file (.entitlements) to those of the app. Signing fails if your team doesn’t allow one of these entitlements.",
                            path: session.options.entitlementsPath,
                            choose: { choose(.entitlements) },
                            clear: { session.clearEntitlements() }
                        )
                        if !session.entitlementKeys.isEmpty {
                            VStack(alignment: .leading, spacing: 4) {
                                ForEach(session.entitlementKeys, id: \.self) { key in
                                    Text(key)
                                }
                            }
                            .font(.callout.monospaced())
                            .foregroundStyle(.secondary)
                            .textSelection(.enabled)
                        }
                    }
                }
                if session.options.mode == .profile {
                    ProfilePicker(session: session)
                    if let changes = session.profileChanges,
                       let device = model.selectedDevice {
                        ProfileWarnings(changes: changes, deviceName: device.name)
                    }
                }
            } header: {
                Text("Signing")
            }

            // The app is installed as it is without signing: nothing can change.
            if session.options.mode != .unmodified {
                modifications
            }
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
        .animation(.default, value: session.options.mode)
        .animation(.default, value: session.options.registerAppExtensions)
        .animation(.default, value: session.entitlementKeys)
        .animation(.default, value: session.profileChanges)
        .sheet(isPresented: $isEditingInfo) {
            AppInfoSheet(session: session)
        }
        .sheet(isPresented: $isEditingFeatures) {
            FeaturesSheet(session: session)
        }
        .fileImporter(
            isPresented: $isImporterPresented,
            allowedContentTypes: importTarget.contentTypes,
            allowsMultipleSelection: importTarget == .tweaks
        ) { result in
            guard case .success(let urls) = result else { return }
            let paths = urls.map { $0.path(percentEncoded: false) }
            switch importTarget {
            case .entitlements:
                if let url = urls.first {
                    session.chooseEntitlements(at: url)
                }
            case .tweaks:
                session.options.tweaks += paths.filter { !session.options.tweaks.contains($0) }
            }
        }
    }

    /// Changes made to the app before signing it.
    private var modifications: some View {
        Section {
            LabeledContent("Forced features") {
                HStack {
                    Text(forcedFeaturesSummary)
                        .lineLimit(1)
                        .truncationMode(.tail)
                        .help(forcedFeaturesSummary)
                    Button("Edit…") {
                        isEditingFeatures = true
                    }
                }
            }
            LabeledContent {
                Button("Add…") {
                    choose(.tweaks)
                }
            } label: {
                Text("Tweaks")
                Text("Tweaks are .deb, .dylib, .framework, .bundle or .appex files injected into the app.")
            }
            ForEach(session.options.tweaks, id: \.self) { path in
                HStack {
                    Label(URL(filePath: path).lastPathComponent, systemImage: "puzzlepiece.extension")
                    Spacer()
                    Button("Remove", systemImage: "minus.circle.fill") {
                        session.options.tweaks.removeAll { $0 == path }
                    }
                    .labelStyle(.iconOnly)
                    .buttonStyle(.borderless)
                    .foregroundStyle(.secondary)
                }
            }
        } header: {
            Text("Advanced")
        }
    }

    /// Forced features, such as "File sharing, ProMotion".
    private var forcedFeaturesSummary: String {
        let titles = ForcedFeature.allCases
            .filter { session.options[keyPath: $0.keyPath] }
            .map { String(localized: $0.title) }
        return titles.isEmpty ? String(localized: "None (Features)", defaultValue: "None", comment: "No forced feature.") : titles.formatted(.list(type: .and, width: .narrow))
    }

    /// What registering the app extensions does, and how many App IDs the
    /// app then uses.
    private func extensionsExplanation(count: Int) -> String {
        if count == 1 {
            return String(localized: "This app has an extension, such as a widget or a share extension. Registering it lets it work, but uses 2 App IDs instead of 1.")
        }
        return String(localized: "This app has \(count) extensions, such as widgets or share extensions. Registering them lets them work, but uses \(count + 1) App IDs instead of 1.")
    }

    private func choose(_ target: ImportTarget) {
        importTarget = target
        isImporterPresented = true
    }
}

/// Files chosen with the open panel.
private enum ImportTarget {
    case entitlements
    case tweaks

    var contentTypes: [UTType] {
        switch self {
        case .entitlements:
            [.propertyList, .xml] + [UTType(filenameExtension: "entitlements")].compactMap(\.self)
        case .tweaks:
            [.framework, .bundle, .applicationExtension]
                + ["deb", "dylib"].compactMap { UTType(filenameExtension: $0) }
        }
    }
}

/// An optional file, with buttons to choose and clear it.
private struct FileRow: View {
    let title: LocalizedStringKey
    let description: LocalizedStringKey?
    let path: String?
    let choose: () -> Void
    let clear: () -> Void

    init(
        _ title: LocalizedStringKey,
        description: LocalizedStringKey? = nil,
        path: String?,
        choose: @escaping () -> Void,
        clear: @escaping () -> Void
    ) {
        self.title = title
        self.description = description
        self.path = path
        self.choose = choose
        self.clear = clear
    }

    var body: some View {
        LabeledContent {
            HStack {
                if let path {
                    Text(URL(filePath: path).lastPathComponent)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .help(path)
                    Button("Clear", systemImage: "xmark.circle.fill", action: clear)
                        .labelStyle(.iconOnly)
                        .buttonStyle(.borderless)
                        .foregroundStyle(.secondary)
                } else {
                    Text("None")
                        .foregroundStyle(.secondary)
                }
                Button("Choose…", action: choose)
            }
        } label: {
            Text(title)
            if let description {
                Text(description)
            }
        }
    }
}

/// The signing methods, as the items of a picker.
struct SigningModeChoices: View {
    var body: some View {
        Text("Apple Account").tag(SigningMode.appleAccount)
        Text("Provisioning Profile").tag(SigningMode.profile)
        Text("Ad Hoc").tag(SigningMode.adHoc)
        Divider()
        Text("Don’t Sign").tag(SigningMode.unsigned)
        Divider()
        Text("Don’t Modify").tag(SigningMode.unmodified)
    }
}

private extension SigningMode {
    var explanation: LocalizedStringKey {
        switch self {
        case .appleAccount:
            "Sign with the development certificate of your Apple Account. Apps signed with a free account expire after 7 days."
        case .profile:
            "Sign with a provisioning profile (certificate), imported in the settings. The app can only be installed on the devices allowed by the profile."
        case .adHoc:
            "Sign without a certificate, for jailbroken devices."
        case .unsigned:
            "Apply changes without signing the app, to sign it later with another tool."
        case .unmodified:
            "Install the app as it is, without changing or signing it again."
        }
    }
}

// MARK: - Team

/// Team of an Apple Account used to sign apps, like the Team menu of Xcode.
private struct TeamPicker: View {
    @Environment(AccountsModel.self) private var accounts
    @Environment(\.openSettings) private var openSettings
    let session: SigningSession

    private enum Choice: Hashable {
        case team(accountID: String, id: String)
        case addAccount
    }

    var body: some View {
        Picker(selection: selection) {
            if accounts.accounts.isEmpty {
                Text(String(localized: "None (Team)", defaultValue: "None", comment: "No team to sign with.")).tag(Choice?.none)
            } else if accounts.needsTeamChoice(chosen: session.team) {
                Text("Choose a Team").tag(Choice?.none)
            }
            ForEach(accounts.accounts) { account in
                Section(account.canonicalName) {
                    ForEach(account.teams, id: \.id) { team in
                        Text("\(team.name) (\(team.id))")
                            .tag(Choice?.some(.team(accountID: account.id, id: team.id)))
                    }
                }
            }
            Divider()
            Text("Add an Account…").tag(Choice?.some(.addAccount))
        } label: {
            Text("Team")
            if accounts.accounts.isEmpty {
                Text("Add an Apple Account to sign apps.")
            }
        }
        .onChange(of: accounts.teamChosenAtSignIn) {
            if let team = accounts.teamChosenAtSignIn {
                session.team = team
                accounts.teamChosenAtSignIn = nil
            }
        }
    }

    private var selection: Binding<Choice?> {
        Binding {
            accounts.signingTeam(chosen: session.team).map {
                .team(accountID: $0.accountID, id: $0.teamID)
            }
        } set: { choice in
            switch choice {
            case .team(let accountID, let id):
                session.team = TeamChoice(accountID: accountID, teamID: id)
            case .addAccount:
                openSettings()
                accounts.signInChoosesTeam = true
                accounts.isSigningIn = true
            case nil:
                break
            }
        }
    }
}

// MARK: - Profile

/// Imported provisioning profile used to sign apps: those that allow the
/// selected device.
private struct ProfilePicker: View {
    @Environment(AppModel.self) private var model
    @Environment(ProfilesModel.self) private var profiles
    @Environment(\.openSettings) private var openSettings
    @Bindable var session: SigningSession

    private enum Choice: Hashable {
        case profile(String)
        case importProfile
    }

    private var available: [ProfilesModel.SavedProfile] {
        profiles.available(for: model.selectedDevice?.udid)
    }

    var body: some View {
        Picker(selection: selection) {
            if available.isEmpty {
                Text(String(localized: "None (Profile)", defaultValue: "None", comment: "No provisioning profile to sign with.")).tag(Choice?.none)
            } else if !available.contains(where: { $0.id == session.profileID }) {
                Text("Choose a Profile").tag(Choice?.none)
            }
            ForEach(available) { profile in
                Text("\(profile.name) (\(profile.info.teamId))")
                    .tag(Choice?.some(.profile(profile.id)))
            }
            Divider()
            Text("Import a Profile…").tag(Choice?.some(.importProfile))
        } label: {
            Text("Profile")
            if available.isEmpty {
                Text("Import a provisioning profile that allows this device to sign apps.")
            }
        }
        // The user chooses the profile: none is chosen for them, and one
        // that doesn't allow the device is no longer chosen.
        .onChange(of: available.map(\.id), initial: true) {
            if !available.contains(where: { $0.id == session.profileID }) {
                session.profileID = nil
            }
        }
        .task(id: session.profileID) {
            await session.readProfileChanges(of: profiles.profiles.first { $0.id == session.profileID })
        }
    }

    private var selection: Binding<Choice?> {
        Binding {
            session.profileID.map { .profile($0) }
        } set: { choice in
            switch choice {
            case .profile(let id):
                session.profileID = id
            case .importProfile:
                openSettings()
                profiles.isImporting = true
            case nil:
                break
            }
        }
    }
}

/// What signing with the profile changes in the app.
private struct ProfileWarnings: View {
    let changes: ProfileChanges
    /// Name of the device the app is installed on.
    let deviceName: String

    /// The page of Apple's documentation on the entitlement `key`. Apple
    /// doesn't document every entitlement: some of these pages don't exist.
    private static func documentation(of key: String) -> URL? {
        URL(string: "https://developer.apple.com/documentation/bundleresources/entitlements/")?
            .appending(path: key)
    }

    var body: some View {
        if changes.replacesAppGroups {
            Label("The app groups of the app are replaced by those of the provisioning profile: their data will be shared with the other apps signed with this certificate installed on “\(deviceName)”.", systemImage: "exclamationmark.triangle")
        }
        if !changes.removedEntitlements.isEmpty {
            Label {
                VStack(alignment: .leading, spacing: 4) {
                    Text("The provisioning profile doesn’t allow these entitlements, they will be removed:")
                    ForEach(changes.removedEntitlements, id: \.self) { key in
                        HStack(spacing: 4) {
                            Text(verbatim: "• \(key)")
                                .font(.callout.monospaced())
                                .foregroundStyle(.secondary)
                                .textSelection(.enabled)
                            if let url = Self.documentation(of: key) {
                                Link(destination: url) {
                                    Label("Show Apple’s documentation for this entitlement", systemImage: "questionmark.circle")
                                        .labelStyle(.iconOnly)
                                }
                                .help("Show Apple’s documentation for this entitlement")
                            }
                        }
                    }
                }
            } icon: {
                Image(systemName: "exclamationmark.triangle")
            }
        }
    }
}

// MARK: - Header

/// Icon, name, version and identifier of the app, as they will be installed.
struct PackageHeader: View {
    let opened: OpenedPackage
    /// Options whose name, identifier, version and icon replace the ones of
    /// the app.
    var options: SigningOptions?
    /// Whether the app can be modified with `edit`.
    var canEdit = true
    /// Opens the editor of the name, identifier, version and icon.
    var edit: (() -> Void)?
    /// Closes the app.
    var close: (() -> Void)?

    private var icon: NSImage? {
        options?.iconPath.flatMap { NSImage(contentsOfFile: $0) } ?? opened.icon
    }

    private var name: String { options?.name ?? opened.info.name }
    private var bundleIdentifier: String { options?.bundleIdentifier ?? opened.info.bundleIdentifier }
    private var version: String { options?.version ?? opened.info.version }

    var body: some View {
        HStack(spacing: 14) {
            Group {
                if let icon {
                    Image(nsImage: icon)
                        .resizable()
                } else {
                    Image(systemName: "app.dashed")
                        .resizable()
                        .foregroundStyle(.secondary)
                }
            }
            .frame(width: 64, height: 64)
            .clipShape(.rect(cornerRadius: 14))

            VStack(alignment: .leading, spacing: 2) {
                Text(name)
                    .font(.title2)
                    .fontWeight(.semibold)
                Text(bundleIdentifier)
                    .foregroundStyle(.secondary)
                    .textSelection(.enabled)
                if !version.isEmpty {
                    Text("Version \(version)")
                        .foregroundStyle(.secondary)
                }
            }
            Spacer()
            if let edit {
                Button("Edit…", action: edit)
                    .disabled(!canEdit)
                    .help(canEdit
                        ? "Change the name, identifier, version and icon of the app"
                        : "Apps installed without signing can’t be modified.")
            }
            if let close {
                Button("Close", systemImage: "xmark.circle.fill", action: close)
                    .labelStyle(.iconOnly)
                    .buttonStyle(.borderless)
                    .font(.title2)
                    .foregroundStyle(.secondary)
                    .help("Close this app")
            }
        }
    }
}

private extension URL {
    /// Whether the file can be used as an app icon.
    var isIconImage: Bool {
        guard let type = UTType(filenameExtension: pathExtension) else { return false }
        return type.conforms(to: .png) || type.conforms(to: .jpeg)
    }
}

// MARK: - App information

/// Name, identifier, version and icon of the app, applied with Done.
/// Feature turned on in the app’s metadata, even if the app doesn’t support it.
private enum ForcedFeature: CaseIterable, Identifiable {
    case fileSharing
    case gameMode
    case proMotion
    case liquidGlass

    var id: Self { self }

    var keyPath: WritableKeyPath<SigningOptions, Bool> {
        switch self {
        case .fileSharing: \.forceFileSharing
        case .gameMode: \.forceGameMode
        case .proMotion: \.forceProMotion
        case .liquidGlass: \.forceLiquidGlass
        }
    }

    var title: LocalizedStringResource {
        switch self {
        case .fileSharing: "File sharing"
        case .gameMode: "Game Mode"
        case .proMotion: "ProMotion"
        case .liquidGlass: "Liquid Glass"
        }
    }

    var explanation: LocalizedStringResource {
        switch self {
        case .fileSharing:
            "Show the app’s Documents folder in the Files app on iOS and in the Finder on macOS."
        case .gameMode:
            "Let the system turn on Game Mode while the app is open. Game Mode reduces background activity and lowers the latency of wireless controllers and AirPods."
        case .proMotion:
            "Allow refresh rates up to 120 Hz on compatible iPhone models."
        case .liquidGlass:
            "Force the Liquid Glass design on iOS 26+."
        }
    }
}

private struct FeaturesSheet: View {
    @Environment(\.dismiss) private var dismiss
    let session: SigningSession
    @State private var options: SigningOptions

    init(session: SigningSession) {
        self.session = session
        _options = State(initialValue: session.options)
    }

    var body: some View {
        VStack(spacing: 0) {
            Form {
                Section {
                    ForEach(ForcedFeature.allCases) { feature in
                        Toggle(isOn: isOn(feature)) {
                            Text(feature.title)
                            Text(feature.explanation)
                        }
                    }
                } header: {
                    VStack(alignment: .leading, spacing: 4) {
                        Text("Force Features")
                            .font(.headline)
                            .foregroundStyle(.primary)
                        Text("Turn on these features in the app’s metadata, even if the app doesn’t support them. Some apps may not work correctly.")
                            .font(.callout)
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .padding(.bottom, 8)
                }
            }
            .formStyle(.grouped)
            .scrollDisabled(true)
            .fixedSize(horizontal: false, vertical: true)

            Divider()
            HStack {
                Spacer()
                Button("Cancel", role: .cancel) {
                    dismiss()
                }
                .keyboardShortcut(.cancelAction)
                Button("Done") {
                    for feature in ForcedFeature.allCases {
                        session.options[keyPath: feature.keyPath] = options[keyPath: feature.keyPath]
                    }
                    dismiss()
                }
                .keyboardShortcut(.defaultAction)
            }
            .padding(20)
        }
        .frame(width: 460)
    }

    private func isOn(_ feature: ForcedFeature) -> Binding<Bool> {
        Binding {
            options[keyPath: feature.keyPath]
        } set: {
            options[keyPath: feature.keyPath] = $0
        }
    }
}

private struct AppInfoSheet: View {
    @Environment(\.dismiss) private var dismiss
    let session: SigningSession

    @State private var name: String
    @State private var bundleIdentifier: String
    @State private var version: String
    @State private var iconPath: String?
    @State private var isIconImporterPresented = false
    @State private var isTargeted = false
    @State private var isHovering = false

    init(session: SigningSession) {
        self.session = session
        _name = State(initialValue: session.options.name ?? "")
        _bundleIdentifier = State(initialValue: session.options.bundleIdentifier ?? "")
        _version = State(initialValue: session.options.version ?? "")
        _iconPath = State(initialValue: session.options.iconPath)
    }

    private var info: PackageInfo { session.opened.info }

    private var icon: NSImage? {
        iconPath.flatMap { NSImage(contentsOfFile: $0) } ?? session.opened.icon
    }

    var body: some View {
        VStack(spacing: 0) {
            Form {
                Section {
                    TextField("Name", text: $name, prompt: Text(info.name))
                    TextField("Bundle identifier", text: $bundleIdentifier, prompt: Text(info.bundleIdentifier))
                    TextField("Version", text: $version, prompt: Text(info.version))
                } header: {
                    iconButton
                        .frame(maxWidth: .infinity)
                        .padding(.bottom, 8)
                } footer: {
                    Text("Leave a field empty to keep the value of the app.")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
            }
            .formStyle(.grouped)
            .scrollDisabled(true)
            .fixedSize(horizontal: false, vertical: true)

            Divider()
            HStack {
                Spacer()
                Button("Cancel", role: .cancel) {
                    dismiss()
                }
                .keyboardShortcut(.cancelAction)
                Button("Done") {
                    apply()
                    dismiss()
                }
                .keyboardShortcut(.defaultAction)
            }
            .padding(20)
        }
        .frame(width: 460)
        .fileImporter(isPresented: $isIconImporterPresented, allowedContentTypes: [.png, .jpeg]) { result in
            if case .success(let url) = result {
                iconPath = url.path(percentEncoded: false)
            }
        }
    }

    /// The icon, which opens the open panel when clicked.
    private var iconButton: some View {
        Button {
            isIconImporterPresented = true
        } label: {
            iconImage
        }
        .buttonStyle(.plain)
        .help("Click to choose an icon, or drop an image here.")
    }

    private var iconImage: some View {
        Group {
            if let icon {
                Image(nsImage: icon)
                    .resizable()
            } else {
                Image(systemName: "app.dashed")
                    .resizable()
                    .foregroundStyle(.secondary)
            }
        }
        .frame(width: 64, height: 64)
        .overlay(alignment: .bottom) {
            if isHovering {
                Text("Edit")
                    .font(.caption.weight(.medium))
                    .foregroundStyle(.white)
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 3)
                    .background(.black.opacity(0.5))
            }
        }
        .clipShape(.rect(cornerRadius: 14))
        .onHover { isHovering = $0 }
        .overlay {
            RoundedRectangle(cornerRadius: 14)
                .strokeBorder(Color.accentColor, lineWidth: 3)
                .opacity(isTargeted ? 1 : 0)
        }
        .overlay(alignment: .topTrailing) {
            if iconPath != nil {
                Button("Use Original Icon", systemImage: "xmark.circle.fill") {
                    iconPath = nil
                }
                .labelStyle(.iconOnly)
                .buttonStyle(.plain)
                .font(.title3)
                .foregroundStyle(.white, .gray)
                .help("Use Original Icon")
                .offset(x: 7, y: -7)
            }
        }
        .dropDestination(for: URL.self) { urls, _ in
            guard let url = urls.first(where: \.isIconImage) else { return false }
            iconPath = url.path(percentEncoded: false)
            return true
        } isTargeted: {
            isTargeted = $0
        }
        .contextMenu {
            Button("Choose Icon…") {
                isIconImporterPresented = true
            }
            Button("Use Original Icon") {
                iconPath = nil
            }
            .disabled(iconPath == nil)
        }
    }

    private func apply() {
        session.options.name = name.isEmpty ? nil : name
        session.options.bundleIdentifier = bundleIdentifier.isEmpty ? nil : bundleIdentifier
        session.options.version = version.isEmpty ? nil : version
        session.options.iconPath = iconPath
    }
}
