import SwiftUI

/// Pairs a device with this Mac again: the user taps Trust on the device.
struct TrustSheet: View {
    @Environment(\.dismiss) private var dismiss
    let device: DeviceInfo

    @State private var isPairing = false
    @State private var isPaired = false
    @State private var presentedError: PresentedError?

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            SheetHeader(
                title: "Trust This Mac on “\(device.displayName)”",
                message: "Unlock the device, then tap Trust when it asks whether to trust this computer. Do it again if the device no longer trusts this Mac."
            )

            HStack {
                if isPairing {
                    ProgressView()
                        .controlSize(.small)
                    Text("Waiting for the device…")
                        .foregroundStyle(.secondary)
                } else if isPaired {
                    Label("The device trusts this Mac.", systemImage: "checkmark.circle.fill")
                        .foregroundStyle(.secondary)
                }
                Spacer()
                if isPaired {
                    Button("Done") {
                        dismiss()
                    }
                    .keyboardShortcut(.defaultAction)
                } else {
                    Button("Cancel", role: .cancel) {
                        dismiss()
                    }
                    .keyboardShortcut(.cancelAction)
                    Button("Pair") {
                        Task { await pair() }
                    }
                    .keyboardShortcut(.defaultAction)
                    .disabled(isPairing)
                }
            }
        }
        .padding(20)
        .frame(width: 420)
        .alert(
            presentedError?.title ?? "",
            isPresented: Binding(
                get: { presentedError != nil },
                set: { if !$0 { presentedError = nil } }
            ),
            presenting: presentedError
        ) { _ in
            Button("OK") {}
        } message: { error in
            Text(error.message)
        }
    }

    private func pair() async {
        isPairing = true
        defer { isPairing = false }
        do {
            try await trustDevice(deviceId: device.id)
            isPaired = true
        } catch {
            presentedError = PresentedError(
                title: String(localized: "“\(device.displayName)” could not be paired."),
                error: error
            )
        }
    }
}
