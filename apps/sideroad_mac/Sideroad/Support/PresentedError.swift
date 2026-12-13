import Foundation

/// An error shown to the user in an alert.
struct PresentedError: Identifiable {
    let id = UUID()
    let title: String
    let message: String

    init(title: String, message: String) {
        self.title = title
        self.message = message
    }

    init(title: String, error: any Error) {
        self.title = title
        self.message = Self.message(for: error)
    }

    private static func message(for error: any Error) -> String {
        guard let error = error as? SideroadError else {
            return error.localizedDescription
        }
        switch error {
        case .Cancelled:
            return String(localized: "The operation was cancelled.")
        case .DeviceNotFound:
            return String(localized: "The device is no longer connected.")
        case .AccountNotFound:
            return String(localized: "The Apple Account was not found.")
        case .Failed(let message):
            return message
        }
    }
}
