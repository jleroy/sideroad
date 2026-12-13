import SwiftUI

struct ContentView: View {
    var body: some View {
        ContentUnavailableView(
            "Sideroad",
            systemImage: "iphone.and.arrow.forward.inward",
            description: Text(verbatim: dataDirectory())
        )
        .frame(minWidth: 600, minHeight: 400)
    }
}

#Preview {
    ContentView()
}
