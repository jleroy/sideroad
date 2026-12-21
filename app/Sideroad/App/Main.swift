import SwiftUI

/// Opens the app, or runs a command when launched as `sideroad` or with a
/// command such as `devices`.
@main
enum Main {
    static func main() {
        if SideroadCommand.isRequested(by: CommandLine.arguments) {
            SideroadCommand.runAndExit()
        }
        SideroadApp.main()
    }
}
