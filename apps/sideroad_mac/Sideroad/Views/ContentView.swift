import SwiftUI
import UniformTypeIdentifiers

struct ContentView: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        @Bindable var model = model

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
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                Button("Open App", systemImage: "plus") {
                    model.isImporterPresented = true
                }
                .help("Open an .ipa or .tipa file to sign")
                .disabled(model.isOpeningPackage)
            }
        }
        .fileImporter(
            isPresented: $model.isImporterPresented,
            allowedContentTypes: UTType.appPackages
        ) { result in
            if case .success(let url) = result {
                model.open(url)
            }
        }
        .sheet(item: $model.openedPackage) { opened in
            PackageSheet(opened: opened)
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
    }
}

#Preview {
    ContentView()
        .environment(AppModel.preview())
}
