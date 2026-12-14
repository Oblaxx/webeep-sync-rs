//! `store.json`: settings and persisted state, file-compatible with the Electron app.
//!
//! Port of `src/modules/store.ts`. The file lives in the same folder Electron used
//! (`<config dir>/WeBeep Sync/store.json`), so an existing installation keeps its
//! settings, course folder names and sync choices.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::i18n::Language;

/// Bumped when a breaking change to the file layout needs a migration in [`migrate`].
pub const CURRENT_MANIFEST_VERSION: u32 = 2;

/// Default autosync interval: two hours, in milliseconds.
pub const DEFAULT_AUTOSYNC_INTERVAL_MS: i64 = 2 * 60 * 60 * 1000;

/// The colour scheme the user picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemeSource {
    #[default]
    System,
    Light,
    Dark,
}

/// User settings, see the Settings page of the app for what each one does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub sync_new_courses: bool,
    pub download_path: String,
    pub autosync_enabled: bool,
    /// Milliseconds between automatic syncs.
    pub autosync_interval: i64,
    pub native_theme_source: ThemeSource,
    pub keep_open_in_background: bool,
    pub tray_icon: bool,
    /// Kept for file compatibility; this build has no self-updater (see `PORTING.md`).
    pub automatic_updates: bool,
    pub open_at_login: bool,
    pub language: Language,
    pub notification_on_new_files: bool,
    pub notification_on_message: bool,
    pub max_concurrent_downloads: i64,
}

/// The environment-dependent parts of the default settings.
#[derive(Debug, Clone)]
pub struct SettingsDefaults {
    /// `<Documents>/WeBeep Sync/` in the original.
    pub download_path: String,
    pub language: Language,
}

impl Settings {
    #[must_use]
    pub fn defaults(env: &SettingsDefaults) -> Self {
        Self {
            sync_new_courses: true,
            download_path: env.download_path.clone(),
            autosync_enabled: true,
            autosync_interval: DEFAULT_AUTOSYNC_INTERVAL_MS,
            native_theme_source: ThemeSource::System,
            keep_open_in_background: true,
            tray_icon: true,
            automatic_updates: true,
            open_at_login: false,
            language: env.language,
            notification_on_new_files: true,
            notification_on_message: true,
            max_concurrent_downloads: 5,
        }
    }

    /// Overlays whatever valid keys the file has onto the defaults, like
    /// `Object.assign({}, defaultSettings, store.data.settings)`. Keys with a wrong type
    /// keep their default instead of failing the whole load.
    fn merged(defaults: &Self, stored: Option<&Value>) -> Self {
        let mut merged = serde_json::to_value(defaults).expect("settings serialize");
        if let (Some(Value::Object(stored)), Value::Object(target)) = (stored, &mut merged) {
            for (key, value) in stored {
                if value.is_null() || !target.contains_key(key) {
                    continue;
                }
                let previous = target.insert(key.clone(), value.clone());
                if serde_json::from_value::<Self>(Value::Object(target.clone())).is_err()
                    && let Some(previous) = previous
                {
                    target.insert(key.clone(), previous);
                }
            }
        }
        serde_json::from_value(merged).unwrap_or_else(|_| defaults.clone())
    }
}

/// The per-course choices the user made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoursePrefs {
    /// Folder name inside the download folder.
    pub name: String,
    pub should_sync: bool,
}

/// When a Moodle message notification was shown to the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SentNotification {
    pub sent_timestamp: i64,
}

/// State the app keeps between runs.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Persistence {
    #[serde(default, deserialize_with = "lenient_courses")]
    pub courses: BTreeMap<i64, CoursePrefs>,
    #[serde(default, deserialize_with = "lenient_map")]
    pub sent_message_notifications: BTreeMap<i64, SentNotification>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_synced: Option<i64>,
    /// Whether the first "new files" notification (which explains the feature) was shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notifications_has_been_sent: Option<bool>,
    /// Unknown keys are carried through untouched.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Any malformed course entry resets the whole map, as `checkStoreIntegrity` did.
fn lenient_courses<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<BTreeMap<i64, CoursePrefs>, D::Error> {
    let raw = Option::<Value>::deserialize(d)?;
    Ok(raw
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default())
}

fn lenient_map<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<BTreeMap<i64, SentNotification>, D::Error> {
    let raw = Option::<Value>::deserialize(d)?;
    Ok(raw
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default())
}

/// The whole content of `store.json`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreData {
    pub manifest_version: Option<u32>,
    pub settings: Settings,
    pub persistence: Persistence,
}

/// Errors reading or writing `store.json`.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("cannot write {path}")]
    Write {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("cannot read {path}")]
    Read {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

/// `store.json` loaded in memory, written back on every change.
#[derive(Debug)]
pub struct Store {
    path: PathBuf,
    data: Mutex<StoreData>,
}

impl Store {
    /// Loads the store, repairs its shape, fills in default settings, applies manifest
    /// migrations and writes the result back, like `storeIsReady` did on first call.
    ///
    /// A file that is not valid JSON is moved aside to `store.json.corrupt` and replaced
    /// with defaults; the original app failed to start in that case.
    pub fn load(path: impl Into<PathBuf>, defaults: &SettingsDefaults) -> Result<Self, StoreError> {
        let path = path.into();
        let raw: Value = match fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str(&text) {
                Ok(value) => value,
                Err(error) => {
                    tracing::warn!(%error, "store.json is not valid JSON, starting from defaults");
                    let backup = path.with_extension("json.corrupt");
                    if let Err(error) = fs::rename(&path, &backup) {
                        tracing::warn!(%error, "could not move the corrupt store aside");
                    }
                    Value::Null
                }
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound => Value::Null,
            Err(source) => return Err(StoreError::Read { path, source }),
        };

        let settings_defaults = Settings::defaults(defaults);
        let settings = Settings::merged(&settings_defaults, raw.get("settings"));
        let persistence = raw
            .get("persistence")
            .and_then(|p| serde_json::from_value(p.clone()).ok())
            .unwrap_or_default();
        let manifest_version = raw
            .get("manifestVersion")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok());

        let mut data = StoreData {
            manifest_version,
            settings,
            persistence,
        };
        migrate(&mut data);

        let store = Self {
            path,
            data: Mutex::new(data),
        };
        store.save()?;
        tracing::info!("Store initialized!");
        Ok(store)
    }

    /// Where the store lives on disk.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn lock(&self) -> MutexGuard<'_, StoreData> {
        // A panic while holding the lock cannot leave the data half-written in a way that
        // matters more than losing the app state, so recover the guard.
        self.data
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Reads from the store without writing it back.
    pub fn read<R>(&self, f: impl FnOnce(&StoreData) -> R) -> R {
        f(&self.lock())
    }

    /// Changes the store and writes it to disk.
    pub fn update<R>(&self, f: impl FnOnce(&mut StoreData) -> R) -> Result<R, StoreError> {
        let mut guard = self.lock();
        let result = f(&mut guard);
        write_file(&self.path, &guard)?;
        Ok(result)
    }

    /// Writes the current state to disk.
    pub fn save(&self) -> Result<(), StoreError> {
        let guard = self.lock();
        write_file(&self.path, &guard)
    }

    /// A copy of the current settings.
    #[must_use]
    pub fn settings(&self) -> Settings {
        self.read(|d| d.settings.clone())
    }
}

fn write_file(path: &Path, data: &StoreData) -> Result<(), StoreError> {
    let error = |source| StoreError::Write {
        path: path.to_owned(),
        source,
    };
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(error)?;
    }
    let mut json = serde_json::to_string_pretty(data).expect("store serializes");
    json.push('\n');
    let temp = path.with_extension("json.tmp");
    fs::write(&temp, json).map_err(error)?;
    fs::rename(&temp, path).map_err(error)
}

/// Port of `updateManifestVersion`.
fn migrate(data: &mut StoreData) {
    let version = data.manifest_version.unwrap_or(0);
    if version == CURRENT_MANIFEST_VERSION {
        return;
    }
    tracing::info!(
        "applying fixes for outdated manifest version: {version} / {CURRENT_MANIFEST_VERSION}"
    );

    if version < 2 {
        // leading/trailing whitespace in folder names caused all sorts of bugs
        let download_path = PathBuf::from(&data.settings.download_path);
        for (id, course) in &mut data.persistence.courses {
            let trimmed = course.name.trim().to_owned();
            if trimmed != course.name {
                let old_path = download_path.join(&course.name);
                let new_path = download_path.join(&trimmed);
                course.name = trimmed.clone();
                tracing::info!("Trimmed course {id} folder: {trimmed}");
                if let Err(error) = fs::rename(&old_path, &new_path) {
                    tracing::info!(%error, "ignoring error while trimming course {id}");
                }
            }
        }
    }

    data.manifest_version = Some(CURRENT_MANIFEST_VERSION);
    tracing::info!("manifest version updated! (now {CURRENT_MANIFEST_VERSION})");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(dir: &Path) -> SettingsDefaults {
        SettingsDefaults {
            download_path: dir.join("WeBeep Sync").to_string_lossy().into_owned(),
            language: Language::En,
        }
    }

    #[test]
    fn fresh_store_gets_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::load(dir.path().join("store.json"), &env(dir.path())).unwrap();
        let settings = store.settings();
        assert!(settings.autosync_enabled);
        assert_eq!(settings.max_concurrent_downloads, 5);
        assert_eq!(store.read(|d| d.manifest_version), Some(2));
        assert!(dir.path().join("store.json").exists());
    }

    #[test]
    fn reads_an_electron_store_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("store.json");
        fs::write(
            &path,
            r#"{
              "settings": {"autosyncInterval": 3600000, "language": "it", "maxConcurrentDownloads": "x"},
              "persistence": {
                "courses": {"12": {"name": "Analisi", "shouldSync": false}},
                "sentMessageNotifications": {"5": {"sentTimestamp": 10}},
                "lastSynced": 1700000000000,
                "futureKey": 1
              },
              "manifestVersion": 2
            }"#,
        )
        .unwrap();
        let store = Store::load(&path, &env(dir.path())).unwrap();
        store.read(|d| {
            assert_eq!(d.settings.autosync_interval, 3_600_000);
            assert_eq!(d.settings.language, Language::It);
            assert_eq!(
                d.settings.max_concurrent_downloads, 5,
                "invalid type keeps default"
            );
            assert_eq!(d.persistence.courses[&12].name, "Analisi");
            assert!(!d.persistence.courses[&12].should_sync);
            assert_eq!(d.persistence.last_synced, Some(1_700_000_000_000));
            assert_eq!(d.persistence.extra["futureKey"], 1);
        });
        let written: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(written["persistence"]["courses"]["12"]["shouldSync"], false);
        assert_eq!(written["persistence"]["futureKey"], 1);
    }

    #[test]
    fn malformed_course_entry_resets_courses() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("store.json");
        fs::write(
            &path,
            r#"{"persistence": {"courses": {"1": {"name": "A"}}}}"#,
        )
        .unwrap();
        let store = Store::load(&path, &env(dir.path())).unwrap();
        assert!(store.read(|d| d.persistence.courses.is_empty()));
    }

    #[test]
    fn migration_trims_folder_names_and_renames_folders() {
        let dir = tempfile::tempdir().unwrap();
        let downloads = dir.path().join("dl");
        fs::create_dir_all(downloads.join(" Fisica ")).unwrap();
        let path = dir.path().join("store.json");
        let json = serde_json::json!({
            "settings": {"downloadPath": downloads},
            "persistence": {"courses": {"3": {"name": " Fisica ", "shouldSync": true}}},
            "manifestVersion": 1
        });
        fs::write(&path, json.to_string()).unwrap();
        let store = Store::load(&path, &env(dir.path())).unwrap();
        assert_eq!(
            store.read(|d| d.persistence.courses[&3].name.clone()),
            "Fisica"
        );
        assert!(downloads.join("Fisica").is_dir());
    }

    #[test]
    fn corrupt_file_is_moved_aside() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("store.json");
        fs::write(&path, "{not json").unwrap();
        let store = Store::load(&path, &env(dir.path())).unwrap();
        assert!(store.settings().autosync_enabled);
        assert!(dir.path().join("store.json.corrupt").exists());
    }
}
