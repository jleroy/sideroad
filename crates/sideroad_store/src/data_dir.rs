use std::{env, fs, path::PathBuf};

/// Name of the data directory, in `~/Library/Application Support`.
const DATA_DIR_NAME: &str = "Sideroad";

/// Returns the directory holding the data shared by the app and the CLI
/// (accounts, keys, certificates…), creating it if needed.
pub fn get_data_path() -> PathBuf {
    let dir = PathBuf::from(env::var("HOME").expect("HOME is not set"))
        .join("Library")
        .join("Application Support")
        .join(DATA_DIR_NAME);

    fs::create_dir_all(&dir).ok();

    dir
}
