import AppKit
import SwiftUI

/// Settings window: Apple Accounts, and advanced settings.
struct SettingsView: View {
    @Environment(AccountsModel.self) private var accounts
    @State private var tab = SettingsTab.accounts

    var body: some View {
        @Bindable var accounts = accounts
        TabView(selection: $tab) {
            Tab("Accounts", systemImage: "person.crop.circle", value: .accounts) {
                AccountsSettings(model: accounts)
            }
            Tab("Advanced", systemImage: "gearshape.2", value: .advanced) {
                AdvancedSettings(model: accounts)
            }
        }
        .frame(width: 640)
        .onAppear { accounts.reload() }
        // "Add an Account…" in the main window.
        .onChange(of: accounts.isSigningIn, initial: true) {
            if accounts.isSigningIn { tab = .accounts }
        }
        .sheet(isPresented: $accounts.isSigningIn) {
            SignInSheet(accounts: accounts)
        }
        .alert(
            accounts.presentedError?.title ?? "",
            isPresented: Binding(
                get: { accounts.presentedError != nil },
                set: { if !$0 { accounts.presentedError = nil } }
            ),
            presenting: accounts.presentedError
        ) { _ in
            Button("OK") {}
        } message: { error in
            Text(error.message)
        }
        .alert(
            "Reset the Certificate?",
            isPresented: Binding(
                get: { accounts.isCertificateResetPresented },
                set: { if !$0 { accounts.answerCertificateReset(false) } }
            )
        ) {
            Button("Reset Certificate", role: .destructive) {
                accounts.answerCertificateReset(true)
            }
            Button("Cancel", role: .cancel) {
                accounts.answerCertificateReset(false)
            }
        } message: {
            Text("Sideroad needs to reset the certificate of this Apple Account. This breaks existing SideStore and AltStore installations.")
        }
    }
}

private enum SettingsTab: Hashable {
    case accounts, advanced
}

// MARK: - Accounts

private struct AccountsSettings: View {
    @Bindable var model: AccountsModel
    @State private var accountToRemove: AccountInfo?

    var body: some View {
        HStack(spacing: 0) {
            VStack(spacing: 0) {
                List(selection: $model.selectedEmail) {
                    ForEach(model.accounts, id: \.email) { account in
                        AccountRow(account: account)
                            .tag(account.email)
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
                    Button("Add Account", systemImage: "plus") {
                        model.isSigningIn = true
                    }
                    Divider()
                    Button("Remove Account", systemImage: "minus") {
                        accountToRemove = model.selectedAccount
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
        .frame(height: 340)
        .confirmationDialog(
            "Remove “\(accountToRemove?.email ?? "")” from This Mac?",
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
    let account: AccountInfo

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(account.displayName)
                .lineLimit(1)
            Text(account.email)
                .font(.caption)
                .foregroundStyle(.secondary)
                .lineLimit(1)
        }
        .padding(.vertical, 2)
    }
}

private struct AccountDetail: View {
    let model: AccountsModel
    let account: AccountInfo

    var body: some View {
        Form {
            Section {
                ForEach(account.teams, id: \.id) { team in
                    LabeledContent {
                        Button("Export Certificate…") {
                            model.exportCertificate(of: team, account: account)
                        }
                        .disabled(model.exportingTeamID != nil)
                    } label: {
                        Text(team.name)
                        Text("ID: \(team.id)")
                    }
                }
                if account.teams.isEmpty {
                    Text("No Teams")
                        .foregroundStyle(.secondary)
                }
            } header: {
                VStack(alignment: .leading, spacing: 4) {
                    HStack {
                        Text("Teams")
                        Spacer()
                        RefreshButton("Refresh Teams", isLoading: model.refreshingTeams.contains(account.email)) {
                            await model.refreshTeams(of: account)
                        }
                    }
                    Text("Export the development certificate of a team as a .p12 file without password, for apps like SideStore or Feather.")
                        .font(.callout)
                        .fontWeight(.regular)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }

            ForEach(account.teams, id: \.id) { team in
                AppIDsSection(model: model, account: account, team: team)
            }
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
    }
}

/// App IDs registered by a team, which free accounts can only register 10
/// of every 7 days.
private struct AppIDsSection: View {
    let model: AccountsModel
    let account: AccountInfo
    let team: TeamInfo
    @State private var appIDToDelete: AppIdInfo?

    var body: some View {
        let key = model.appIDsKey(team, of: account)
        Section {
            if let appIDs = model.appIDs[key] {
                ForEach(appIDs, id: \.id) { appID in
                    LabeledContent {
                        Button("Copy Bundle Identifier", systemImage: "document.on.document") {
                            NSPasteboard.general.clearContents()
                            NSPasteboard.general.setString(appID.identifier, forType: .string)
                        }
                        .labelStyle(.iconOnly)
                        .buttonStyle(.borderless)
                        .help("Copy the bundle identifier")
                        Button("Delete…", systemImage: "trash") {
                            appIDToDelete = appID
                        }
                        .labelStyle(.iconOnly)
                        .buttonStyle(.borderless)
                        .help("Delete this App ID")
                        .disabled(model.loadingAppIDs.contains(key))
                    } label: {
                        Text(appID.name)
                        Text(details(of: appID))
                    }
                }
                if appIDs.isEmpty {
                    Text("No App IDs")
                        .foregroundStyle(.secondary)
                }
            }
        } header: {
            VStack(alignment: .leading, spacing: 4) {
                HStack {
                    Text(account.teams.count > 1 ? "App IDs of \(team.name)" : "App IDs")
                    if team.isFree {
                        InfoButton("Free Apple Accounts can register up to 10 App IDs every 7 days. Deleting an App ID doesn’t free up space: it still counts until it expires, 7 days after it was registered.")
                    }
                    Spacer()
                    RefreshButton("Refresh App IDs", isLoading: model.loadingAppIDs.contains(key)) {
                        await model.loadAppIDs(of: team, account: account, reload: true)
                    }
                }
                if let summary = summary(of: model.appIDs[key]) {
                    summary
                        .font(.callout)
                        .fontWeight(.regular)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
        .task(id: key) {
            await model.loadAppIDs(of: team, account: account)
        }
        .confirmationDialog(
            "Delete the App ID “\(appIDToDelete?.name ?? "")”?",
            isPresented: Binding(
                get: { appIDToDelete != nil },
                set: { if !$0 { appIDToDelete = nil } }
            ),
            presenting: appIDToDelete
        ) { appID in
            Button("Delete", role: .destructive) {
                Task { await model.deleteAppID(appID, of: team, account: account) }
            }
            Button("Cancel", role: .cancel) {}
        } message: { _ in
            Text("The app installed with this App ID may stop opening. Installing it again registers a new App ID.")
        }
    }

    /// Number of App IDs, and when the next one expires.
    private func summary(of appIDs: [AppIdInfo]?) -> Text? {
        guard let appIDs, !appIDs.isEmpty else { return nil }
        let count = appIDs.count
        guard let next = appIDs.compactMap(\.expirationDate).min() else {
            return Text("^[\(count) App ID](inflect: true) registered.")
        }
        let date = next.formatted(date: .abbreviated, time: .shortened)
        return Text("^[\(count) App ID](inflect: true) registered. The next one expires on \(date).")
    }

    private func details(of appID: AppIdInfo) -> String {
        guard let expiration = appID.expirationDate else { return appID.identifier }
        let date = expiration.formatted(date: .abbreviated, time: .shortened)
        // On its own line, so that a long identifier never splits it.
        return appID.identifier + "\n" + String(localized: "Expires \(date)")
    }
}

/// Icon button that shows an explanation in a popover.
private struct InfoButton: View {
    let message: LocalizedStringKey
    @State private var isPresented = false

    init(_ message: LocalizedStringKey) {
        self.message = message
    }

    var body: some View {
        Button("More Information", systemImage: "info.circle") {
            isPresented.toggle()
        }
        .labelStyle(.iconOnly)
        .buttonStyle(.borderless)
        .foregroundStyle(.secondary)
        .help("More Information")
        .popover(isPresented: $isPresented, arrowEdge: .bottom) {
            Text(message)
                .font(.callout)
                .fixedSize(horizontal: false, vertical: true)
                .frame(width: 280, alignment: .leading)
                .padding()
        }
    }
}

/// Icon button in a section header, replaced by a spinner while loading.
private struct RefreshButton: View {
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

extension AccountInfo {
    /// First name, or the email address when Apple didn't give one.
    var displayName: String {
        firstName.isEmpty ? email : firstName
    }
}

// MARK: - Advanced

private struct AdvancedSettings: View {
    let model: AccountsModel
    @State private var server = ""
    @State private var isResetPresented = false
    @FocusState private var isServerFocused: Bool

    var body: some View {
        Form {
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
                    Text("Apple requires anisette data to identify the device that signs in. Sideroad gets it from an anisette server, which receives a random identifier for this Mac and your IP address, but never your Apple Account information.")
                        .font(.callout)
                        .fontWeight(.regular)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
        .scrollDisabled(true)
        .fixedSize(horizontal: false, vertical: true)
        .onAppear { server = model.anisetteServer() }
        .confirmationDialog(
            "Reset the Anisette Data?",
            isPresented: $isResetPresented
        ) {
            Button("Reset", role: .destructive) {
                model.resetAnisetteData()
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Apple sees this Mac as a new device at the next sign-in, and may ask for a two-factor code again.")
        }
    }

    private func saveServer() {
        guard server != model.anisetteServer() else { return }
        if model.setAnisetteServer(server) {
            server = model.anisetteServer()
        }
    }
}
