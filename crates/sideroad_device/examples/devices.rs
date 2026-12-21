//! Lists the connected devices, their details and the apps that take a
//! pairing file. Only reads.
//!
//! ```
//! cargo run -p sideroad_device --example devices
//! ```

use sideroad_device::{Usbmuxd, mac, pairing};

#[tokio::main]
async fn main() {
    println!("This Mac: {:?}", mac::udid().map(|udid| udid.0));
    let connections = Usbmuxd::system().connections().await.unwrap();
    for device in connections {
        println!("{} ({:?})", device.udid, device.connection);
        match device.info().await {
            Ok(info) => println!("  {info:?}"),
            Err(error) => println!("  {error}"),
        }
        match pairing::installed_apps(&device).await {
            Ok(apps) => {
                for app in apps {
                    let icon = app.icon_png.map_or(0, |icon| icon.len());
                    println!(
                        "  {} {} (icon: {icon} bytes)",
                        app.app.name(),
                        app.bundle_identifier
                    );
                }
            }
            Err(error) => println!("  {error}"),
        }
    }
}
