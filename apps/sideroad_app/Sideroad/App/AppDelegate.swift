import AppKit

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    let model = AppModel()
    let accounts = AccountsModel()

    func applicationDidFinishLaunching(_ notification: Notification) {
        model.startMonitoringDevices()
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
