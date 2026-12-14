//! Where things live on disk, matching the Electron app's locations.

use std::path::{MAIN_SEPARATOR, PathBuf};

use webeep_core::i18n::Language;

/// Overrides the data folder (used by tests and for running a second, isolated copy).
pub const DATA_DIR_ENV: &str = "WEBEEP_SYNC_DATA_DIR";

/// Electron's `app.getPath("userData")` for product name "WeBeep Sync":
/// `~/Library/Application Support/WeBeep Sync`, `%APPDATA%\WeBeep Sync`,
/// `~/.config/WeBeep Sync`.
#[must_use]
pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os(DATA_DIR_ENV) {
        return PathBuf::from(dir);
    }
    directories::BaseDirs::new()
        .map(|dirs| dirs.config_dir().join("WeBeep Sync"))
        .unwrap_or_else(|| PathBuf::from(".webeep-sync"))
}

/// `<Documents>/WeBeep Sync/`, with the trailing separator the original stored.
#[must_use]
pub fn default_download_path() -> String {
    let documents = directories::UserDirs::new()
        .and_then(|dirs| dirs.document_dir().map(PathBuf::from))
        .or_else(|| directories::BaseDirs::new().map(|d| d.home_dir().join("Documents")))
        .unwrap_or_else(|| PathBuf::from("."));
    format!(
        "{}{MAIN_SEPARATOR}",
        documents.join("WeBeep Sync").display()
    )
}

/// Italian when the system region is Italy, as `app.getLocaleCountryCode()` decided.
#[must_use]
pub fn default_language() -> Language {
    let locale = sys_locale::get_locale();
    let country = locale
        .as_deref()
        .and_then(|l| l.split(['-', '_']).nth(1))
        .map(|c| c.split('.').next().unwrap_or(c));
    Language::from_country_code(country)
}
