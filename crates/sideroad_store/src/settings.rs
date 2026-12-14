use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use sideroad_core::Error;

/// App settings, saved in `settings.json` apart from the accounts.
#[derive(Debug, Serialize, Deserialize, Default, Clone)]
pub struct Settings {
    /// Address of the anisette server; `None` for the default one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    anisette_server: Option<String>,
    #[serde(skip)]
    path: PathBuf,
}

impl Settings {
    /// Loads the settings, or the default ones if the file doesn't exist.
    pub fn load_sync(path: &Path) -> Result<Self, Error> {
        let mut settings: Self = if path.exists() {
            serde_json::from_str(&std::fs::read_to_string(path)?)?
        } else {
            Self::default()
        };
        settings.path = path.to_path_buf();
        Ok(settings)
    }

    pub fn save_sync(&self) -> Result<(), Error> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&self.path, serde_json::to_string_pretty(self)?)?;
        Ok(())
    }

    pub fn anisette_server(&self) -> Option<&str> {
        self.anisette_server.as_deref()
    }

    pub fn set_anisette_server_sync(&mut self, server: Option<String>) -> Result<(), Error> {
        self.anisette_server = server;
        self.save_sync()
    }
}
