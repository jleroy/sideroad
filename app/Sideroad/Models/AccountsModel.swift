import AppKit
import Observation
import os
import UniformTypeIdentifiers

/// Apple Accounts saved on this Mac, shared by the main window and the
/// settings. Their tokens and keys are in the Keychain, the rest in the user
/// defaults.
@MainActor
@Observable
final class AccountsModel {
    private(set) var accounts: [Account] = []
    /// Team preselected to sign the apps opened, chosen in the settings.
    private(set) var defaultTeam: TeamChoice?
    /// Identifier of the account shown in the settings.
    var selectedID: String?
    /// Whether the sign-in sheet is shown in the settings.
    var isSigningIn = false
    /// Address filled in the sign-in sheet when it opens.
    var signInEmail = ""
    /// Whether the sign-in was asked from the Team menu: the account then
    /// signs the app if it has only one team.
    var signInChoosesTeam = false
    /// Team of the account signed in from the Team menu, until the menu
    /// takes it.
    var teamChosenAtSignIn: TeamChoice?

    /// Accounts whose teams are being asked to Apple.
    private(set) var refreshingTeams: Set<String> = []

    /// Team whose certificate is being exported.
    private(set) var exportingTeamID: String?

    var presentedError: PresentedError?

    /// Whether to tell that the Anisette data was reset by an update of
    /// Sideroad, until the main window tells it. Kept in the user defaults:
    /// the reset may happen in the command-line mode.
    var showsAnisetteResetNotice = false {
        didSet {
            defaults.set(showsAnisetteResetNotice ? true : nil, forKey: DefaultsKey.anisetteDataWasReset)
        }
    }

    /// Whether the settings must show the accounts, asked from the main
    /// window.
    var showsAccountsSettings = false

    /// Talks to Apple; replaced when the Anisette server changes or its data
    /// is reset.
    private(set) var backend: Backend
    let secrets: SecretStore

    private enum DefaultsKey {
        static let accounts = "accounts"
        static let defaultAccountID = "defaultAccountID"
        static let defaultTeamID = "defaultTeamID"
        static let anisetteServer = "anisetteServer"
        static let anisetteDataWasReset = "anisetteDataWasReset"
    }

    private let defaults = UserDefaults.standard

    var selectedAccount: Account? {
        accounts.first { $0.id == selectedID }
    }


    init() {
        let server = UserDefaults.standard.string(
            forKey: DefaultsKey.anisetteServer
        )
        let secrets = SecretStore()
        self.secrets = secrets
        backend = (try? Self.backend(server: server, secrets: secrets))
            ?? (try! Self.backend(server: nil, secrets: secrets))
        load()
        selectedID = accounts.first?.id
        resetOutdatedAnisetteData()
        showsAnisetteResetNotice = !accounts.isEmpty
            && defaults.bool(forKey: DefaultsKey.anisetteDataWasReset)
    }

    /// Forgets the Anisette identity provisioned by an older version of
    /// Sideroad, which Apple may refuse, and tells that the accounts must
    /// sign in again: Apple expires their sessions. Without accounts, the
    /// backend replaces the identity by itself at its next use.
    private func resetOutdatedAnisetteData() {
        guard !accounts.isEmpty else { return }
        do {
            guard try secrets.removeOutdatedAnisetteIdentity() else { return }
        } catch {
            Logger.accounts.error("Cannot reset the Anisette data: \(error)")
            return
        }
        defaults.set(true, forKey: DefaultsKey.anisetteDataWasReset)
        if SideroadCommand.isRequested(by: CommandLine.arguments) {
            let message = "The Anisette data was reset: sign in again to "
                + "your Apple Accounts in the app.\n"
            FileHandle.standardError.write(Data(message.utf8))
        }
    }

    // MARK: Saving

    private func load() {
        if let data = defaults.data(forKey: DefaultsKey.accounts) {
            do {
                accounts = try SavedAccounts.decode(data)
            } catch {
                presentedError = PresentedError(
                    title: String(localized: "The accounts could not be loaded."),
                    error: error
                )
            }
        }
        if let accountID = defaults.string(forKey: DefaultsKey.defaultAccountID),
           let teamID = defaults.string(forKey: DefaultsKey.defaultTeamID) {
            defaultTeam = TeamChoice(accountID: accountID, teamID: teamID)
        }
        forgetDefaultTeamIfGone()
    }

    private func save() {
        accounts.sort {
            $0.canonicalName.localizedStandardCompare($1.canonicalName) == .orderedAscending
        }
        if let data = try? SavedAccounts.encode(accounts) {
            defaults.set(data, forKey: DefaultsKey.accounts)
        }
        defaults.set(defaultTeam?.accountID, forKey: DefaultsKey.defaultAccountID)
        defaults.set(defaultTeam?.teamID, forKey: DefaultsKey.defaultTeamID)
    }

    /// What Apple needs to act on behalf of the account. Fails with an
    /// expired session when the token is missing.
    func credentials(of account: Account) throws -> AccountCredentials {
        guard let token = try secrets.gsToken(adsid: account.id) else {
            throw SideroadError.SessionExpired
        }
        return AccountCredentials(adsid: account.id, gsToken: token)
    }

    /// The account and team that sign the app, or `nil` without a team.
    func signingContext(chosen: TeamChoice?) throws -> SigningAccount? {
        guard let team = signingTeam(chosen: chosen),
              let account = account(of: team)
        else { return nil }
        return SigningAccount(
            credentials: try credentials(of: account),
            teamId: team.teamID,
            keys: secrets
        )
    }

    // MARK: Accounts

    func remove(_ account: Account) {
        do {
            try secrets.removeAccount(adsid: account.id)
        } catch {
            presentedError = PresentedError(
                title: String(localized: "The account could not be removed."),
                error: error
            )
            return
        }
        accounts.removeAll { $0.id == account.id }
        forgetDefaultTeamIfGone()
        save()
        if selectedID == account.id {
            selectedID = accounts.first?.id
        }
    }

    /// Opens the sign-in sheet for an account whose session expired.
    func signInAgain(_ email: String) {
        presentedTeamList = nil
        signInEmail = email
        isSigningIn = true
    }

    /// Saves the account signed in and shows it. Asked from the Team menu,
    /// the account signs the app if it has only one team.
    func didSignIn(_ signedIn: SignedInAccount) throws {
        let adsid = signedIn.credentials.adsid
        try secrets.saveGSToken(signedIn.credentials.gsToken, adsid: adsid)
        let account = Account(
            id: adsid,
            canonicalName: signedIn.name,
            firstName: signedIn.firstName,
            teams: signedIn.teams,
            teamsUpdatedAt: .now
        )
        if signInChoosesTeam, signedIn.teams.count == 1 {
            teamChosenAtSignIn = TeamChoice(
                accountID: adsid,
                teamID: signedIn.teams[0].id
            )
        }
        signInChoosesTeam = false
        accounts.removeAll { $0.id == adsid }
        accounts.append(account)
        forgetDefaultTeamIfGone()
        save()
        selectedID = adsid
    }

    // MARK: Teams

    /// The account of the team, if it still has the team.
    func account(of team: TeamChoice) -> Account? {
        accounts.first { account in
            account.id == team.accountID
                && account.teams.contains { $0.id == team.teamID }
        }
    }

    /// Team that signs an app: the one chosen for it, else the default team,
    /// else the only team of all the accounts. Never guessed among several.
    func signingTeam(chosen: TeamChoice?) -> TeamChoice? {
        if let chosen, account(of: chosen) != nil { return chosen }
        if let defaultTeam, account(of: defaultTeam) != nil {
            return defaultTeam
        }
        let teams = accounts.flatMap { account in
            account.teams.map {
                TeamChoice(accountID: account.id, teamID: $0.id)
            }
        }
        return teams.count == 1 ? teams[0] : nil
    }

    /// Whether the user must choose the team that signs the app.
    func needsTeamChoice(chosen: TeamChoice?) -> Bool {
        !accounts.isEmpty && signingTeam(chosen: chosen) == nil
    }

    func setDefaultTeam(_ team: TeamChoice?) {
        defaultTeam = team
        save()
    }

    /// The default team is no longer set once its account or team is gone.
    private func forgetDefaultTeamIfGone() {
        if let defaultTeam, account(of: defaultTeam) == nil {
            self.defaultTeam = nil
        }
    }

    /// Asks Apple for the teams of the account.
    func refreshTeams(of account: Account) async {
        do {
            try await updateTeams(of: account)
        } catch {
            presentedError = PresentedError(
                title: String(localized: "The teams of “\(account.canonicalName)” could not be refreshed."),
                error: error,
                account: account
            )
        }
    }

    /// How long the teams of an account are used before they are asked to
    /// Apple again.
    private static let teamsLifetime: TimeInterval = 24 * 60 * 60

    /// Asks Apple again for the teams of the accounts, or only of
    /// `account`, when they are older than `teamsLifetime`. Failures are
    /// only logged: the saved teams are kept.
    func refreshExpiredTeams(of account: Account? = nil) async {
        let expired = accounts.filter { candidate in
            (account == nil || candidate.id == account?.id)
                && Date.now.timeIntervalSince(candidate.teamsUpdatedAt) > Self.teamsLifetime
        }
        for account in expired {
            do {
                try await updateTeams(of: account)
            } catch {
                Logger.accounts.error("Cannot refresh the teams of an account: \(error)")
            }
        }
    }

    private func updateTeams(of account: Account) async throws {
        guard !refreshingTeams.contains(account.id) else { return }
        refreshingTeams.insert(account.id)
        defer { refreshingTeams.remove(account.id) }
        let teams = try await backend.teams(account: try credentials(of: account))
        guard let index = accounts.firstIndex(where: { $0.id == account.id }) else { return }
        accounts[index] = Account(
            id: account.id,
            canonicalName: accounts[index].canonicalName,
            firstName: accounts[index].firstName,
            teams: teams,
            teamsUpdatedAt: .now
        )
        forgetDefaultTeamIfGone()
        save()
    }

    // MARK: App IDs, devices and certificates

    /// List of a team shown in a sheet of the settings.
    struct TeamList: Identifiable {
        enum Kind {
            case appIDs, devices, certificates
        }

        let kind: Kind
        let team: TeamInfo
        let account: Account

        var id: String {
            "\(kind)/\(account.id)/\(team.id)"
        }
    }

    /// Sheet shown in the settings, which then presents the errors itself.
    var presentedTeamList: TeamList?

    /// Shows a list of the team that signs the app in the settings.
    func showSigningTeamList(_ kind: TeamList.Kind, chosen: TeamChoice?) {
        guard let choice = signingTeam(chosen: chosen),
              let account = account(of: choice)
        else { return }
        selectedID = account.id
        if let team = account.teams.first(where: { $0.id == choice.teamID }) {
            presentedTeamList = TeamList(kind: kind, team: team, account: account)
        }
    }

    /// Lists that could not be loaded, by kind and `teamKey`.
    private var failedLists: Set<String> = []

    /// When each list was loaded, by kind and `teamKey`.
    private var listDates: [String: Date] = [:]

    /// How long a list is shown before it is asked to Apple again: only
    /// signing with an Apple Account changes it from this Mac, and it then
    /// reloads the lists.
    private static let listLifetime: TimeInterval = 24 * 60 * 60

    /// Whether the list must be asked to Apple: it isn't loaded, or is too
    /// old.
    private func needsLoading(_ kind: TeamList.Kind, key: String, loaded: Bool) -> Bool {
        guard loaded, let date = listDates["\(kind)/\(key)"] else { return true }
        return Date.now.timeIntervalSince(date) > Self.listLifetime
    }

    private func setLoaded(_ kind: TeamList.Kind, key: String) {
        listDates["\(kind)/\(key)"] = .now
    }

    /// Whether the last loading of the list failed, while it isn't loaded.
    func loadingFailed(_ kind: TeamList.Kind, key: String) -> Bool {
        failedLists.contains("\(kind)/\(key)")
    }

    private func setLoadingFailed(_ failed: Bool, _ kind: TeamList.Kind, key: String) {
        if failed {
            failedLists.insert("\(kind)/\(key)")
        } else {
            failedLists.remove("\(kind)/\(key)")
        }
    }

    /// App IDs of each team, by `teamKey`; `nil` until loaded.
    private(set) var appIDs: [String: AppIdList] = [:]
    private(set) var loadingAppIDs: Set<String> = []

    /// Key of a team in `appIDs` and `devices`.
    func teamKey(_ team: TeamInfo, of account: Account) -> String {
        "\(account.id)/\(team.id)"
    }

    /// Asks Apple for the App IDs of the team, unless they are loaded for
    /// less than `listLifetime`, none has expired since, and `reload` is
    /// false.
    func loadAppIDs(of team: TeamInfo, account: Account, reload: Bool = false) async {
        let key = teamKey(team, of: account)
        // The App IDs available grow again once one expires.
        let expired = appIDs[key]?.appIds
            .compactMap(\.expirationDate).min()
            .map { $0 < .now } ?? false
        guard reload || expired || needsLoading(.appIDs, key: key, loaded: appIDs[key] != nil),
              !loadingAppIDs.contains(key) else { return }
        loadingAppIDs.insert(key)
        defer { loadingAppIDs.remove(key) }
        setLoadingFailed(false, .appIDs, key: key)
        do {
            appIDs[key] = try await backend.appIds(
                account: try credentials(of: account),
                teamId: team.id
            )
            setLoaded(.appIDs, key: key)
        } catch {
            setLoadingFailed(true, .appIDs, key: key)
            presentedError = PresentedError(
                title: String(localized: "The App IDs of “\(team.name)” could not be loaded."),
                error: error,
                account: account
            )
        }
    }

    func deleteAppID(_ appID: AppIdInfo, of team: TeamInfo, account: Account) async {
        let key = teamKey(team, of: account)
        loadingAppIDs.insert(key)
        do {
            try await backend.deleteAppId(
                account: try credentials(of: account),
                teamId: team.id,
                appId: appID.id
            )
        } catch {
            presentedError = PresentedError(
                title: String(localized: "The App ID “\(appID.name)” could not be deleted."),
                error: error,
                account: account
            )
        }
        loadingAppIDs.remove(key)
        await loadAppIDs(of: team, account: account, reload: true)
    }

    /// Reloads the App IDs, devices and certificates of the team that are
    /// loaded: signing an app may have registered new ones.
    func reloadLists(of choice: TeamChoice) async {
        guard let account = account(of: choice),
              let team = account.teams.first(where: { $0.id == choice.teamID })
        else { return }
        let key = teamKey(team, of: account)
        if appIDs[key] != nil {
            await loadAppIDs(of: team, account: account, reload: true)
        }
        if devices[key] != nil {
            await loadDevices(of: team, account: account, reload: true)
        }
        if certificates[key] != nil {
            await loadCertificates(of: team, account: account, reload: true)
        }
    }

    // MARK: Devices

    /// Devices registered by each team, by `teamKey`; `nil` until loaded.
    private(set) var devices: [String: [RegisteredDevice]] = [:]
    private(set) var loadingDevices: Set<String> = []

    /// Asks Apple for the devices registered by the team, unless they are
    /// loaded for less than `listLifetime` and `reload` is false.
    func loadDevices(of team: TeamInfo, account: Account, reload: Bool = false) async {
        let key = teamKey(team, of: account)
        guard reload || needsLoading(.devices, key: key, loaded: devices[key] != nil),
              !loadingDevices.contains(key) else { return }
        loadingDevices.insert(key)
        defer { loadingDevices.remove(key) }
        setLoadingFailed(false, .devices, key: key)
        do {
            devices[key] = try await backend.registeredDevices(
                account: try credentials(of: account),
                teamId: team.id
            )
            setLoaded(.devices, key: key)
        } catch {
            setLoadingFailed(true, .devices, key: key)
            presentedError = PresentedError(
                title: String(localized: "The devices of “\(team.name)” could not be loaded."),
                error: error,
                account: account
            )
        }
    }

    // MARK: Certificates

    /// Development certificates of each team, by `teamKey`; `nil` until
    /// loaded.
    private(set) var certificates: [String: [CertificateInfo]] = [:]
    private(set) var loadingCertificates: Set<String> = []

    /// Asks Apple for the development certificates of the team, unless they
    /// are loaded for less than `listLifetime` and `reload` is false.
    func loadCertificates(of team: TeamInfo, account: Account, reload: Bool = false) async {
        let key = teamKey(team, of: account)
        guard reload || needsLoading(.certificates, key: key, loaded: certificates[key] != nil),
              !loadingCertificates.contains(key) else { return }
        loadingCertificates.insert(key)
        defer { loadingCertificates.remove(key) }
        setLoadingFailed(false, .certificates, key: key)
        do {
            certificates[key] = try await backend.certificates(
                account: try credentials(of: account),
                teamId: team.id,
                keys: secrets
            )
            setLoaded(.certificates, key: key)
        } catch {
            setLoadingFailed(true, .certificates, key: key)
            presentedError = PresentedError(
                title: String(localized: "The certificates of “\(team.name)” could not be loaded."),
                error: error,
                account: account
            )
        }
    }

    func revokeCertificate(_ certificate: CertificateInfo, of team: TeamInfo, account: Account) async {
        let key = teamKey(team, of: account)
        loadingCertificates.insert(key)
        do {
            try await backend.revokeCertificate(
                account: try credentials(of: account),
                teamId: team.id,
                id: certificate.id
            )
        } catch {
            presentedError = PresentedError(
                title: String(localized: "The certificate could not be revoked."),
                error: error,
                account: account
            )
        }
        loadingCertificates.remove(key)
        await loadCertificates(of: team, account: account, reload: true)
    }

    /// Asks where to save the certificate of the team, then exports it.
    func exportCertificate(of team: TeamInfo, account: Account) {
        guard exportingTeamID == nil else { return }

        let panel = NSSavePanel()
        panel.allowedContentTypes = [.pkcs12]
        panel.nameFieldStringValue = "\(account.canonicalName) \(team.id).p12"
        panel.canCreateDirectories = true

        Task {
            let response = if let window = NSApp.keyWindow {
                await panel.beginSheetModal(for: window)
            } else {
                await panel.begin()
            }
            guard response == .OK, let destination = panel.url else { return }

            exportingTeamID = team.id
            defer { exportingTeamID = nil }
            do {
                let data = try await backend.exportCertificate(
                    account: try credentials(of: account),
                    teamId: team.id,
                    keys: secrets
                )
                try data.write(to: destination)
            } catch SideroadError.Cancelled {
            } catch SideroadError.CertificateLimitReached(let teamID, let teamName) {
                // The certificates sheet shows the error.
                presentedTeamList = TeamList(kind: .certificates, team: team, account: account)
                presentedError = PresentedError(
                    title: String(localized: "The certificate could not be exported."),
                    error: SideroadError.CertificateLimitReached(teamId: teamID, teamName: teamName)
                )
            } catch {
                presentedError = PresentedError(
                    title: String(localized: "The certificate could not be exported."),
                    error: error,
                    account: account
                )
            }
        }
    }

    // MARK: Anisette

    /// Anisette server chosen in the settings; empty for the default one.
    func anisetteServer() -> String {
        defaults.string(forKey: DefaultsKey.anisetteServer) ?? ""
    }

    /// Chooses the Anisette server. Returns false if the address is not
    /// valid.
    @discardableResult
    func setAnisetteServer(_ server: String) -> Bool {
        var server = server.trimmingCharacters(in: .whitespaces)
        while server.hasSuffix("/") { server.removeLast() }
        do {
            backend = try Self.backend(server: server, secrets: secrets)
            defaults.set(server.isEmpty ? nil : server,
                         forKey: DefaultsKey.anisetteServer)
            return true
        } catch {
            presentedError = PresentedError(
                title: String(localized: "The Anisette server could not be changed."),
                error: error
            )
            return false
        }
    }

    /// Forgets the Anisette identity of this Mac: Apple then expires the
    /// sessions of every account.
    func resetAnisetteData() {
        do {
            try secrets.removeAnisetteIdentity()
            backend = try Self.backend(
                server: anisetteServer(),
                secrets: secrets
            )
        } catch {
            presentedError = PresentedError(
                title: String(localized: "The Anisette data could not be reset."),
                error: error
            )
        }
    }

    func removePairingRecords() {
        do {
            try secrets.removePairingRecords()
        } catch {
            presentedError = PresentedError(
                title: String(localized: "The pairing records could not be removed."),
                error: error
            )
        }
    }

    private static func backend(
        server: String?,
        secrets: SecretStore
    ) throws -> Backend {
        try Backend(
            anisetteServer: server,
            locale: AppLanguage.appleLocale,
            identities: secrets
        )
    }
}

extension Logger {
    static let accounts = Logger(
        subsystem: "fr.harrycow.Sideroad",
        category: "accounts"
    )
}
