import SwiftUI
import UniformTypeIdentifiers

struct ContentView: View {
    @Environment(AppModel.self) private var model
    @Environment(AccountsModel.self) private var accounts
    @Environment(\.openSettings) private var openSettings

    var body: some View {
        @Bindable var model = model
        @Bindable var accounts = accounts

        NavigationSplitView {
            DeviceSidebar()
                .navigationSplitViewColumnWidth(min: 180, ideal: 220)
        } detail: {
            if let device = model.selectedDevice {
                DeviceDetailView(device: device)
            } else {
                ContentUnavailableView(
                    "No Device Selected",
                    systemImage: "iphone.slash",
                    description: Text("Connect an iPhone or iPad to this Mac with a cable, or trust it over Wi‑Fi.")
                )
            }
        }
        .frame(minWidth: 680, minHeight: 420)
        .fileImporter(
            isPresented: $model.isImporterPresented,
            allowedContentTypes: UTType.appPackages
        ) { result in
            if case .success(let url) = result {
                model.open(url)
            }
        }
        .sheet(isPresented: $model.isPairingPresented) {
            if let device = model.selectedDevice {
                PairingSheet(device: device, records: accounts.secrets)
            }
        }
        .sheet(item: $model.deviceToTrust) { device in
            TrustSheet(device: device)
        }
        .alert(
            model.presentedError?.title ?? "",
            isPresented: Binding(
                get: { model.presentedError != nil },
                set: { if !$0 { model.presentedError = nil } }
            ),
            presenting: model.presentedError
        ) { _ in
            Button("OK") {}
        } message: { error in
            Text(error.message)
        }
        .alert("The Anisette data has been reset.", isPresented: $accounts.showsAnisetteResetNotice) {
            Button("Show Accounts") {
                accounts.showsAccountsSettings = true
                openSettings()
            }
            Button("OK", role: .cancel) {}
        } message: {
            Text("Please sign in again to your Apple Accounts.")
        }
    }
}
