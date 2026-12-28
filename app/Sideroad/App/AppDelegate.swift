import AppKit

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    let model = AppModel()
    let accounts = AccountsModel()
    let profiles: ProfilesModel

    override init() {
        profiles = ProfilesModel(secrets: accounts.secrets)
        super.init()
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        model.startMonitoringDevices()
        Task { await accounts.refreshExpiredTeams() }
    }

    /// Apps opened from the Finder ("Open With", or dropped on the Dock icon).
    func application(_ application: NSApplication, open urls: [URL]) {
        if let url = urls.first(where: \.isAppPackage) {
            model.open(url)
        }
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        true
    }
}
