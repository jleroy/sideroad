import SwiftUI

struct DeviceDetailView: View {
    @Environment(AppModel.self) private var model
    let device: DeviceInfo

    var body: some View {
        VStack(alignment: .leading, spacing: 20) {
            DeviceHeader(device: device)
            DropZone()
        }
        .padding(20)
        .navigationTitle(device.displayName)
    }
}

/// Picture, name, model and system of the device.
private struct DeviceHeader: View {
    let device: DeviceInfo

    var body: some View {
        HStack(spacing: 14) {
            Group {
                if let icon = device.modelIcon {
                    Image(nsImage: icon)
                        .resizable()
                        .scaledToFit()
                } else {
                    Image(systemName: device.symbolName)
                        .resizable()
                        .scaledToFit()
                        .foregroundStyle(.secondary)
                        .padding(6)
                }
            }
            .frame(width: 64, height: 64)

            VStack(alignment: .leading, spacing: 2) {
                Text(device.displayName)
                    .font(.title2)
                    .fontWeight(.semibold)
                Text(device.summary)
                    .foregroundStyle(.secondary)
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
