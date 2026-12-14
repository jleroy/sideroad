import Foundation

/// An error shown to the user in an alert.
struct PresentedError: Identifiable {
    let id = UUID()
    let title: String
    let message: String
    /// No Apple Account is set up: the alert offers to open the settings.
    let needsAccount: Bool

    init(title: String, message: String) {
        self.title = title
        self.message = message
        self.needsAccount = false
    }

    /// `suggestion` follows the description of the error, after a blank line.
    init(title: String, error: any Error, suggestion: String? = nil) {
        self.title = title
        let message = Self.message(for: error)
        self.message = suggestion.map { "\(message)\n\n\($0)" } ?? message
        self.needsAccount = (error as? SideroadError) == .NoAccount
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
        case .AccountNotFound:
            return String(localized: "The Apple Account was not found.")
        case .Failed(let message):
            return message
        }
    }
}
