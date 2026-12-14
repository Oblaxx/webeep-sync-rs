//! Platform-independent engine of WeBeep Sync, a Rust port of
//! <https://github.com/toto04/webeep-sync>.
//!
//! Everything that is not UI or OS integration lives here: the Moodle client, the sync
//! engine, the settings store and the translations. The desktop app (`webeep-sync`)
//! provides the login window, keychain, tray and notifications.

pub mod download;
pub mod events;
pub mod files;
pub mod i18n;
pub mod login;
pub mod moodle;
pub mod notify;
pub mod paths;
pub mod store;
pub mod util;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

pub use download::{DownloadManager, Progress};
pub use events::{CoreEvent, DownloadState, EventSink, NewFile, NewFilesList, SyncResult};
pub use login::{LoginLauncher, LoginManager, TokenStore};
pub use moodle::{Course, MoodleClient, MoodleNotification};
pub use store::{Settings, SettingsDefaults, Store, StoreError};

/// How often message notifications are refreshed in the background.
pub const NOTIFICATION_POLL_INTERVAL: Duration = Duration::from_secs(2 * 60);

/// Where the engine keeps its state and which server it talks to.
#[derive(Debug, Clone)]
pub struct CoreConfig {
    /// `store.json`.
    pub store_path: PathBuf,
    pub defaults: SettingsDefaults,
    /// `https://webeep.polimi.it` in production; a mock server in tests.
    pub base_url: String,
}

/// The engine: one per process.
#[derive(Debug, Clone)]
pub struct Core {
    pub store: Arc<Store>,
    pub login: Arc<LoginManager>,
    pub moodle: Arc<MoodleClient>,
    pub downloads: Arc<DownloadManager>,
}

/// Why a course folder could not be renamed.
#[derive(Debug, thiserror::Error)]
pub enum RenameError {
    #[error("unknown course {0}")]
    UnknownCourse(i64),
    #[error("cannot rename the course folder")]
    Folder(#[source] std::io::Error),
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl Core {
    /// Loads the store and token and builds the engine. Does not start background tasks.
    pub fn new(
        config: &CoreConfig,
        token_store: Box<dyn TokenStore>,
        launcher: Box<dyn LoginLauncher>,
        events: EventSink,
    ) -> Result<Self, StoreError> {
        let store = Arc::new(Store::load(&config.store_path, &config.defaults)?);
        let login = Arc::new(LoginManager::new(
            token_store,
            launcher,
            Arc::clone(&events),
        ));
        let moodle = Arc::new(MoodleClient::new(
            &config.base_url,
            Arc::clone(&login),
            Arc::clone(&store),
            Arc::clone(&events),
        ));
        let downloads = Arc::new(DownloadManager::new(
            Arc::clone(&moodle),
            Arc::clone(&login),
            Arc::clone(&store),
            events,
        ));
        Ok(Self {
            store,
            login,
            moodle,
            downloads,
        })
    }

    /// Starts the autosync timer and, if logged in, the notification poller. Must be called
    /// inside a Tokio runtime.
    pub fn start_background_tasks(&self) {
        tokio::spawn(download::autosync_loop(Arc::clone(&self.downloads)));

        // As in the original, polling only starts if a token existed at launch.
        if self.login.is_logged() {
            let moodle = Arc::clone(&self.moodle);
            tokio::spawn(async move {
                if moodle.fetch_user_id().await.is_err() {
                    return;
                }
                let mut ticker = tokio::time::interval(NOTIFICATION_POLL_INTERVAL);
                loop {
                    ticker.tick().await;
                    moodle.fetch_notifications().await;
                }
            });
        }
    }

    /// Renames a course folder on disk and in the store. A missing folder is not an error.
    pub fn rename_course(&self, id: i64, new_name: &str) -> Result<(), RenameError> {
        let (download_path, old_name) = self.store.read(|d| {
            (
                PathBuf::from(&d.settings.download_path),
                d.persistence.courses.get(&id).map(|c| c.name.clone()),
            )
        });
        let old_name = old_name.ok_or(RenameError::UnknownCourse(id))?;
        match std::fs::rename(download_path.join(&old_name), download_path.join(new_name)) {
            Ok(()) => tracing::debug!("Renamed course {id} to {new_name}"),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                tracing::error!(%error, "could not rename course folder {id} to {new_name}, is a file inside it open?");
                return Err(RenameError::Folder(error));
            }
        }
        self.moodle.rename_cached_course(id, new_name);
        self.store.update(|d| {
            if let Some(course) = d.persistence.courses.get_mut(&id) {
                course.name = new_name.to_owned();
            }
        })?;
        Ok(())
    }

    /// Sets whether a course is synced.
    pub fn set_should_sync(&self, id: i64, should_sync: bool) -> Result<(), StoreError> {
        self.store.update(|d| {
            if let Some(course) = d.persistence.courses.get_mut(&id) {
                course.should_sync = should_sync;
            }
        })
    }

    /// The configured download folder.
    #[must_use]
    pub fn download_path(&self) -> PathBuf {
        self.store
            .read(|d| PathBuf::from(&d.settings.download_path))
    }
}
