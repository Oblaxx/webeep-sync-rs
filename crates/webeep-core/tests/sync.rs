//! End-to-end syncs against a mock Moodle server.

use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use serde_json::json;
use webeep_core::i18n::Language;
use webeep_core::login::MemoryTokenStore;
use webeep_core::{
    Core, CoreConfig, CoreEvent, LoginLauncher, SettingsDefaults, SyncResult, TokenStore,
};
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

struct FixedLauncher(Option<&'static str>);
impl LoginLauncher for FixedLauncher {
    fn run_login(&self) -> Option<String> {
        self.0.map(str::to_owned)
    }
}

struct Harness {
    core: Core,
    events: Arc<Mutex<Vec<CoreEvent>>>,
    dir: tempfile::TempDir,
    server: MockServer,
}

impl Harness {
    async fn new(token: Option<&str>, relogin: Option<&'static str>) -> Self {
        let server = MockServer::start().await;
        Self::with_server(server, token, relogin)
    }

    fn with_server(server: MockServer, token: Option<&str>, relogin: Option<&'static str>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink_events = Arc::clone(&events);
        let tokens = MemoryTokenStore::default();
        if let Some(token) = token {
            tokens.save(token);
        }
        let config = CoreConfig {
            store_path: dir.path().join("data/store.json"),
            defaults: SettingsDefaults {
                download_path: dir
                    .path()
                    .join("WeBeep Sync")
                    .to_string_lossy()
                    .into_owned(),
                language: Language::En,
            },
            base_url: server.uri(),
        };
        let core = Core::new(
            &config,
            Box::new(tokens),
            Box::new(FixedLauncher(relogin)),
            Arc::new(move |e| sink_events.lock().unwrap().push(e)),
        )
        .unwrap();
        Self {
            core,
            events,
            dir,
            server,
        }
    }

    fn downloads(&self) -> std::path::PathBuf {
        self.dir.path().join("WeBeep Sync")
    }

    fn finished(&self) -> Vec<SyncResult> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                CoreEvent::SyncFinished(r) => Some(*r),
                _ => None,
            })
            .collect()
    }

    fn new_file_counts(&self) -> Vec<usize> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                CoreEvent::NewFiles(list) => Some(list.values().map(Vec::len).sum()),
                _ => None,
            })
            .collect()
    }

    async fn api(&self, wsfunction: &str, body: serde_json::Value) {
        Mock::given(method("POST"))
            .and(path("/webservice/rest/server.php"))
            .and(body_string_contains(format!("wsfunction={wsfunction}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(&self.server)
            .await;
    }

    async fn standard_site(&self) {
        let uri = self.server.uri();
        self.api(
            "core_webservice_get_site_info",
            json!({"userid": 7, "fullname": "Ada Lovelace"}),
        )
        .await;
        self.api(
            "core_enrol_get_users_courses",
            json!([
                {"id": 1, "fullname": "054321 - Analisi I (Rossi)"},
                {"id": 2, "fullname": "099 - Fisica (Bianchi)"},
                {"id": 3, "fullname": "100 - Fisica (Verdi)"}
            ]),
        )
        .await;
        let file = |name: &str, path: &str, size: u64, tm: i64| {
            json!({"type": "file", "filename": name, "filepath": path, "filesize": size,
                   "fileurl": format!("{uri}/pluginfile.php/{name}?forcedownload=1"),
                   "timecreated": tm, "timemodified": tm})
        };
        Mock::given(method("POST"))
            .and(body_string_contains("wsfunction=core_course_get_contents"))
            .and(body_string_contains("courseid=1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([
                {"id": 10, "name": "Materiali", "modules": [
                    {"id": 1, "name": "Lezione 1", "modname": "resource", "contents": [file("l1.pdf", "/", 5, 1_600_000_000)]},
                    {"id": 2, "name": "Esercizi", "modname": "folder", "contents": [
                        file("e1.pdf", "/", 6, 1_600_000_100),
                        file("gone.pdf", "/", 3, 1_600_000_200)
                    ]},
                    {"id": 3, "name": "Forum", "modname": "forum", "contents": [file("f.pdf", "/", 1, 1)]}
                ]}
            ])))
            .mount(&self.server)
            .await;
        Mock::given(method("POST"))
            .and(body_string_contains("wsfunction=core_course_get_contents"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
            .mount(&self.server)
            .await;
        for (name, body) in [("l1.pdf", "hello"), ("e1.pdf", "world!")] {
            Mock::given(method("GET"))
                .and(path(format!("/pluginfile.php/{name}")))
                .and(wiremock::matchers::query_param("forcedownload", "1"))
                .and(wiremock::matchers::query_param("token", "TOKEN"))
                .respond_with(ResponseTemplate::new(200).set_body_string(body))
                .mount(&self.server)
                .await;
        }
        Mock::given(method("GET"))
            .and(path("/pluginfile.php/gone.pdf"))
            .respond_with(ResponseTemplate::new(404))
            .mount(&self.server)
            .await;
    }
}

#[tokio::test]
async fn full_sync_then_nothing_to_do() {
    let h = Harness::new(Some("TOKEN"), None).await;
    h.standard_site().await;

    assert!(h.core.downloads.sync().await);

    let root = h.downloads();
    let lesson = root.join("Analisi I").join("Lezione 1.pdf");
    let exercise = root.join("Analisi I").join("Esercizi").join("e1.pdf");
    assert_eq!(std::fs::read_to_string(&lesson).unwrap(), "hello");
    assert_eq!(std::fs::read_to_string(&exercise).unwrap(), "world!");
    assert!(
        !root.join("Analisi I/Esercizi/gone.pdf").exists(),
        "404 files are skipped and removed"
    );
    assert!(
        !root.join("Analisi I/Forum").exists(),
        "excluded modules are not downloaded"
    );
    let mtime = std::fs::metadata(&lesson).unwrap().modified().unwrap();
    assert_eq!(mtime, UNIX_EPOCH + Duration::from_secs(1_600_000_000));

    // courses whose default names clash keep their full names
    let names: Vec<_> = h.core.store.read(|d| {
        d.persistence
            .courses
            .values()
            .map(|c| c.name.clone())
            .collect()
    });
    assert_eq!(
        names,
        [
            "Analisi I",
            "099 - Fisica (Bianchi)",
            "100 - Fisica (Verdi)"
        ]
    );
    assert!(h.core.store.read(|d| d.persistence.last_synced.is_some()));
    assert_eq!(h.core.moodle.username().as_deref(), Some("Ada Lovelace"));

    // second sync: everything is up to date
    assert!(h.core.downloads.sync().await);
    assert_eq!(h.finished(), [SyncResult::Success, SyncResult::Success]);
    assert_eq!(h.new_file_counts(), [2, 0]);
}

#[tokio::test]
async fn changed_files_are_downloaded_again() {
    let h = Harness::new(Some("TOKEN"), None).await;
    h.standard_site().await;
    assert!(h.core.downloads.sync().await);
    let lesson = h.downloads().join("Analisi I/Lezione 1.pdf");
    std::fs::write(&lesson, "local edit").unwrap();

    assert!(h.core.downloads.sync().await);
    assert_eq!(std::fs::read_to_string(&lesson).unwrap(), "hello");
    let updated: Vec<bool> = h
        .events
        .lock()
        .unwrap()
        .iter()
        .filter_map(|e| match e {
            CoreEvent::NewFiles(l) => {
                Some(l.values().flatten().map(|f| f.updated).collect::<Vec<_>>())
            }
            _ => None,
        })
        .next_back()
        .unwrap();
    assert_eq!(updated, [true]);
}

#[tokio::test]
async fn unsynced_courses_are_skipped() {
    let h = Harness::new(Some("TOKEN"), None).await;
    h.standard_site().await;
    h.core
        .moodle
        .fetch_courses(webeep_core::moodle::OnNetworkError::Fail)
        .await
        .unwrap();
    h.core.set_should_sync(1, false).unwrap();
    assert!(h.core.downloads.sync().await);
    assert!(!h.downloads().join("Analisi I").exists());
}

#[tokio::test]
async fn expired_token_reopens_login_and_retries() {
    let h = Harness::new(Some("OLD"), Some("TOKEN")).await;
    Mock::given(method("POST"))
        .and(body_string_contains("wstoken=OLD"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"errorcode": "invalidtoken", "exception": "x"})),
        )
        .with_priority(1)
        .mount(&h.server)
        .await;
    h.standard_site().await;

    assert!(h.core.downloads.sync().await);
    assert_eq!(h.core.login.token().as_deref(), Some("TOKEN"));
    assert!(
        h.events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, CoreEvent::LoggedIn))
    );
}

#[tokio::test]
async fn expired_token_and_closed_window_logs_out() {
    let h = Harness::new(Some("OLD"), None).await;
    h.api(
        "core_webservice_get_site_info",
        json!({"errorcode": "invalidtoken"}),
    )
    .await;
    assert!(!h.core.downloads.sync().await);
    assert!(!h.core.login.is_logged());
    assert_eq!(h.finished(), [SyncResult::UnknownError]);
}

#[tokio::test]
async fn unreachable_server_is_a_network_error() {
    let server = MockServer::start().await;
    let h = Harness::with_server(server, Some("TOKEN"), None);
    h.api(
        "core_webservice_get_site_info",
        json!({"userid": 7, "fullname": "A"}),
    )
    .await;
    Mock::given(method("POST"))
        .and(body_string_contains(
            "wsfunction=core_enrol_get_users_courses",
        ))
        .respond_with(ResponseTemplate::new(503))
        .mount(&h.server)
        .await;
    assert!(!h.core.downloads.sync().await);
    assert_eq!(h.finished(), [SyncResult::NetworkError]);
    assert!(!h.core.moodle.is_connected());
}

#[tokio::test]
async fn stop_cancels_in_flight_downloads() {
    let h = Harness::new(Some("TOKEN"), None).await;
    let uri = h.server.uri();
    h.api(
        "core_webservice_get_site_info",
        json!({"userid": 7, "fullname": "A"}),
    )
    .await;
    h.api(
        "core_enrol_get_users_courses",
        json!([{"id": 1, "fullname": "1 - C (X)"}]),
    )
    .await;
    h.api(
        "core_course_get_contents",
        json!([{"id": 1, "name": "S", "modules": [{"id": 1, "name": "M", "modname": "folder", "contents": [
            {"type": "file", "filename": "slow.bin", "filepath": "/", "filesize": 4,
             "fileurl": format!("{uri}/slow.bin"), "timecreated": 1, "timemodified": 1}
        ]}]}]),
    )
    .await;
    Mock::given(method("GET"))
        .and(path("/slow.bin"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string("data")
                .set_delay(Duration::from_secs(30)),
        )
        .mount(&h.server)
        .await;

    let downloads = Arc::clone(&h.core.downloads);
    let sync = tokio::spawn(async move { downloads.sync().await });
    for _ in 0..100 {
        if h.core.downloads.progress().is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let progress = h.core.downloads.progress().expect("download in progress");
    assert_eq!(progress.total, 4);
    assert_eq!(progress.files[0].filename, "slow.bin");

    h.core.downloads.stop();
    assert!(
        !tokio::time::timeout(Duration::from_secs(5), sync)
            .await
            .unwrap()
            .unwrap()
    );
    assert_eq!(h.finished(), [SyncResult::Stopped]);
    assert!(
        h.new_file_counts().is_empty(),
        "a cancelled download emits no new-files list"
    );
}

#[tokio::test]
async fn unwritable_download_folder_is_an_fs_error() {
    let h = Harness::new(Some("TOKEN"), None).await;
    h.standard_site().await;
    std::fs::write(h.downloads(), "a file where the folder should be").unwrap();
    assert!(!h.core.downloads.sync().await);
    assert_eq!(h.finished(), [SyncResult::FsError]);
}

#[tokio::test]
async fn logged_out_sync_does_not_call_the_server() {
    let h = Harness::new(None, None).await;
    assert!(!h.core.downloads.sync().await);
    assert!(h.server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn notifications_are_filtered_and_marked_read() {
    let h = Harness::new(Some("TOKEN"), None).await;
    h.api(
        "message_popup_get_popup_notifications",
        json!({"notifications": [
            {"id": 1, "subject": "Post", "fullmessagehtml": "<p>x</p>", "contexturl": "https://w/p", "timecreated": 5,
             "read": false, "eventtype": "posts", "customdata": "{\"courseid\": 12}"},
            {"id": 2, "subject": "Other", "timecreated": 5, "read": false, "eventtype": "assign_due"}
        ]}),
    )
    .await;
    h.api(
        "core_message_mark_notification_read",
        json!({"notificationid": 1}),
    )
    .await;

    let list = h.core.moodle.fetch_notifications().await;
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].courseid.as_deref(), Some("12"));
    h.core.moodle.mark_notification_read(1).await;
    assert!(h.core.moodle.cached_notifications()[0].read);
}

#[tokio::test]
async fn rename_course_moves_the_folder() {
    let h = Harness::new(Some("TOKEN"), None).await;
    h.standard_site().await;
    assert!(h.core.downloads.sync().await);
    h.core.rename_course(1, "Analisi 1").unwrap();
    assert!(h.downloads().join("Analisi 1/Lezione 1.pdf").exists());
    assert_eq!(
        h.core
            .store
            .read(|d| d.persistence.courses[&1].name.clone()),
        "Analisi 1"
    );
}

#[tokio::test]
async fn post_images_get_the_token_only_from_webeep() {
    let h = Harness::new(Some("TOKEN"), None).await;
    let other = MockServer::start().await;
    for server in [&h.server, &other] {
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"picture".to_vec()))
            .mount(server)
            .await;
    }

    for url in [
        format!("{}/pluginfile.php/1/a.png", h.server.uri()),
        format!("{}/pluginfile.php/1/a.png", other.uri()),
    ] {
        assert_eq!(
            h.core.moodle.fetch_image(&url).await.as_deref(),
            Some(b"picture".as_slice())
        );
    }
    assert_eq!(h.core.moodle.fetch_image("file:///etc/passwd").await, None);

    let requested = |requests: Vec<wiremock::Request>| requests[0].url.clone();
    let own = requested(h.server.received_requests().await.unwrap());
    assert_eq!(own.path(), "/webservice/pluginfile.php/1/a.png");
    assert_eq!(own.query(), Some("token=TOKEN"));
    let foreign = requested(other.received_requests().await.unwrap());
    assert_eq!(foreign.path(), "/pluginfile.php/1/a.png");
    assert_eq!(foreign.query(), None);
}
