//! Provisions a throwaway identity and prints the length of the headers.
//! No Apple Account is used.
//!
//! ```sh
//! ANISETTE_SERVER=https://… cargo run -p sideroad_auth --example anisette
//! ```

use std::sync::{Arc, Mutex};

use sideroad_auth::{Anisette, Identity, IdentityStore, Locale};

/// Keeps the identity in memory only.
#[derive(Default)]
struct Throwaway(Mutex<Option<Identity>>);

impl IdentityStore for Throwaway {
    fn identity(&self) -> Option<Identity> {
        self.0.lock().ok()?.clone()
    }

    fn save_identity(&self, identity: &Identity) {
        if let Ok(mut saved) = self.0.lock() {
            *saved = Some(identity.clone());
        }
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let server = std::env::var("ANISETTE_SERVER").ok();
    let anisette = Anisette::new(
        sideroad_auth::http_client()?,
        server.as_deref(),
        Arc::new(Throwaway::default()),
    )?;
    let headers = anisette.headers().await?;
    // The values identify the machine: print their length only.
    for (name, value) in headers.machine(&Locale::default()) {
        println!("{name}: {} characters", value.len());
    }
    println!("Client: {}", headers.client_info);
    Ok(())
}
