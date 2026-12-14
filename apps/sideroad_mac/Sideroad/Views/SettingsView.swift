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
                        if model.refreshingTeams.contains(account.email) {
                            ProgressView()
                                .controlSize(.small)
                        } else {
                            Button("Refresh") {
                                Task { await model.refreshTeams(of: account) }
                            }
                            .controlSize(.small)
                        }
                    }
                    Text("Export the development certificate of a team as a .p12 file without password, for apps like SideStore or Feather.")
                        .font(.callout)
                        .fontWeight(.regular)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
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
