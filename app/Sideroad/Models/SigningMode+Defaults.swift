import Foundation

extension SigningMode {
    /// Key of the method preselected to sign apps, in the user defaults.
    static let defaultsKey = "defaultSigningMode"

    /// Name of the method in the user defaults.
    var storageName: String {
        switch self {
        case .appleAccount: "appleAccount"
        case .profile: "profile"
        case .adHoc: "adHoc"
        case .unsigned: "unsigned"
        case .unmodified: "unmodified"
        }
    }

    init?(storageName: String) {
        let modes: [SigningMode] = [.appleAccount, .profile, .adHoc, .unsigned, .unmodified]
        guard let mode = modes.first(where: { $0.storageName == storageName }) else {
            return nil
        }
        self = mode
    }

    /// The method chosen in the settings to sign apps, the Apple Account
    /// if none is.
    static var preferred: SigningMode {
        UserDefaults.standard.string(forKey: defaultsKey)
            .flatMap(SigningMode.init(storageName:)) ?? .appleAccount
    }
}
