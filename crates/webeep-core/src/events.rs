//! What the engine tells the UI. Replaces the Electron IPC channels the main process
//! pushed to the renderer (`is-logged`, `courses`, `syncing`, `download-state`, ...).

use std::sync::Arc;

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::moodle::{Course, MoodleNotification};

/// Phase of a running sync. Port of `DownloadState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DownloadState {
    Idle,
    FetchingCourses,
    FetchingFiles,
    Downloading,
}

/// How a sync ended. Port of `SyncResult` (minus `alreadySyncing`, which the original
/// declared but never produced).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SyncResult {
    Success,
    Stopped,
    NetworkError,
    FsError,
    UnknownError,
}

/// A file a sync wrote to disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewFile {
    pub filename: String,
    pub absolute_path: std::path::PathBuf,
    pub filesize: u64,
    /// The file existed and was replaced by a newer version.
    pub updated: bool,
}

/// New files grouped by course name, in the order they finished downloading.
pub type NewFilesList = IndexMap<String, Vec<NewFile>>;

/// Something the UI may want to react to.
#[derive(Debug, Clone)]
pub enum CoreEvent {
    /// A login completed and a token is available.
    LoggedIn,
    /// The token was removed (logout, or a login window closed before completing).
    LoggedOut,
    Username(String),
    /// Whether the last API call reached the server.
    Connection(bool),
    Courses(Vec<Course>),
    Notifications(Vec<MoodleNotification>),
    SyncStarted,
    SyncState(DownloadState),
    SyncFinished(SyncResult),
    NewFiles(NewFilesList),
}

/// Receives engine events. Called from runtime worker threads, so it must be cheap and
/// never block: forward the event to the UI thread and return.
pub type EventSink = Arc<dyn Fn(CoreEvent) + Send + Sync>;
