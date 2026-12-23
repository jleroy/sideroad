import SwiftUI

struct SideroadApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate

    init() {
        initialize()
    }

    var body: some Scene {
        Window("Sideroad", id: "main") {
            ContentView()
                .environment(appDelegate.model)
                .environment(appDelegate.accounts)
                .environment(appDelegate.profiles)
        }
        .defaultSize(width: 860, height: 635)
        .defaultPosition(.center)
        .commands {
            CommandGroup(replacing: .newItem) {
                Button("Open…") {
                    appDelegate.model.isImporterPresented = true
                }
                .keyboardShortcut("o")
            }
            CommandMenu("Device") {
                Button("Pairing File…") {
                    appDelegate.model.showPairing()
                }
                .disabled(!appDelegate.model.canShowPairing)
                Button("Trust This Mac…") {
                    appDelegate.model.trustSelectedDevice()
                }
                .disabled(!appDelegate.model.canTrustSelectedDevice)
            }
        }

        Settings {
            SettingsView()
                .environment(appDelegate.model)
                .environment(appDelegate.accounts)
                .environment(appDelegate.profiles)
        }
    }
}
