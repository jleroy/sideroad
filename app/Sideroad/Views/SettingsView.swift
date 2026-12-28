import AppKit
import SwiftUI

/// Settings window: general settings, Apple Accounts, imported provisioning
/// profiles, and advanced settings.
struct SettingsView: View {
    @Environment(AccountsModel.self) private var accounts
    @Environment(ProfilesModel.self) private var profiles
    @State private var tab = SettingsTab.general

    var body: some View {
        @Bindable var accounts = accounts
        TabView(selection: $tab) {
            Tab("General", systemImage: "gearshape", value: .general) {
                GeneralSettings(model: accounts)
            }
            Tab("Accounts", systemImage: "person.crop.circle", value: .accounts) {
                AccountsSettings(model: accounts)
            }
            Tab("Profiles", systemImage: "checkmark.seal", value: .profiles) {
                ProfilesSettings(model: profiles)
            }
            Tab("Advanced", systemImage: "gearshape.2", value: .advanced) {
                AdvancedSettings(model: accounts)
            }
        }
        .frame(width: 640)
        // "Add an Account…" in the main window.
        .onChange(of: accounts.isSigningIn, initial: true) {
            if accounts.isSigningIn { tab = .accounts }
        }
        // "Import a Profile…" in the main window.
        .onChange(of: profiles.isImporting, initial: true) {
            if profiles.isImporting { tab = .profiles }
        }
        // "Show Accounts" in the main window.
        .onChange(of: accounts.showsAccountsSettings, initial: true) {
            if accounts.showsAccountsSettings {
                tab = .accounts
                accounts.showsAccountsSettings = false
            }
        }
        // "Show App IDs…" or "Show Certificates…" in the main window.
        .onChange(of: accounts.presentedTeamList?.id, initial: true) {
            if accounts.presentedTeamList != nil { tab = .accounts }
        }
        .sheet(isPresented: $accounts.isSigningIn, onDismiss: {
            accounts.signInEmail = ""
            accounts.signInChoosesTeam = false
        }) {
            SignInSheet(accounts: accounts)
        }
        .alert(
            accounts.presentedError?.title ?? "",
            isPresented: Binding(
                get: { accounts.presentedError != nil && accounts.presentedTeamList == nil },
                set: { if !$0 { accounts.presentedError = nil } }
            ),
            presenting: accounts.presentedError
        ) { error in
            if let email = error.signInAgainEmail {
                Button("Sign In Again…") {
                    accounts.signInAgain(email)
                }
                Button("Cancel", role: .cancel) {}
            } else {
                Button("OK") {}
            }
        } message: { error in
            Text(error.message)
        }
    }
}

private enum SettingsTab: Hashable {
    case general, accounts, profiles, advanced
}

// MARK: - General

private struct GeneralSettings: View {
    let model: AccountsModel
    @State private var language = AppLanguage.selected
    @AppStorage(SigningMode.defaultsKey) private var defaultMode = SigningMode.appleAccount.storageName

    var body: some View {
        Form {
            Section {
                Picker(selection: Binding(
                    get: { SigningMode(storageName: defaultMode) ?? .appleAccount },
                    set: { defaultMode = $0.storageName }
                )) {
                    SigningModeChoices()
                } label: {
                    Text("Default Method")
                    Text("Method preselected to sign apps.")
                }
                Picker(selection: defaultTeam) {
                    Text(String(localized: "None (Team)", defaultValue: "None", comment: "No team to sign with."))
                        .tag(TeamChoice?.none)
                    ForEach(model.accounts) { account in
                        Section(account.canonicalName) {
                            ForEach(account.teams, id: \.id) { team in
                                Text("\(team.name) (\(team.id))")
                                    .tag(TeamChoice?.some(TeamChoice(accountID: account.id, teamID: team.id)))
                            }
                        }
                    }
                } label: {
                    Text("Default Team")
                    Text("Team preselected to sign apps.")
                }
            } header: {
                Text("Signing")
            }

            Section {
                Picker("Language", selection: $language) {
                    Text("System Language").tag(String?.none)
                    Divider()
                    ForEach(AppLanguage.supported, id: \.self) { code in
                        Text(verbatim: AppLanguage.displayName(of: code)).tag(Optional(code))
                    }
                }
                .onChange(of: language) {
                    AppLanguage.selected = language
                }

                if language != AppLanguage.selectedAtLaunch {
                    LabeledContent {
                        Button("Restart Now") {
                            AppLanguage.relaunch()
                        }
                    } label: {
                        Text("Restart Sideroad to use the new language.")
                    }
                }
            } header: {
                Text("Interface")
            }
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
        // Only as tall as its content: the window fits each tab.
        .scrollDisabled(true)
        .fixedSize(horizontal: false, vertical: true)
    }

    private var defaultTeam: Binding<TeamChoice?> {
        Binding {
            model.defaultTeam
        } set: {
            model.setDefaultTeam($0)
        }
    }
}

// MARK: - Accounts

private struct AccountsSettings: View {
    @Bindable var model: AccountsModel
    @State private var accountToRemove: Account?

    var body: some View {
        HStack(spacing: 0) {
            VStack(spacing: 0) {
                List(selection: $model.selectedID) {
                    ForEach(model.accounts, id: \.id) { account in
                        AccountRow(account: account)
                            .tag(account.id)
                    }
                }
                .listStyle(.bordered)
                .alternatingRowBackgrounds(.disabled)
                .overlay {
                    if model.accounts.isEmpty {
                        Text("No Accounts")
                            .foregroundStyle(.secondary)
                    }
                }

                HStack(spacing: 0) {
                    Button {
                        model.isSigningIn = true
                    } label: {
                        Label("Add Account", systemImage: "plus")
                            .frame(width: 22, height: 22)
                            .contentShape(.rect)
                    }
                    Divider()
                    Button {
                        accountToRemove = model.selectedAccount
                    } label: {
                        Label("Remove Account", systemImage: "minus")
                            .frame(width: 22, height: 22)
                            .contentShape(.rect)
                    }
                    .disabled(model.selectedAccount == nil)
                    Divider()
                    Spacer()
                }
                .labelStyle(.iconOnly)
                .buttonStyle(.borderless)
                .frame(height: 22)
                .background(.background)
                .overlay(alignment: .top) { Divider() }
            }
            .frame(width: 220)
            .clipShape(.rect(cornerRadius: 6))
            .overlay {
                RoundedRectangle(cornerRadius: 6)
                    .strokeBorder(.separator)
            }
            .padding([.leading, .vertical], 20)

            Group {
                if let account = model.selectedAccount {
                    AccountDetail(model: model, account: account)
                } else {
                    ContentUnavailableView {
                        Label("No Account", systemImage: "person.crop.circle.badge.plus")
                    } description: {
                        Text("Add an Apple Account to sign apps.")
                    } actions: {
                        Button("Add Account…") {
                            model.isSigningIn = true
                        }
                    }
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .frame(height: 430)
        .confirmationDialog(
            "Remove “\(accountToRemove?.canonicalName ?? "")” from This Mac?",
            isPresented: Binding(
                get: { accountToRemove != nil },
                set: { if !$0 { accountToRemove = nil } }
            ),
            presenting: accountToRemove
        ) { account in
            Button("Remove", role: .destructive) {
                model.remove(account)
            }
            Button("Cancel", role: .cancel) {}
        } message: { _ in
            Text("Apps already installed with this account keep working until they expire.")
        }
    }
}

private struct AccountRow: View {
    let account: Account

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(account.displayName)
                .lineLimit(1)
            Text(account.canonicalName)
                .font(.caption)
                .foregroundStyle(.secondary)
                .lineLimit(1)
        }
        .padding(.vertical, 2)
    }
}

private struct AccountDetail: View {
    @Bindable var model: AccountsModel
    let account: Account
    /// Team shown, which doesn't change the team used for signing.
    @State private var selectedTeamID: String?

    private var selectedTeam: TeamInfo? {
        account.teams.first { $0.id == selectedTeamID } ?? account.teams.first
    }

    var body: some View {
        Form {
            Section("Account") {
                LabeledContent {
                    Button("Sign In Again…") {
                        model.signInAgain(account.canonicalName)
                    }
                } label: {
                    Text("Sign-in")
                    Text("Sign in again if the session of this account has expired.")
                }
            }
            Section {
                if let team = selectedTeam {
                    Picker("Team", selection: $selectedTeamID) {
                        ForEach(account.teams, id: \.id) { team in
                            Text("\(team.name) (\(team.id))")
                                .tag(String?.some(team.id))
                        }
                    }
                    LabeledContent {
                        Button("Details…") {
                            model.presentedTeamList = .init(kind: .appIDs, team: team, account: account)
                        }
                    } label: {
                        Text("App IDs")
                        Text("Identifiers registered for the apps signed with this team.")
                    }
                    LabeledContent {
                        Button("Details…") {
                            model.presentedTeamList = .init(kind: .devices, team: team, account: account)
                        }
                    } label: {
                        Text("Devices")
                        Text("Devices on which the apps signed with this team can be installed.")
                    }
                    LabeledContent {
                        Button("Details…") {
                            model.presentedTeamList = .init(kind: .certificates, team: team, account: account)
                        }
                    } label: {
                        Text("Certificates")
                        Text("Certificates used to sign apps with this team.")
                    }
                } else {
                    Text("No Teams")
                        .foregroundStyle(.secondary)
                }
            } header: {
                HStack {
                    Text("Teams")
                    Spacer()
                    RefreshButton("Refresh Teams", isLoading: model.refreshingTeams.contains(account.id)) {
                        await model.refreshTeams(of: account)
                    }
                }
            }
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
        .scrollDisabled(true)
        .onChange(of: account.id, initial: true) {
            selectedTeamID = account.teams.first?.id
        }
        .sheet(item: $model.presentedTeamList) { list in
            switch list.kind {
            case .appIDs:
                AppIDsSheet(model: model, account: list.account, team: list.team)
            case .devices:
                DevicesSheet(model: model, account: list.account, team: list.team)
            case .certificates:
                CertificatesSheet(model: model, account: list.account, team: list.team)
            }
        }
    }
}

/// Icon button in a section header, replaced by a spinner while loading.
struct RefreshButton: View {
    let title: LocalizedStringKey
    let isLoading: Bool
    let action: () async -> Void

    init(_ title: LocalizedStringKey, isLoading: Bool, action: @escaping () async -> Void) {
        self.title = title
        self.isLoading = isLoading
        self.action = action
    }

    var body: some View {
        ZStack {
            // Keeps the size of the button while the spinner is shown.
            button.hidden()
            if isLoading {
                ProgressView()
                    .controlSize(.small)
            } else {
                button
            }
        }
    }

    private var button: some View {
        Button(title, systemImage: "arrow.clockwise") {
            Task { await action() }
        }
        .labelStyle(.iconOnly)
        .buttonStyle(.borderless)
        .foregroundStyle(.secondary)
        .help(title)
    }
}

// MARK: - Advanced

private struct AdvancedSettings: View {
    let model: AccountsModel
    @State private var server = ""
    @State private var isResetPresented = false
    @State private var isRemovePairingPresented = false
    @State private var isReplaceLinkPresented = false
    @State private var linkState = CommandLineLink.State.missing
    @FocusState private var isServerFocused: Bool

    var body: some View {
        Form {
            Section {
                LabeledContent {
                    switch linkState {
                    case .missing:
                        Button("Install…", action: installLink)
                    case .installed:
                        Button("Remove…", action: removeLink)
                    case .other:
                        Button("Replace…") {
                            isReplaceLinkPresented = true
                        }
                    }
                } label: {
                    Text("Command-Line Tool")
                    switch linkState {
                    case .missing:
                        Text("Install the sideroad command in /usr/local/bin to use Sideroad from a terminal.")
                    case .installed:
                        Text("The sideroad command is installed in /usr/local/bin.")
                    case .other:
                        Text("The sideroad command in /usr/local/bin opens another copy of Sideroad.")
                    }
                }
            } header: {
                Text("Command Line")
            }

            Section {
                TextField(text: $server, prompt: Text(verbatim: defaultAnisetteServer())) {
                    Text("Server")
                    Text("Leave empty to use the default server.")
                }
                .focused($isServerFocused)
                .onSubmit(saveServer)
                .onChange(of: isServerFocused) {
                    if !isServerFocused { saveServer() }
                }

                LabeledContent {
                    Button("Reset…") {
                        isResetPresented = true
                    }
                } label: {
                    Text("Data")
                    Text("Reset the data if Apple refuses to sign in while your email and password are correct.")
                }
            } header: {
                VStack(alignment: .leading, spacing: 4) {
                    Text("Anisette")
                    Text("Apple requires Anisette data to identify the device that signs in. Sideroad gets it from an Anisette server, which receives a random identifier for this Mac and your IP address, but never your Apple Account information.")
                        .font(.callout)
                        .fontWeight(.regular)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }

            Section {
                LabeledContent {
                    Button("Remove…") {
                        isRemovePairingPresented = true
                    }
                } label: {
                    Text("Pairing Records")
                    Text("Sideroad keeps a pairing record for each device whose apps receive a pairing file. Remove them if you no longer use these devices.")
                }
            } header: {
                Text("Devices")
            }
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
        // Only as tall as its content: the window fits each tab.
        .scrollDisabled(true)
        .fixedSize(horizontal: false, vertical: true)
        .onAppear {
            server = model.anisetteServer()
            linkState = CommandLineLink.state
        }
        .confirmationDialog(
            "Reset the Anisette Data?",
            isPresented: $isResetPresented
        ) {
            Button("Reset", role: .destructive) {
                model.resetAnisetteData()
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Every account will have to sign in again. Apple will then see this Mac as a new device and may ask for a two-factor code again.")
        }
        .confirmationDialog(
            "Remove the Pairing Records?",
            isPresented: $isRemovePairingPresented
        ) {
            Button("Remove", role: .destructive) {
                model.removePairingRecords()
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Apps keep the pairing files they already have. Sideroad will pair again with a device the next time you install a pairing file on it.")
        }
        .confirmationDialog(
            "Replace the sideroad Command?",
            isPresented: $isReplaceLinkPresented
        ) {
            Button("Replace", role: .destructive, action: installLink)
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("“\(CommandLineLink.path)” will be replaced with a link to this copy of Sideroad.")
        }
    }

    private func installLink() {
        changeLink(
            CommandLineLink.install,
            failure: String(localized: "The sideroad command could not be installed.")
        )
    }

    private func removeLink() {
        changeLink(
            CommandLineLink.remove,
            failure: String(localized: "The sideroad command could not be removed.")
        )
    }

    private func changeLink(_ change: () throws -> Void, failure: String) {
        do {
            try change()
        } catch CocoaError.userCancelled {
        } catch {
            model.presentedError = PresentedError(title: failure, error: error)
        }
        linkState = CommandLineLink.state
    }

    private func saveServer() {
        guard server != model.anisetteServer() else { return }
        if model.setAnisetteServer(server) {
            server = model.anisetteServer()
        }
    }
}
