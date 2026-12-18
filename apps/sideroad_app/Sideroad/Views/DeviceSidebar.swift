import SwiftUI

struct DeviceSidebar: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        @Bindable var model = model

        List(selection: $model.selectedDeviceID) {
            if let mac = model.thisMac {
                Section("This Mac") {
                    DeviceRow(device: mac)
                        .tag(mac.udid)
                }
            }
            Section("Devices") {
                ForEach(model.connectedDevices, id: \.udid) { device in
                    DeviceRow(device: device)
                        .tag(device.udid)
                        .contextMenu {
                            Button("Pairing File…") {
                                model.selectedDeviceID = device.udid
                                model.showPairing()
                            }
                            .disabled(model.isWorking || !device.supportsPairingFiles)
                            Button("Trust This Mac…") {
                                model.selectedDeviceID = device.udid
                                model.trustSelectedDevice()
                            }
                            .disabled(model.isWorking || !device.canTrustThisMac)
                        }
                }
                if model.connectedDevices.isEmpty {
                    Text("No Devices Connected")
                        .foregroundStyle(.secondary)
                        .selectionDisabled()
                }
            }
        }
        // The app is installed on the selected device: keep it until the end.
        .disabled(model.isWorking)
    }
}

private struct DeviceRow: View {
    let device: DeviceInfo

    var body: some View {
        Label {
            HStack {
                Text(device.displayName)
                    .lineLimit(1)
                Spacer()
                if device.isConnectedOverNetwork {
                    Image(systemName: "wifi")
                        .foregroundStyle(.secondary)
                        .help("Connected over Wi‑Fi")
                        .accessibilityLabel("Connected over Wi‑Fi")
                }
            }
        } icon: {
            Image(systemName: device.symbolName)
        }
    }
}
