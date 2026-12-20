import AppKit
import Observation
import UniformTypeIdentifiers

/// Apple Accounts saved on this Mac, shared by the main window and the
/// settings.
@MainActor
@Observable
final class AccountsModel {
    private(set) var accounts: [AccountInfo] = []
    /// Identifier of the account shown in the settings.
    var selectedID: String?
    /// Whether the sign-in sheet is shown in the settings.
    var isSigningIn = false
    /// Address filled in the sign-in sheet when it opens.
    var signInEmail = ""

    /// Accounts whose teams are being asked to Apple.
    private(set) var refreshingTeams: Set<String> = []
    /// Accounts saved before the teams were, refreshed once automatically.
    private var refreshedMissingTeams: Set<String> = []

    /// Team whose certificate is being exported.
    private(set) var exportingTeamID: String?

    var presentedError: PresentedError?

    var selectedAccount: AccountInfo? {
        accounts.first { $0.id == selectedID }
    }

    /// Account used to sign apps.
    var signingAccount: AccountInfo? {
        accounts.first(where: \.isSelected)
    }

    init() {
        reload()
    }

    func reload() {
        do {
            accounts = try Sideroad.accounts()
        } catch {
            presentedError = PresentedError(
                title: String(localized: "The accounts could not be loaded."),
                error: error
            )
        }
        if selectedAccount == nil {
            selectedID = (signingAccount ?? accounts.first)?.id
        }
        for account in accounts where account.teams.isEmpty
            && !refreshedMissingTeams.contains(account.id)
        {
            refreshedMissingTeams.insert(account.id)
            Task { await refreshTeams(of: account) }
        }
    }

    // MARK: Accounts

    func remove(_ account: AccountInfo) {
        perform(String(localized: "The account could not be removed.")) {
            try removeAccount(accountId: account.id)
        }
        if selectedID == account.id {
            selectedID = (signingAccount ?? accounts.first)?.id
        }
    }

    /// Opens the sign-in sheet for an account whose session expired.
    func signInAgain(_ email: String) {
        presentedTeamList = nil
        signInEmail = email
        isSigningIn = true
    }

    /// Shows the account once signed in.
    func didSignIn(_ account: AccountInfo) {
        reload()
        selectedID = account.id
    }

    // MARK: Teams

    /// Team used to sign apps with the account: the chosen one, or else the
    /// first team.
    func teamID(of account: AccountInfo) -> String? {
        account.selectedTeamId.isEmpty ? account.teams.first?.id : account.selectedTeamId
    }

    /// Signs apps with this team.
    func selectTeam(_ teamID: String, of account: AccountInfo) throws {
        defer { reload() }
        try Sideroad.selectTeam(accountId: account.id, teamId: teamID)
    }

    /// Asks Apple for the teams of the account.
    func refreshTeams(of account: AccountInfo) async {
        guard !refreshingTeams.contains(account.id) else { return }
        refreshingTeams.insert(account.id)
        defer { refreshingTeams.remove(account.id) }
        do {
            _ = try await Sideroad.refreshTeams(accountId: account.id)
            reload()
        } catch {
            presentedError = PresentedError(
                title: String(localized: "The teams of “\(account.email)” could not be refreshed."),
                error: error
            )
        }
    }

    // MARK: App IDs, devices and certificates

    /// List of a team shown in a sheet of the settings.
    struct TeamList: Identifiable {
        enum Kind {
            case appIDs, devices, certificates
        }

        let kind: Kind
        let team: TeamInfo
        let account: AccountInfo

        var id: String {
            "\(kind)/\(account.id)/\(team.id)"
        }
    }

    /// Sheet shown in the settings, which then presents the errors itself.
    var presentedTeamList: TeamList?

    /// Shows a list of the team used for signing in the settings.
    func showSigningTeamList(_ kind: TeamList.Kind) {
        guard let account = signingAccount else { return }
        selectedID = account.id
        let teamID = teamID(of: account)
        if let team = account.teams.first(where: { $0.id == teamID }) {
            presentedTeamList = TeamList(kind: kind, team: team, account: account)
        }
    }

    /// Lists that could not be loaded, by kind and `teamKey`.
    private var failedLists: Set<String> = []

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
    private(set) var appIDs: [String: [AppIdInfo]] = [:]
    private(set) var loadingAppIDs: Set<String> = []

    /// Key of a team in `appIDs` and `devices`.
    func teamKey(_ team: TeamInfo, of account: AccountInfo) -> String {
        "\(account.id)/\(team.id)"
    }

    /// Asks Apple for the App IDs of the team, unless they are loaded and
    /// `reload` is false.
    func loadAppIDs(of team: TeamInfo, account: AccountInfo, reload: Bool = false) async {
        let key = teamKey(team, of: account)
        guard reload || appIDs[key] == nil, !loadingAppIDs.contains(key) else { return }
        loadingAppIDs.insert(key)
        defer { loadingAppIDs.remove(key) }
        setLoadingFailed(false, .appIDs, key: key)
        do {
            appIDs[key] = try await Sideroad.appIds(accountId: account.id, teamId: team.id)
        } catch {
            setLoadingFailed(true, .appIDs, key: key)
            presentedError = PresentedError(
                title: String(localized: "The App IDs of “\(team.name)” could not be loaded."),
                error: error
            )
        }
    }

    func deleteAppID(_ appID: AppIdInfo, of team: TeamInfo, account: AccountInfo) async {
        let key = teamKey(team, of: account)
        loadingAppIDs.insert(key)
        do {
            try await Sideroad.deleteAppId(accountId: account.id, teamId: team.id, appId: appID.id)
        } catch {
            presentedError = PresentedError(
                title: String(localized: "The App ID “\(appID.name)” could not be deleted."),
                error: error
            )
        }
        loadingAppIDs.remove(key)
        await loadAppIDs(of: team, account: account, reload: true)
    }

    // MARK: Devices

    /// Devices registered by each team, by `teamKey`; `nil` until loaded.
    private(set) var devices: [String: [RegisteredDevice]] = [:]
    private(set) var loadingDevices: Set<String> = []

    /// Asks Apple for the devices registered by the team, unless they are
    /// loaded and `reload` is false.
    func loadDevices(of team: TeamInfo, account: AccountInfo, reload: Bool = false) async {
        let key = teamKey(team, of: account)
        guard reload || devices[key] == nil, !loadingDevices.contains(key) else { return }
        loadingDevices.insert(key)
        defer { loadingDevices.remove(key) }
        setLoadingFailed(false, .devices, key: key)
        do {
            devices[key] = try await registeredDevices(accountId: account.id, teamId: team.id)
        } catch {
            setLoadingFailed(true, .devices, key: key)
            presentedError = PresentedError(
                title: String(localized: "The devices of “\(team.name)” could not be loaded."),
                error: error
            )
        }
    }

    // MARK: Certificates

    /// Development certificates of each team, by `teamKey`; `nil` until
    /// loaded.
    private(set) var certificates: [String: [CertificateInfo]] = [:]
    private(set) var loadingCertificates: Set<String> = []

    /// Asks Apple for the development certificates of the team, unless they
    /// are loaded and `reload` is false.
    func loadCertificates(of team: TeamInfo, account: AccountInfo, reload: Bool = false) async {
        let key = teamKey(team, of: account)
        guard reload || certificates[key] == nil, !loadingCertificates.contains(key) else { return }
        loadingCertificates.insert(key)
        defer { loadingCertificates.remove(key) }
        setLoadingFailed(false, .certificates, key: key)
        do {
            certificates[key] = try await Sideroad.certificates(accountId: account.id, teamId: team.id)
        } catch {
            setLoadingFailed(true, .certificates, key: key)
            presentedError = PresentedError(
                title: String(localized: "The certificates of “\(team.name)” could not be loaded."),
                error: error
            )
        }
    }

    func revokeCertificate(_ certificate: CertificateInfo, of team: TeamInfo, account: AccountInfo) async {
        let key = teamKey(team, of: account)
        loadingCertificates.insert(key)
        do {
            try await Sideroad.revokeCertificate(accountId: account.id, teamId: team.id, id: certificate.id)
        } catch {
            presentedError = PresentedError(
                title: String(localized: "The certificate could not be revoked."),
                error: error
            )
        }
        loadingCertificates.remove(key)
        await loadCertificates(of: team, account: account, reload: true)
    }

    /// Asks where to save the certificate of the team, then exports it.
    func exportCertificate(of team: TeamInfo, account: AccountInfo) {
        guard exportingTeamID == nil else { return }

        let panel = NSSavePanel()
        panel.allowedContentTypes = [.pkcs12]
        panel.nameFieldStringValue = "\(account.email) \(team.id).p12"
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
                let data = try await Sideroad.exportCertificate(accountId: account.id, teamId: team.id)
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
                    error: error
                )
            }
        }
    }

    // MARK: Anisette

    /// Anisette server chosen in the settings; empty for the default one.
    func anisetteServer() -> String {
        (try? Sideroad.anisetteServer()) ?? ""
    }

    /// Chooses the anisette server. Returns false if the address is not valid.
    @discardableResult
    func setAnisetteServer(_ server: String) -> Bool {
        do {
            try Sideroad.setAnisetteServer(server: server)
            return true
        } catch {
            presentedError = PresentedError(
                title: String(localized: "The Anisette server could not be changed."),
                error: error
            )
            return false
        }
    }

    func resetAnisetteData() {
        perform(String(localized: "The Anisette data could not be reset.")) {
            try Sideroad.resetAnisetteData()
        }
    }

    /// Runs an action that changes the saved accounts, then reloads them.
    private func perform(_ failureTitle: String, _ action: () throws -> Void) {
        do {
            try action()
        } catch {
            presentedError = PresentedError(title: failureTitle, error: error)
        }
        reload()
    }
}
