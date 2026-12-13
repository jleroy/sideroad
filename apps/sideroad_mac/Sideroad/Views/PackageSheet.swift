import SwiftUI

/// Signing options of an opened app.
struct PackageSheet: View {
    @Environment(\.dismiss) private var dismiss
    let opened: OpenedPackage

    var body: some View {
        VStack(spacing: 0) {
            PackageHeader(opened: opened)
                .padding(20)
            Divider()
            HStack {
                Spacer()
                Button("Cancel", role: .cancel) {
                    dismiss()
                }
                .keyboardShortcut(.cancelAction)
            }
            .padding(20)
        }
        .frame(width: 480)
    }
}

/// Icon, name, version and identifier of the app.
struct PackageHeader: View {
    let opened: OpenedPackage

    var body: some View {
        HStack(spacing: 14) {
            Group {
                if let icon = opened.icon {
                    Image(nsImage: icon)
                        .resizable()
                } else {
                    Image(systemName: "app.dashed")
                        .resizable()
                        .foregroundStyle(.secondary)
                }
            }
            .frame(width: 64, height: 64)
            .clipShape(.rect(cornerRadius: 14))

            VStack(alignment: .leading, spacing: 2) {
                Text(opened.info.name)
                    .font(.title2)
                    .fontWeight(.semibold)
                Text(opened.info.bundleIdentifier)
                    .foregroundStyle(.secondary)
                    .textSelection(.enabled)
                if !opened.info.version.isEmpty {
                    Text("Version \(opened.info.version)")
                        .foregroundStyle(.secondary)
                }
            }
            Spacer()
        }
    }
}
