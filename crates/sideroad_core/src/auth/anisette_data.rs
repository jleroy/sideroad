use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use omnisette::anisette_headers_provider::AnisetteHeadersProvider;
use omnisette::{AnisetteConfiguration, AnisetteHeaders};
use tokio::sync::Mutex;

use crate::Error;

/// Longest wait for the anisette data, provisioning included (usually a few
/// seconds).
const TIMEOUT: Duration = Duration::from_secs(30);

const DEFAULT_USER_AGENT: &str = "akd/1.0 CFNetwork/978.0.7 Darwin/18.7.0";

#[derive(Clone)]
pub struct AnisetteData {
    pub base_headers: HashMap<String, String>,
    pub user_agent: String,
    pub generated_at: SystemTime,
    pub config: AnisetteConfiguration,
    /// Kept to refresh the data without setting up the provider again (for the
    /// remote server: its client info and the provisioning state).
    provider: Arc<Mutex<Box<dyn AnisetteHeadersProvider>>>,
}

impl fmt::Debug for AnisetteData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AnisetteData")
            .field("base_headers", &self.base_headers)
            .field("user_agent", &self.user_agent)
            .field("generated_at", &self.generated_at)
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl AnisetteData {
    pub async fn new(config: AnisetteConfiguration) -> Result<Self, Error> {
        let provider = AnisetteHeaders::get_anisette_headers_provider(config.clone())?.provider;
        Self::with_provider(config, Arc::new(Mutex::new(provider))).await
    }

    async fn with_provider(
        config: AnisetteConfiguration,
        provider: Arc<Mutex<Box<dyn AnisetteHeadersProvider>>>,
    ) -> Result<Self, Error> {
        // Without an answer, every request needing anisette data would wait forever.
        let headers = async { provider.lock().await.get_authentication_headers().await };
        let mut base_headers = tokio::time::timeout(TIMEOUT, headers)
            .await
            .map_err(|_| Error::AnisetteTimeout)??;
        let user_agent = base_headers
            .remove("User-Agent")
            .unwrap_or_else(|| DEFAULT_USER_AGENT.to_string());

        Ok(AnisetteData {
            base_headers,
            user_agent,
            generated_at: SystemTime::now(),
            config,
            provider,
        })
    }

    pub fn needs_refresh(&self) -> bool {
        let elapsed = self.generated_at.elapsed().unwrap();
        elapsed.as_secs() > 60
    }

    pub fn is_valid(&self) -> bool {
        let elapsed = self.generated_at.elapsed().unwrap();
        elapsed.as_secs() < 90
    }

    pub async fn refresh(&self) -> Result<Self, crate::Error> {
        Self::with_provider(self.config.clone(), self.provider.clone()).await
    }

    pub fn generate_headers(
        &self,
        cpd: bool,
        client_info: bool,
        app_info: bool,
    ) -> HashMap<String, String> {
        if !self.is_valid() {
            panic!("Invalid data!")
        }

        let mut headers = self.base_headers.clone();
        headers.insert("X-Apple-Locale".to_owned(), crate::locale::locale());
        let old_client_info = headers.remove("X-Mme-Client-Info");

        if client_info {
            let client_info = match old_client_info {
                Some(v) => {
                    let temp = v.as_str();

                    temp.replace(
                        temp.split('<').nth(3).unwrap().split('>').nth(0).unwrap(),
                        "com.apple.AuthKit/1 (com.apple.akd/1.0)",
                    )
                }
                None => {
                    return headers;
                }
            };
            headers.insert("X-Mme-Client-Info".to_owned(), client_info.to_owned());
        }

        if app_info {
            headers.insert(
                "X-Apple-App-Info".to_owned(),
                "com.apple.gs.xcode.auth".to_owned(),
            );
            headers.insert("X-Xcode-Version".to_owned(), "11.2 (11B41)".to_owned());
        }

        if cpd {
            headers.insert("bootstrap".to_owned(), "true".to_owned());
            headers.insert("icscrec".to_owned(), "true".to_owned());
            headers.insert("loc".to_owned(), crate::locale::locale());
            headers.insert("pbe".to_owned(), "false".to_owned());
            headers.insert("prkgen".to_owned(), "true".to_owned());
            headers.insert("svct".to_owned(), "iCloud".to_owned());
        }

        headers
    }

    pub fn to_plist(&self, cpd: bool, client_info: bool, app_info: bool) -> plist::Dictionary {
        let mut plist = plist::Dictionary::new();
        for (key, value) in self.generate_headers(cpd, client_info, app_info).iter() {
            plist.insert(key.to_owned(), plist::Value::String(value.to_owned()));
        }

        plist
    }

    pub fn get_header(&self, header: &str) -> Result<String, Error> {
        self.generate_headers(true, true, true)
            .into_iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(header))
            .map(|(_, value)| value)
            .ok_or(Error::DeveloperSessionRequestFailed)
    }
}
