//! Lists what the teams of an account hold, read-only, with the secrets
//! that the app keeps in the Keychain, read from the standard input:
//!
//! ```sh
//! security find-generic-password -s fr.harrycow.Sideroad -a secrets -w \
//!     | cargo run -p sideroad_developer --example list
//! ```
//!
//! It uses the first account, or the one whose identifier is in `ADSID`.
//! The Anisette identity of the Mac is needed: Apple binds the session to
//! it. Prints only counts and dates, never the secrets.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::Deserialize;
use sideroad_auth::{Adsid, Anisette, GsToken, Identity, IdentityStore};
use sideroad_developer::Session;

#[derive(Deserialize)]
struct Secrets {
    anisette: AnisetteSecrets,
    accounts: HashMap<String, AccountSecrets>,
}

#[derive(Deserialize)]
struct AnisetteSecrets {
    device_id: String,
    provisioning_data: String,
}

#[derive(Deserialize)]
struct AccountSecrets {
    gs_token: String,
}

/// Keeps the identity in memory: the Keychain is never written.
struct Memory(Mutex<Identity>);

impl IdentityStore for Memory {
    fn identity(&self) -> Option<Identity> {
        Some(self.0.lock().ok()?.clone())
    }

    fn save_identity(&self, _: &Identity) {
        eprintln!("Warning: the Anisette identity was provisioned again.");
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let secrets: Secrets = serde_json::from_reader(std::io::stdin())?;
    let adsid = match std::env::var("ADSID") {
        Ok(adsid) => adsid,
        Err(_) => secrets.accounts.keys().next().ok_or("No account")?.clone(),
    };
    let account = secrets.accounts.get(&adsid).ok_or("Unknown account")?;
    let identity = Identity {
        device_id: uuid::Uuid::parse_str(&secrets.anisette.device_id)?
            .into_bytes(),
        provisioning_data: BASE64
            .decode(&secrets.anisette.provisioning_data)?,
    };
    let http = sideroad_auth::http_client()?;
    let anisette = Anisette::new(
        http.clone(),
        std::env::var("ANISETTE_SERVER").ok().as_deref(),
        Arc::new(Memory(Mutex::new(identity))),
    )?;
    let session = Session::new(
        http,
        Arc::new(anisette),
        sideroad_auth::Locale::default(),
        Adsid(adsid),
        GsToken(account.gs_token.clone()),
    );

    for team in session.teams().await? {
        let free = if team.is_free { "free" } else { "paid" };
        println!("Team ({}, {free}):", team.kind);
        let app_ids = session.app_ids(&team.id).await?;
        let quota = session.app_id_quota(&team.id).await?;
        println!(
            "  {} App IDs, {} expiring, {:?} available",
            app_ids.len(),
            quota.expirations.len(),
            quota.available
        );
        let devices = session.devices(&team.id).await?;
        let expirations = session.device_expirations(&team.id).await?;
        println!(
            "  {} devices, {} expiring",
            devices.len(),
            expirations.len()
        );
        for certificate in session.certificates(&team.id).await? {
            println!(
                "  Certificate from {:?}, expires {:?}",
                certificate.machine_name,
                certificate.expiration_date(),
            );
        }
        let profiles = session.profiles(&team.id).await?;
        println!("  {} profiles", profiles.len());
        let groups = session.app_groups(&team.id).await?;
        println!("  {} app groups", groups.len());
        let capabilities = session.capabilities(&team.id).await?;
        println!("  {} capabilities", capabilities.len());
    }
    Ok(())
}
