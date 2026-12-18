import SwiftUI

struct DeviceDetailView: View {
    @Environment(AppModel.self) private var model
    let device: DeviceInfo

    var body: some View {
        Group {
            if let session = model.session {
                PackageEditor(session: session)
            } else {
                DropZone()
                    .padding(20)
            }
        }
        .navigationTitle(device.displayName)
        .navigationSubtitle(device.summary)
        .toolbar {
            if device.kind != .mac {
                ToolbarItem {
                    Button("Pairing File…", systemImage: "link") {
                        model.showPairing()
                    }
                    .disabled(!model.canShowPairing)
                    .help(device.supportsPairingFiles
                        ? "Install the pairing file of this device in its apps."
                        : "Pairing files need iOS 17.4 or later.")
                }
            }
        }
    }
}

/// Area where an app can be dropped, or chosen with the open panel.
private struct DropZone: View {
    @Environment(AppModel.self) private var model
    @State private var isTargeted = false

    var body: some View {
        VStack(spacing: 12) {
            if model.isOpeningPackage {
                ProgressView("Opening…")
            } else {
                Image(systemName: "arrow.down.app")
                    .font(.system(size: 48, weight: .light))
                    .foregroundStyle(isTargeted ? Color.accentColor : .secondary)
                    .symbolEffect(.bounce, value: isTargeted)
                Text("Drop an App Here")
                    .font(.title3)
                Text("Sign and install an .ipa or .tipa file on this device.")
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
                Button("Choose File…") {
                    model.isImporterPresented = true
                }
                .padding(.top, 4)
            }
        }
        .padding(32)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background {
            RoundedRectangle(cornerRadius: 16)
                .strokeBorder(
                    isTargeted ? Color.accentColor : Color.secondary.opacity(0.4),
                    style: StrokeStyle(lineWidth: 2, dash: [8, 6])
                )
                .background(
                    isTargeted ? Color.accentColor.opacity(0.08) : .clear,
                    in: .rect(cornerRadius: 16)
                )
        }
        .animation(.default, value: isTargeted)
        .dropDestination(for: URL.self) { urls, _ in
            guard let url = urls.first(where: \.isAppPackage) else { return false }
            model.open(url)
            return true
        } isTargeted: {
            isTargeted = $0
        }
    }
}
