import SwiftUI

@main
struct SideroadApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate

    init() {
        initialize()
    }

    var body: some Scene {
        Window("Sideroad", id: "main") {
            ContentView()
                .environment(appDelegate.model)
        }
        .defaultSize(width: 860, height: 590)
        .defaultPosition(.center)
        .commands {
            CommandGroup(replacing: .newItem) {
                Button("Open…") {
                    appDelegate.model.isImporterPresented = true
                }
                .keyboardShortcut("o")
            }
        }
    }
}
