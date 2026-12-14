//! The "Sync" in WeBeep Sync. Port of `src/modules/download.ts`.

use std::fs::FileTimes;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::StreamExt as _;
use futures_util::future::try_join_all;
use tokio::io::AsyncWriteExt as _;
use tokio_util::sync::CancellationToken;

use crate::events::{CoreEvent, DownloadState, EventSink, NewFile, NewFilesList, SyncResult};
use crate::files::FileInfo;
use crate::login::LoginManager;
use crate::moodle::{MoodleClient, MoodleError, OnNetworkError};
use crate::paths;
use crate::store::Store;
use crate::util::now_ms;

/// Progress of one file being downloaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileProgress {
    pub filename: String,
    pub absolute_path: PathBuf,
    pub downloaded: u64,
    pub total: u64,
}

/// Progress of the whole download phase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    pub downloaded: u64,
    pub total: u64,
    pub files: Vec<FileProgress>,
}

#[derive(Debug)]
struct Slot {
    filename: String,
    absolute_path: PathBuf,
    total: u64,
    downloaded: AtomicU64,
}

#[derive(Debug, Default)]
struct ProgressState {
    total: u64,
    completed: u64,
    current: Vec<Arc<Slot>>,
}

/// Why one file could not be downloaded.
#[derive(Debug, thiserror::Error)]
enum FileError {
    #[error("download cancelled")]
    Cancelled,
    #[error("file missing on the server")]
    NotFound,
    #[error("a folder is in the way of {0}")]
    IsADirectory(PathBuf),
    #[error("network error")]
    Network(#[source] reqwest::Error),
    #[error("server answered HTTP {0}")]
    Status(reqwest::StatusCode),
    #[error("cannot write {path}")]
    Fs {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

/// Why a sync stopped early.
#[derive(Debug, thiserror::Error)]
enum SyncError {
    #[error(transparent)]
    Moodle(#[from] MoodleError),
    #[error(transparent)]
    File(#[from] FileError),
}

impl SyncError {
    fn result(&self) -> SyncResult {
        match self {
            Self::File(FileError::Cancelled) => SyncResult::Stopped,
            Self::File(FileError::Network(_) | FileError::Status(_) | FileError::NotFound) => {
                SyncResult::NetworkError
            }
            Self::File(FileError::Fs { .. } | FileError::IsADirectory(_)) => SyncResult::FsError,
            Self::Moodle(error) if error.is_network() => SyncResult::NetworkError,
            Self::Moodle(_) => SyncResult::UnknownError,
        }
    }
}

/// Runs syncs, one at a time.
pub struct DownloadManager {
    moodle: Arc<MoodleClient>,
    login: Arc<LoginManager>,
    store: Arc<Store>,
    events: EventSink,
    http: reqwest::Client,
    syncing: AtomicBool,
    cancel: Mutex<CancellationToken>,
    progress: Mutex<ProgressState>,
    state: Mutex<DownloadState>,
}

impl std::fmt::Debug for DownloadManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DownloadManager")
            .field("syncing", &self.is_syncing())
            .finish_non_exhaustive()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl DownloadManager {
    #[must_use]
    pub fn new(
        moodle: Arc<MoodleClient>,
        login: Arc<LoginManager>,
        store: Arc<Store>,
        events: EventSink,
    ) -> Self {
        let http = reqwest::Client::builder()
            .user_agent(concat!("WeBeepSync/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(10))
            .build()
            .expect("TLS backend initializes");
        Self {
            moodle,
            login,
            store,
            events,
            http,
            syncing: AtomicBool::new(false),
            cancel: Mutex::new(CancellationToken::new()),
            progress: Mutex::new(ProgressState::default()),
            state: Mutex::new(DownloadState::Idle),
        }
    }

    #[must_use]
    pub fn is_syncing(&self) -> bool {
        self.syncing.load(Ordering::Acquire)
    }

    #[must_use]
    pub fn state(&self) -> DownloadState {
        *lock(&self.state)
    }

    fn set_state(&self, state: DownloadState) {
        *lock(&self.state) = state;
        tracing::debug!(?state, "new state");
        (self.events)(CoreEvent::SyncState(state));
    }

    /// Stops a running sync: in-flight downloads are cancelled and no new ones start.
    pub fn stop(&self) {
        lock(&self.cancel).cancel();
    }

    /// Runs a sync unless one is already running. Resolves to whether it succeeded; the
    /// detailed outcome is sent as [`CoreEvent::SyncFinished`].
    pub async fn sync(&self) -> bool {
        if self.syncing.swap(true, Ordering::AcqRel) {
            return false;
        }
        tracing::info!("started syncing");
        (self.events)(CoreEvent::SyncStarted);

        let result = self.run().await;
        tracing::info!(?result, "finished syncing");

        if result == SyncResult::Success
            && let Err(error) = self
                .store
                .update(|d| d.persistence.last_synced = Some(now_ms()))
        {
            tracing::error!(%error, "could not record the sync time");
        }
        lock(&self.progress).current.clear();
        self.syncing.store(false, Ordering::Release);
        self.set_state(DownloadState::Idle);
        (self.events)(CoreEvent::SyncFinished(result));
        result == SyncResult::Success
    }

    async fn run(&self) -> SyncResult {
        let cancel = CancellationToken::new();
        *lock(&self.cancel) = cancel.clone();
        let download_path = PathBuf::from(self.store.read(|d| d.settings.download_path.clone()));

        let files = match self.files_to_download(&download_path).await {
            Ok(files) => files,
            Err(error) => return self.failed(&error),
        };

        self.set_state(DownloadState::Downloading);
        {
            let mut progress = lock(&self.progress);
            progress.total = files.iter().map(|f| f.filesize).sum();
            progress.completed = 0;
            progress.current.clear();
        }

        let workers = usize::try_from(
            self.store
                .read(|d| d.settings.max_concurrent_downloads)
                .max(1),
        )
        .unwrap_or(1)
        .min(files.len());
        tracing::debug!("Beginning download with {workers} concurrent downloads");

        let queue = Mutex::new(files);
        let new_files = Mutex::new(NewFilesList::new());
        let outcome = try_join_all(
            (0..workers).map(|_| self.worker(&queue, &new_files, &download_path, &cancel)),
        )
        .await;

        if let Err(error) = outcome {
            cancel.cancel();
            return self.failed(&error);
        }

        let new_files = new_files
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (self.events)(CoreEvent::NewFiles(new_files));
        if cancel.is_cancelled() {
            SyncResult::Stopped
        } else {
            SyncResult::Success
        }
    }

    fn failed(&self, error: &SyncError) -> SyncResult {
        let result = error.result();
        if result == SyncResult::UnknownError {
            tracing::error!(state = ?self.state(), %error, "An unknown error occurred on a sync attempt");
        }
        result
    }

    /// One download chain: takes files off the end of the queue until it is empty.
    async fn worker(
        &self,
        queue: &Mutex<Vec<FileInfo>>,
        new_files: &Mutex<NewFilesList>,
        download_path: &Path,
        cancel: &CancellationToken,
    ) -> Result<(), SyncError> {
        loop {
            if cancel.is_cancelled() {
                return Ok(());
            }
            let Some(file) = lock(queue).pop() else {
                return Ok(());
            };
            let relative = file.relative_path();
            let absolute_path = download_path.join(paths::to_os_relative(&relative));
            let slot = Arc::new(Slot {
                filename: file.filename.clone(),
                absolute_path: absolute_path.clone(),
                total: file.filesize,
                downloaded: AtomicU64::new(0),
            });
            lock(&self.progress).current.push(Arc::clone(&slot));

            let result = tokio::select! {
                () = cancel.cancelled() => Err(FileError::Cancelled),
                result = self.download_file(&file, &slot) => result,
            };
            self.release(&slot);

            match result {
                Ok(()) => {
                    lock(new_files)
                        .entry(file.coursename.clone())
                        .or_default()
                        .push(NewFile {
                            filename: file.filename.clone(),
                            absolute_path,
                            filesize: file.filesize,
                            updated: file.updating,
                        });
                    lock(&self.progress).completed += file.filesize;
                }
                Err(FileError::NotFound) => {
                    tracing::error!("Ignored missing file (404 Not Found): {relative}");
                    let _ = tokio::fs::remove_file(&absolute_path).await;
                }
                Err(FileError::IsADirectory(path)) => {
                    // A folder sits where the file goes: remove it and requeue the file. As in
                    // the original, this chain then ends.
                    return match tokio::fs::remove_dir_all(&path).await {
                        Ok(()) => {
                            lock(queue).push(file);
                            Ok(())
                        }
                        Err(source) => {
                            tracing::error!(%source, path = %path.display(), "Error while removing a folder that shouldn't exist, delete the download folder manually");
                            Err(FileError::Fs { path, source }.into())
                        }
                    };
                }
                Err(FileError::Cancelled) => {
                    tracing::debug!("Cancelled request for file {relative}");
                    return Err(FileError::Cancelled.into());
                }
                Err(error) => {
                    if matches!(error, FileError::Fs { .. }) {
                        tracing::error!(state = ?self.state(), %error, "An error occurred while writing a file to disk");
                    }
                    return Err(error.into());
                }
            }
        }
    }

    fn release(&self, slot: &Arc<Slot>) {
        lock(&self.progress)
            .current
            .retain(|s| !Arc::ptr_eq(s, slot));
    }

    async fn download_file(&self, file: &FileInfo, slot: &Slot) -> Result<(), FileError> {
        let path = &slot.absolute_path;
        let fs_error = |source| FileError::Fs {
            path: path.clone(),
            source,
        };
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent).await.map_err(fs_error)?;
        }

        let url = with_token(&file.fileurl, &self.login.token().unwrap_or_default());
        let response = self
            .http
            .get(url)
            .send()
            .await
            .map_err(FileError::Network)?;
        match response.status() {
            reqwest::StatusCode::NOT_FOUND => return Err(FileError::NotFound),
            status if !status.is_success() => return Err(FileError::Status(status)),
            _ => {}
        }

        let mut out = match tokio::fs::File::create(path).await {
            Ok(out) => out,
            Err(error) if error.kind() == io::ErrorKind::IsADirectory || path.is_dir() => {
                return Err(FileError::IsADirectory(path.clone()));
            }
            Err(error) => return Err(fs_error(error)),
        };
        let mut body = response.bytes_stream();
        let mut written = 0u64;
        while let Some(chunk) = body.next().await {
            let chunk = chunk.map_err(FileError::Network)?;
            out.write_all(&chunk).await.map_err(fs_error)?;
            written += chunk.len() as u64;
            slot.downloaded.store(written, Ordering::Relaxed);
        }
        out.flush().await.map_err(fs_error)?;
        let out = out.into_std().await;

        let modified =
            UNIX_EPOCH + Duration::from_secs(file.timemodified.unwrap_or(0).max(0).unsigned_abs());
        let times = FileTimes::new()
            .set_accessed(SystemTime::now())
            .set_modified(modified);
        tokio::task::spawn_blocking(move || out.set_times(times))
            .await
            .map_err(|e| fs_error(io::Error::other(e)))?
            .map_err(fs_error)
    }

    /// What the progress bar shows, or `None` when nothing is downloading.
    #[must_use]
    pub fn progress(&self) -> Option<Progress> {
        let progress = lock(&self.progress);
        if progress.current.is_empty() {
            return None;
        }
        let in_flight: u64 = progress
            .current
            .iter()
            .map(|s| s.downloaded.load(Ordering::Relaxed))
            .sum();
        Some(Progress {
            total: progress.total,
            downloaded: progress.completed + in_flight,
            files: progress
                .current
                .iter()
                .map(|s| FileProgress {
                    filename: s.filename.clone(),
                    absolute_path: s.absolute_path.clone(),
                    downloaded: s.downloaded.load(Ordering::Relaxed),
                    total: s.total,
                })
                .collect(),
        })
    }

    /// Every file of a synced course that is missing locally or differs in modification
    /// time or size from the server copy.
    async fn files_to_download(&self, download_path: &Path) -> Result<Vec<FileInfo>, SyncError> {
        self.set_state(DownloadState::FetchingCourses);
        let courses = self.moodle.fetch_courses(OnNetworkError::Fail).await?;

        self.set_state(DownloadState::FetchingFiles);
        let syncable: Vec<_> = self.store.read(|d| {
            courses
                .iter()
                .filter(|c| {
                    d.persistence
                        .courses
                        .get(&c.id)
                        .is_some_and(|p| p.should_sync)
                })
                .cloned()
                .collect()
        });
        let per_course =
            try_join_all(syncable.iter().map(|c| self.moodle.fetch_file_infos(c))).await?;

        let mut wanted = Vec::new();
        for mut file in per_course.into_iter().flatten() {
            let absolute = download_path.join(paths::to_os_relative(&file.relative_path()));
            match tokio::fs::metadata(&absolute).await {
                Ok(meta) if !needs_update(&file, &meta) => {}
                Ok(_) => {
                    file.updating = true;
                    wanted.push(file);
                }
                Err(_) => wanted.push(file),
            }
        }
        Ok(wanted)
    }
}

/// The original compared `mtime.getTime() / 1000` (millisecond precision) with the
/// server's `timemodified` in seconds, and the size unless the server reports 0.
fn needs_update(file: &FileInfo, meta: &std::fs::Metadata) -> bool {
    let local_seconds = meta
        .modified()
        .ok()
        .and_then(|m| m.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as f64 / 1000.0);
    let time_differs = match (local_seconds, file.timemodified) {
        (Some(local), Some(remote)) => local != remote as f64,
        _ => true,
    };
    time_differs || (file.filesize != 0 && meta.len() != file.filesize)
}

/// Adds the token to a file URL, keeping its other query parameters (got's `searchParams`
/// merge: an existing `token` is replaced).
fn with_token(fileurl: &str, token: &str) -> String {
    match url::Url::parse(fileurl) {
        Ok(mut url) => {
            let kept: Vec<(String, String)> = url
                .query_pairs()
                .filter(|(k, _)| k != "token")
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect();
            url.query_pairs_mut()
                .clear()
                .extend_pairs(kept)
                .append_pair("token", token);
            url.into()
        }
        Err(_) => fileurl.to_owned(),
    }
}

/// Checks every minute (aligned to the minute) whether an automatic sync is due: autosync
/// on, a previous sync recorded, and the interval elapsed. Port of the constructor timer.
pub async fn autosync_loop(manager: Arc<DownloadManager>) {
    let now = now_ms();
    let until_next_minute = 60_000 - now.rem_euclid(60_000);
    tokio::time::sleep(Duration::from_millis(until_next_minute.unsigned_abs())).await;
    let mut ticker = tokio::time::interval(Duration::from_secs(60));
    loop {
        ticker.tick().await;
        let (enabled, last, interval) = manager.store.read(|d| {
            (
                d.settings.autosync_enabled,
                d.persistence.last_synced,
                d.settings.autosync_interval,
            )
        });
        let Some(last) = last.filter(|_| enabled) else {
            continue;
        };
        if now_ms() - last > interval && !manager.is_syncing() {
            tracing::info!("Scheduled autosync beginning!");
            let manager = Arc::clone(&manager);
            tokio::spawn(async move { manager.sync().await });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_is_merged_into_the_query() {
        assert_eq!(
            with_token("https://w/pluginfile.php/1/a.pdf?forcedownload=1", "T"),
            "https://w/pluginfile.php/1/a.pdf?forcedownload=1&token=T"
        );
        assert_eq!(
            with_token("https://w/a.pdf?token=old", "T"),
            "https://w/a.pdf?token=T"
        );
    }
}
