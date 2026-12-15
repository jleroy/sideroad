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

    init(title: String, message: String) {
        self.title = title
        self.message = message
        self.needsAccount = false
        self.showsAppIDs = false
    }

    /// `suggestion` follows the description of the error, after a blank line.
    init(title: String, error: any Error, suggestion: String? = nil) {
        self.title = title
        let message = Self.message(for: error)
        self.message = suggestion.map { "\(message)\n\n\($0)" } ?? message
        self.needsAccount = (error as? SideroadError) == .NoAccount
        if case .AppIdLimitReached = error as? SideroadError {
            self.showsAppIDs = true
        } else {
            self.showsAppIDs = false
        }
    }

    private static func message(for error: any Error) -> String {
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
        case .AccountNotFound:
            return String(localized: "The Apple Account was not found.")
        case .Failed(let message):
            return message
        }
    }
}
