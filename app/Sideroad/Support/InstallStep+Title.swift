import Foundation

extension InstallStep {
    /// Such as "Signing the app…", shown while it runs.
    var title: LocalizedStringResource {
        switch self {
        case .checkingAccount: "Checking the Apple Account…"
        case .registeringDevice: "Registering the device…"
        case .extracting: "Extracting the app…"
        case .signing: "Signing the app…"
        case .sending: "Sending the app to the device…"
        case .installing: "Installing the app…"
        case .exporting: "Writing the .ipa file…"
        case .finished: "Done"
        }
    }

    /// Why the step can't be canceled, if it can't: the last steps.
    var cannotCancel: LocalizedStringResource? {
        switch self {
        case .installing:
            "The app is being installed. This last step can’t be canceled."
        case .exporting:
            "The .ipa file is being written. This last step can’t be canceled."
        default: nil
        }
    }
}

extension Transfer {
    /// Such as "Sending the app to the device… 12 MB of 300 MB".
    var title: String {
        let size = { (bytes: UInt64) in
            Int64(clamping: bytes).formatted(.byteCount(style: .file))
        }
        return String(localized: "Sending the app to the device… \(size(sent)) of \(size(total))")
    }
}
