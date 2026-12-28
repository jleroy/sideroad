import Foundation

/// An error shown to the user in an alert.
struct PresentedError: Identifiable {
    let id = UUID()
    let title: String
    let message: String
    /// No Apple Account is set up: the alert offers to open the settings.
    let needsAccount: Bool
    /// The App ID limit is reached: the alert offers to show the App IDs.
    let showsAppIDs: Bool
    /// The certificate limit is reached: the alert offers to show the
    /// certificates.
    let showsCertificates: Bool
    /// The session of this account expired: the alert offers to sign in
    /// again.
    let signInAgainEmail: String?

    init(title: String, message: String) {
        self.title = title
        self.message = message
        self.needsAccount = false
        self.showsAppIDs = false
        self.showsCertificates = false
        self.signInAgainEmail = nil
    }

    /// `suggestion` follows the description of the error, after a blank line.
    /// `account` is the account the failed operation acted on.
    init(
        title: String,
        error: any Error,
        suggestion: String? = nil,
        account: Account? = nil
    ) {
        self.title = title
        let message = Self.message(for: error, account: account)
        self.message = suggestion.map { "\(message)\n\n\($0)" } ?? message
        self.needsAccount = (error as? SideroadError) == .NoAccount
        if case .AppIdLimitReached = error as? SideroadError {
            self.showsAppIDs = true
        } else {
            self.showsAppIDs = false
        }
        if case .CertificateLimitReached = error as? SideroadError {
            self.showsCertificates = true
        } else {
            self.showsCertificates = false
        }
        if (error as? SideroadError) == .SessionExpired, let account {
            self.signInAgainEmail = account.canonicalName
        } else {
            self.signInAgainEmail = nil
        }
    }

    private static func message(
        for error: any Error,
        account: Account?
    ) -> String {
        guard let error = error as? SideroadError else {
            return error.localizedDescription
        }
        switch error {
        case .Cancelled:
            return String(localized: "The operation was canceled.")
        case .DeviceNotFound:
            return String(localized: "The device is no longer connected.")
        case .NoAccount:
            return String(localized: "Add an Apple Account in the settings first.")
        case .AppIdLimitReached(let teamID, let teamName, let nextExpiration):
            let limit = if teamID.isEmpty {
                String(localized: "Your team has registered the maximum of 10 App IDs in the last 7 days.")
            } else if let teamName, !teamName.isEmpty {
                String(localized: "The team “\(teamName) (\(teamID))” has registered the maximum of 10 App IDs in the last 7 days.")
            } else {
                String(localized: "The team \(teamID) has registered the maximum of 10 App IDs in the last 7 days.")
            }
            guard let nextExpiration else { return limit }
            let date = nextExpiration.formatted(date: .abbreviated, time: .shortened)
            return limit + " " + String(localized: "The next one expires on \(date).")
        case .CertificateLimitReached(let teamID, let teamName):
            let limit = if teamID.isEmpty {
                String(localized: "Your team has reached its limit of development certificates.")
            } else if let teamName, !teamName.isEmpty {
                String(localized: "The team “\(teamName) (\(teamID))” has reached its limit of development certificates.")
            } else {
                String(localized: "The team \(teamID) has reached its limit of development certificates.")
            }
            return limit + " " + String(localized: "Revoke a certificate that is no longer used, then try again.")
        case .SessionExpired:
            return if let name = account?.canonicalName {
                String(localized: "Your session for “\(name)” has expired. Please sign in again and try again.")
            } else {
                String(localized: "Your session has expired. Please sign in again and try again.")
            }
        case .InvalidAnisetteServer:
            return String(localized: "Enter an address that starts with https://.")
        case .NoTeam:
            return String(localized: "This Apple Account has no team.")
        case .TeamUnavailable(let teamID):
            return String(localized: "The team \(teamID) is no longer available. Choose another team.")
        case .InvalidEntitlements:
            return String(localized: "The entitlements file isn’t a valid property list.")
        case .EntitlementsNotAllowed(let entitlements):
            return entitlements.count == 1
                ? String(localized: "Your team doesn’t allow the entitlement \(entitlements[0]).")
                : String(localized: "Your team doesn’t allow these entitlements: \(entitlements.formatted(.list(type: .and))).")
        case .TrustDenied:
            return String(localized: "The device didn’t trust this Mac. Please disconnect and reconnect the cable, then try again.")
        case .DeviceLocked:
            return String(localized: "The device is locked. Please unlock it, then try again.")
        case .NoProfile:
            return String(localized: "Import a provisioning profile in the settings first.")
        case .CertificatePasswordRequired:
            return String(localized: "The certificate needs a password.")
        case .IncorrectCertificatePassword:
            return String(localized: "The certificate password is incorrect.")
        case .ProfileMismatch:
            return String(localized: "The provisioning profile doesn’t match this certificate.")
        case .ProfileExpired:
            return String(localized: "The provisioning profile has expired.")
        case .CertificateExpired:
            return String(localized: "The certificate has expired.")
        case .DeviceNotInProfile:
            return String(localized: "The provisioning profile doesn’t include this device.")
        case .PairingUnsupported:
            return String(localized: "Pairing files need iOS 17.4 or later.")
        case .PairingFileNotTaken:
            return String(localized: "This app doesn’t take a pairing file.")
        case .IncorrectPassword:
            return String(localized: "The password is incorrect.")
        case .IncorrectCredentials:
            return String(localized: "Your Apple Account or password is incorrect.")
        case .AccountLocked:
            return String(localized: "This Apple Account is locked for security reasons. Unlock it at iforgot.apple.com, then try again.")
        case .AnisetteRejected:
            return String(localized: "Apple refused the Anisette data of this Mac. Reset the Anisette data in Settings > Advanced, then try again.")
        case .AppleUnavailable:
            return String(localized: "Apple’s servers are temporarily unavailable. Please try again later.")
        case .UnsupportedSignInStep(let step):
            return String(localized: "Apple asks for a step that Sideroad doesn’t support (\(step)). Complete it at account.apple.com, then try again.")
        case .AppleAuthentication(_, let message):
            return message
        case .AnisetteServerUnreachable:
            return String(localized: "Sideroad couldn’t connect to the Anisette server. Check your Internet connection and verify the server address in Settings > Advanced.")
        case .AppleServersUnreachable:
            return String(localized: "Sideroad couldn’t connect to Apple servers. Check your Internet connection.")
        case .FreeAppLimitReached:
            return String(localized: "This device has reached the limit of 3 apps installed with a free Apple Account. Delete one of them from the device, then try again.")
        case .BundleIdentifierConflict:
            return String(localized: "An app’s extension installed on the device already uses this bundle identifier. Choose another one in “Edit…”, then try again.")
        case .MacAppExists(let name):
            return String(localized: "A Mac app named “\(name)” is already in the Applications folder. Please try again to replace it.")
        case .MacAppNotTrashed(let path):
            return String(localized: "“\(path)” could not be moved to the Trash.")
        case .Unexpected(let details):
            return String(localized: "The operation stopped unexpectedly: \(details)")
        case .Failed(let message):
            return message
        }
    }
}
