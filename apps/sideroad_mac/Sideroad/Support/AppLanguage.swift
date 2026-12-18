import AppKit

/// Language of the app, chosen in the settings instead of the system language.
///
/// The choice is saved in the app's `AppleLanguages` default, which macOS
/// reads when the app opens: changing it requires a restart.
enum AppLanguage {
    private static let key = "AppleLanguages"

    /// Codes of the languages the app is translated into, such as "fr".
    static let supported: [String] = Bundle.main.localizations
        .filter { $0 != "Base" }
        .sorted { displayName(of: $0).localizedStandardCompare(displayName(of: $1)) == .orderedAscending }

    /// Chosen language, or `nil` for the system language.
    static var selected: String? {
        get {
            let domain = UserDefaults.standard.persistentDomain(forName: Bundle.main.bundleIdentifier ?? "")
            return (domain?[key] as? [String])?.first
        }
        set {
            if let newValue {
                UserDefaults.standard.set([newValue], forKey: key)
            } else {
                UserDefaults.standard.removeObject(forKey: key)
            }
        }
    }

    /// Language chosen when the app opened.
    static let selectedAtLaunch = selected

    /// Locale sent to Apple, such as "fr_FR", so that Apple writes its messages
    /// in the app's language: the language of the app, with the region of the
    /// system.
    static var appleLocale: String {
        let language = Bundle.main.preferredLocalizations.first { $0 != "Base" } ?? "en"
        guard let region = Locale.current.region?.identifier else { return language }
        return "\(language)_\(region)"
    }

    /// Name of the language in itself, such as "Français".
    static func displayName(of code: String) -> String {
        let locale = Locale(identifier: code)
        return locale.localizedString(forLanguageCode: code)?.capitalized(with: locale) ?? code
    }

    /// Quits the app and opens it again once it has quit.
    @MainActor
    static func relaunch() {
        let process = Process()
        process.executableURL = URL(filePath: "/bin/sh")
        process.arguments = [
            "-c",
            "while kill -0 \(ProcessInfo.processInfo.processIdentifier) 2>/dev/null; do sleep 0.1; done; /usr/bin/open \"$0\"",
            Bundle.main.bundlePath,
        ]
        do {
            try process.run()
            NSApp.terminate(nil)
        } catch {
            NSSound.beep()
        }
    }
}
