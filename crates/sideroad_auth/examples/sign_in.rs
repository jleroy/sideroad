//! Signs in and asks for the token of the developer services, with a
//! throwaway Anisette identity: Apple sees a new machine.
//!
//! ```sh
//! APPLE_ID=… APPLE_PASSWORD=… cargo run -p sideroad_auth --example sign_in
//! ```
//!
//! Each run is a sign-in: too many can lock the account.

use std::io::BufRead;
use std::sync::{Arc, Mutex};

use sideroad_auth::{
    Anisette, GrandSlam, Identity, IdentityStore, Locale, SignIn,
};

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
    let username = std::env::var("APPLE_ID")?;
    let password = std::env::var("APPLE_PASSWORD")?;
    let http = sideroad_auth::http_client()?;
    let anisette = Arc::new(Anisette::new(
        http.clone(),
        std::env::var("ANISETTE_SERVER").ok().as_deref(),
        Arc::new(Throwaway::default()),
    )?);
    let grandslam = GrandSlam::new(http, anisette, Locale::default());

    let mut step = grandslam.sign_in(&username, &password).await?;
    let account = loop {
        match step {
            SignIn::Done(account) => break account,
            SignIn::NeedsCode(challenge) => {
                println!("Code ({:?}):", challenge.method);
                let mut code = String::new();
                std::io::stdin().lock().read_line(&mut code)?;
                step = challenge.submit(code.trim()).await?;
            }
        }
    };
    let token = account.gs_token().await?;
    // Never print the token or the identifier of the account.
    println!("Signed in as {:?}", account.name);
    println!("Token: {} characters", token.0.len());
    Ok(())
}
