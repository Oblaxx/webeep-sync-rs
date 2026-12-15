//! Moodle web-service client. Port of `src/modules/moodle.ts`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::events::{CoreEvent, EventSink};
use crate::files::{FileInfo, Section, build_file_infos};
use crate::login::LoginManager;
use crate::store::{CoursePrefs, Store};
use crate::util::course_default_name;

/// Production WeBeep instance.
pub const WEBEEP_BASE_URL: &str = "https://webeep.polimi.it";

const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// Largest picture of a forum post that is downloaded.
const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;
const RETRY_DELAY: Duration = Duration::from_secs(2);

/// What to do when a call cannot reach the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnNetworkError {
    /// Keep retrying every two seconds until the call goes through.
    RetryForever,
    /// Return the error to the caller.
    Fail,
}

/// Why a Moodle call failed.
#[derive(Debug, thiserror::Error)]
pub enum MoodleError {
    #[error("cannot reach WeBeep")]
    Network(#[source] reqwest::Error),
    #[error("WeBeep answered with HTTP {0}")]
    Status(reqwest::StatusCode),
    #[error("unexpected response from WeBeep: {0}")]
    Decode(#[source] serde_json::Error),
    #[error("not logged in")]
    NotLoggedIn,
}

impl MoodleError {
    /// Network-class failures, the ones the original reported as "network error".
    #[must_use]
    pub fn is_network(&self) -> bool {
        matches!(self, Self::Network(_) | Self::Status(_))
    }
}

/// An enrolled course, with the folder name and sync choice from the store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Course {
    pub id: i64,
    pub fullname: String,
    /// Folder name inside the download folder.
    pub name: String,
    pub should_sync: bool,
}

/// A WeBeep forum-post notification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoodleNotification {
    pub id: i64,
    pub title: String,
    pub htmlbody: String,
    pub timecreated: i64,
    pub read: bool,
    pub url: String,
    pub courseid: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawCourse {
    id: i64,
    fullname: String,
}

#[derive(Debug, Deserialize)]
struct SiteInfo {
    userid: i64,
    fullname: String,
}

#[derive(Debug, Deserialize)]
struct RawNotifications {
    notifications: Vec<RawNotification>,
}

#[derive(Debug, Deserialize)]
struct RawNotification {
    id: i64,
    subject: String,
    #[serde(default)]
    fullmessagehtml: String,
    #[serde(default)]
    contexturl: Option<String>,
    timecreated: i64,
    read: bool,
    #[serde(default)]
    eventtype: String,
    #[serde(default)]
    customdata: Option<String>,
}

#[derive(Debug, Default)]
struct CachedState {
    userid: Option<i64>,
    username: Option<String>,
    courses: Vec<Course>,
    notifications: Vec<MoodleNotification>,
    waiting_for_courses: bool,
}

/// Talks to the Moodle REST API with the user's token.
pub struct MoodleClient {
    http: reqwest::Client,
    endpoint: String,
    login: Arc<LoginManager>,
    store: Arc<Store>,
    events: EventSink,
    connected: AtomicBool,
    state: Mutex<CachedState>,
}

impl std::fmt::Debug for MoodleClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MoodleClient")
            .field("endpoint", &self.endpoint)
            .field("connected", &self.is_connected())
            .finish_non_exhaustive()
    }
}

impl MoodleClient {
    #[must_use]
    pub fn new(
        base_url: &str,
        login: Arc<LoginManager>,
        store: Arc<Store>,
        events: EventSink,
    ) -> Self {
        let http = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .user_agent(concat!("WeBeepSync/", env!("CARGO_PKG_VERSION")))
            // a redirect must not carry a URL with the token to another site
            .referer(false)
            .build()
            .expect("TLS backend initializes");
        Self {
            http,
            endpoint: format!(
                "{}/webservice/rest/server.php",
                base_url.trim_end_matches('/')
            ),
            login,
            store,
            events,
            connected: AtomicBool::new(true),
            state: Mutex::new(CachedState::default()),
        }
    }

    fn state(&self) -> MutexGuard<'_, CachedState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    #[must_use]
    pub fn is_connected(&self) -> bool {
        self.connected.load(Ordering::Acquire)
    }

    #[must_use]
    pub fn username(&self) -> Option<String> {
        self.state().username.clone()
    }

    #[must_use]
    pub fn user_id(&self) -> Option<i64> {
        self.state().userid
    }

    #[must_use]
    pub fn cached_notifications(&self) -> Vec<MoodleNotification> {
        self.state().notifications.clone()
    }

    /// Forgets the user-specific caches (on logout).
    pub fn clear_user(&self) {
        let mut state = self.state();
        state.userid = None;
        state.username = None;
    }

    fn set_connected(&self, connected: bool) {
        if self.connected.swap(connected, Ordering::AcqRel) != connected {
            tracing::info!(
                "{}",
                if connected {
                    "reconnected!"
                } else {
                    "disconnected!"
                }
            );
            (self.events)(CoreEvent::Connection(connected));
        }
    }

    /// Calls a web-service function.
    ///
    /// Returns `Ok(None)` when logged out, or when the token expired and the user closed the
    /// login window instead of logging in again (the original resolved to `undefined`).
    pub async fn call(
        &self,
        wsfunction: &str,
        params: &[(&str, String)],
        on_network_error: OnNetworkError,
    ) -> Result<Option<Value>, MoodleError> {
        tracing::debug!(wsfunction, "API call");
        let mut retrying = false;
        loop {
            let Some(token) = self.login.token() else {
                tracing::debug!(wsfunction, "aborting call: logged out");
                return Ok(None);
            };
            match self.post(&token, wsfunction, params).await {
                Ok(value) => {
                    if value.get("errorcode").and_then(Value::as_str) == Some("invalidtoken") {
                        tracing::debug!(wsfunction, "invalid token, requesting a new one");
                        if self.login.login().await {
                            continue;
                        }
                        return Ok(None);
                    }
                    self.set_connected(true);
                    return Ok(Some(value));
                }
                Err(error) => {
                    tracing::debug!(wsfunction, %error, "network error");
                    self.set_connected(false);
                    if on_network_error == OnNetworkError::Fail {
                        return Err(error);
                    }
                    // the original retried once right away, then every two seconds
                    if retrying {
                        tokio::time::sleep(RETRY_DELAY).await;
                    }
                    retrying = true;
                }
            }
        }
    }

    async fn post(
        &self,
        token: &str,
        wsfunction: &str,
        params: &[(&str, String)],
    ) -> Result<Value, MoodleError> {
        let mut form: Vec<(&str, &str)> = vec![
            ("wstoken", token),
            ("wsfunction", wsfunction),
            ("moodlewsrestformat", "json"),
            ("moodlewssettingfilter", "true"),
            ("moodlewssettinglang", "it"),
        ];
        form.extend(params.iter().map(|(k, v)| (*k, v.as_str())));
        let response = self
            .http
            .post(&self.endpoint)
            .form(&form)
            .send()
            .await
            .map_err(MoodleError::Network)?;
        if !response.status().is_success() {
            return Err(MoodleError::Status(response.status()));
        }
        let body = response.bytes().await.map_err(MoodleError::Network)?;
        serde_json::from_slice(&body).map_err(MoodleError::Decode)
    }

    fn decode<T: serde::de::DeserializeOwned>(value: Option<Value>) -> Result<T, MoodleError> {
        let value = value.ok_or(MoodleError::NotLoggedIn)?;
        // Moodle reports failures as an object with an error code: keep it in the log.
        let code = value
            .get("errorcode")
            .and_then(Value::as_str)
            .map(str::to_owned);
        serde_json::from_value(value).map_err(|error| {
            if let Some(code) = code {
                tracing::error!(code, "WeBeep returned an error");
            }
            MoodleError::Decode(error)
        })
    }

    /// Fetches the user id and full name (`core_webservice_get_site_info`), retrying until
    /// the server is reachable.
    pub async fn fetch_user_id(&self) -> Result<i64, MoodleError> {
        let info: SiteInfo = Self::decode(
            self.call(
                "core_webservice_get_site_info",
                &[],
                OnNetworkError::RetryForever,
            )
            .await?,
        )?;
        {
            let mut state = self.state();
            state.userid = Some(info.userid);
            state.username = Some(info.fullname.clone());
        }
        (self.events)(CoreEvent::Username(info.fullname));
        Ok(info.userid)
    }

    /// The enrolled courses, fresh from the server. New courses get a default folder name
    /// and the "sync new courses" choice, persisted in the store.
    pub async fn fetch_courses(
        &self,
        on_network_error: OnNetworkError,
    ) -> Result<Vec<Course>, MoodleError> {
        let userid = match self.user_id() {
            Some(id) => id,
            None => self.fetch_user_id().await?,
        };
        let raw: Vec<RawCourse> = Self::decode(
            self.call(
                "core_enrol_get_users_courses",
                &[("userid", userid.to_string())],
                on_network_error,
            )
            .await?,
        )?;

        let default_names: Vec<&str> = raw
            .iter()
            .map(|c| course_default_name(&c.fullname))
            .collect();
        let courses = self
            .store
            .update(|data| {
                let sync_new = data.settings.sync_new_courses;
                raw.iter()
                    .zip(&default_names)
                    .map(|(course, default_name)| {
                        let prefs =
                            data.persistence
                                .courses
                                .entry(course.id)
                                .or_insert_with(|| {
                                    // courses that would share a folder keep their full name instead
                                    let clashes =
                                        default_names.iter().filter(|n| *n == default_name).count();
                                    CoursePrefs {
                                        name: if clashes > 1 {
                                            course.fullname.clone()
                                        } else {
                                            (*default_name).to_owned()
                                        },
                                        should_sync: sync_new,
                                    }
                                });
                        Course {
                            id: course.id,
                            fullname: course.fullname.clone(),
                            name: prefs.name.clone(),
                            should_sync: prefs.should_sync,
                        }
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_else(|error| {
                tracing::error!(%error, "could not save new courses");
                Vec::new()
            });

        self.state().courses = courses.clone();
        (self.events)(CoreEvent::Courses(courses.clone()));
        Ok(courses)
    }

    /// The cached course list, refreshed in the background; the refresh arrives as a
    /// [`CoreEvent::Courses`]. Port of `getCourses`.
    pub fn courses(self: &Arc<Self>) -> Vec<Course> {
        let mut state = self.state();
        if !state.waiting_for_courses {
            state.waiting_for_courses = true;
            let this = Arc::clone(self);
            tokio::spawn(async move {
                if let Err(error) = this.fetch_courses(OnNetworkError::RetryForever).await {
                    tracing::debug!(%error, "background course refresh failed");
                }
                this.state().waiting_for_courses = false;
            });
        }
        state.courses.clone()
    }

    /// Updates a course folder name in the cache (the store is updated by the caller).
    pub fn rename_cached_course(&self, id: i64, name: &str) {
        if let Some(course) = self.state().courses.iter_mut().find(|c| c.id == id) {
            course.name = name.to_owned();
        }
    }

    /// All files of a course that belong on disk.
    pub async fn fetch_file_infos(&self, course: &Course) -> Result<Vec<FileInfo>, MoodleError> {
        let sections: Vec<Section> = Self::decode(
            self.call(
                "core_course_get_contents",
                &[("courseid", course.id.to_string())],
                OnNetworkError::Fail,
            )
            .await?,
        )?;
        Ok(build_file_infos(&course.name, &sections))
    }

    /// Forum-post notifications as WeBeep shows them. Fails silently to the cache.
    pub async fn fetch_notifications(&self) -> Vec<MoodleNotification> {
        let result = async {
            let raw: RawNotifications = Self::decode(
                self.call(
                    "message_popup_get_popup_notifications",
                    &[("useridto", "0".to_owned())],
                    OnNetworkError::Fail,
                )
                .await?,
            )?;
            Ok::<_, MoodleError>(raw)
        }
        .await;

        match result {
            Ok(raw) => {
                let notifications: Vec<MoodleNotification> = raw
                    .notifications
                    .into_iter()
                    .filter(|n| n.eventtype == "posts")
                    .map(|n| MoodleNotification {
                        courseid: n.customdata.as_deref().and_then(course_id_from_customdata),
                        id: n.id,
                        title: n.subject,
                        htmlbody: n.fullmessagehtml,
                        timecreated: n.timecreated,
                        read: n.read,
                        url: n.contexturl.unwrap_or_default(),
                    })
                    .collect();
                self.state().notifications = notifications.clone();
                (self.events)(CoreEvent::Notifications(notifications.clone()));
                notifications
            }
            Err(error) => {
                tracing::debug!(%error, "notifications not updated");
                self.cached_notifications()
            }
        }
    }

    /// Downloads a picture of a forum post, or `None` when it cannot be had.
    ///
    /// The token is only added to file URLs of the WeBeep server itself.
    pub async fn fetch_image(&self, url: &str) -> Option<Vec<u8>> {
        let mut url = url::Url::parse(url).ok()?;
        if !matches!(url.scheme(), "http" | "https") {
            return None;
        }
        let own_server =
            url::Url::parse(&self.endpoint).is_ok_and(|server| server.origin() == url.origin());
        if own_server {
            // `pluginfile.php` wants a browser session; its web-service twin takes the token
            if !url.path().contains("/webservice/pluginfile.php/") {
                let path =
                    url.path()
                        .replacen("/pluginfile.php/", "/webservice/pluginfile.php/", 1);
                url.set_path(&path);
            }
            if url.path().contains("/webservice/pluginfile.php/") {
                let token = self.login.token()?;
                url.query_pairs_mut().append_pair("token", &token);
            }
        }

        let download = async {
            let mut response = self.http.get(url).send().await?.error_for_status()?;
            let mut bytes = Vec::new();
            while let Some(chunk) = response.chunk().await? {
                if bytes.len() + chunk.len() > MAX_IMAGE_BYTES {
                    return Ok(None);
                }
                bytes.extend_from_slice(&chunk);
            }
            Ok::<_, reqwest::Error>(Some(bytes))
        };
        download
            .await
            // the URL may hold the token: keep it out of the log
            .inspect_err(|error| tracing::debug!(status = ?error.status(), "image not loaded"))
            .ok()
            .flatten()
    }

    /// Marks one notification as read: the cache first (so it shows as read even offline),
    /// then the server, retrying until it is reachable.
    pub async fn mark_notification_read(&self, id: i64) {
        let notifications = {
            let mut state = self.state();
            for n in state.notifications.iter_mut().filter(|n| n.id == id) {
                n.read = true;
            }
            state.notifications.clone()
        };
        (self.events)(CoreEvent::Notifications(notifications));
        if let Err(error) = self
            .call(
                "core_message_mark_notification_read",
                &[("notificationid", id.to_string())],
                OnNetworkError::RetryForever,
            )
            .await
        {
            tracing::debug!(%error, "mark as read failed");
        }
    }

    /// Marks every notification as read, including ones WeBeep Sync does not display.
    pub async fn mark_all_notifications_read(&self) {
        let (notifications, userid) = {
            let mut state = self.state();
            for n in &mut state.notifications {
                n.read = true;
            }
            (state.notifications.clone(), state.userid)
        };
        (self.events)(CoreEvent::Notifications(notifications));
        let params: Vec<(&str, String)> = userid
            .map(|id| ("useridto", id.to_string()))
            .into_iter()
            .collect();
        if let Err(error) = self
            .call(
                "core_message_mark_all_notifications_as_read",
                &params,
                OnNetworkError::RetryForever,
            )
            .await
        {
            tracing::debug!(%error, "mark all as read failed");
        }
    }
}

fn course_id_from_customdata(customdata: &str) -> Option<String> {
    let value: Value = serde_json::from_str(customdata).ok()?;
    match value.get("courseid")? {
        Value::String(s) => Some(s.clone()),
        Value::Null => None,
        other => Some(other.to_string()),
    }
}
