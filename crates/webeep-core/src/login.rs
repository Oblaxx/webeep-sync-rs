//! Moodle mobile token: parsing it out of the SSO redirect, storing it, and making sure
//! only one login window is ever open. Port of `src/modules/login.ts`.
//!
//! The browser window itself is platform code; the engine only sees it through
//! [`LoginLauncher`].

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use base64::Engine as _;

use crate::events::{CoreEvent, EventSink};

/// WeBeep's SSO entry point, where the login window starts.
pub const LOGIN_ENTRY_URL: &str = "https://webeep.polimi.it/auth/shibboleth/index.php";
/// Reaching this page means the SSO login completed.
pub const LOGGED_IN_URL: &str = "https://webeep.polimi.it/my/";
/// Asking this page for a mobile token redirects to `moodlemobile://token=<base64>`.
pub const TOKEN_LAUNCH_URL: &str = "https://webeep.polimi.it/admin/tool/mobile/launch.php?service=moodle_mobile_app&passport=12345";
/// The custom scheme the token is delivered on.
pub const TOKEN_SCHEME: &str = "moodlemobile";

/// Whether a navigation inside the login window reached the logged-in landing page.
#[must_use]
pub fn is_logged_in_landing(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| {
        u.scheme() == "https" && u.host_str() == Some("webeep.polimi.it") && u.path() == "/my/"
    })
}

/// Extracts the token from `moodlemobile://token=<base64 of "site:::token[:::private]">`.
///
/// Mirrors the original: the segment after the first `token=`, decoded leniently the way
/// Node's `Buffer.from(s, "base64")` decodes, then the second `:::`-separated field.
#[must_use]
pub fn parse_token_url(url: &str) -> Option<String> {
    let encoded = url.split("token=").nth(1)?;
    let decoded = lenient_base64_decode(encoded);
    let text = String::from_utf8_lossy(&decoded);
    let token = text.split(":::").nth(1)?;
    (!token.is_empty()).then(|| token.to_owned())
}

/// Node-style base64: URL-safe characters accepted, anything else skipped, decoding stops
/// at the first `=`, missing padding tolerated.
fn lenient_base64_decode(input: &str) -> Vec<u8> {
    let mut cleaned: String = input
        .chars()
        .take_while(|&c| c != '=')
        .filter_map(|c| match c {
            '-' => Some('+'),
            '_' => Some('/'),
            c if c.is_ascii_alphanumeric() || c == '+' || c == '/' => Some(c),
            _ => None,
        })
        .collect();
    if cleaned.len() % 4 == 1 {
        cleaned.pop();
    }
    base64::engine::general_purpose::STANDARD_NO_PAD
        .decode(cleaned)
        .unwrap_or_default()
}

/// Where the token is kept between runs (the OS keychain in the app).
pub trait TokenStore: Send + Sync {
    fn load(&self) -> Option<String>;
    fn save(&self, token: &str);
    fn delete(&self);
}

/// Opens the interactive login and blocks until it finishes.
pub trait LoginLauncher: Send + Sync {
    /// Returns the token, or `None` if the user closed the window first.
    fn run_login(&self) -> Option<String>;
}

/// Keeps the token in memory only; used by tests and as a last resort.
#[derive(Debug, Default)]
pub struct MemoryTokenStore(RwLock<Option<String>>);

impl TokenStore for MemoryTokenStore {
    fn load(&self) -> Option<String> {
        self.0.read().ok()?.clone()
    }
    fn save(&self, token: &str) {
        if let Ok(mut slot) = self.0.write() {
            *slot = Some(token.to_owned());
        }
    }
    fn delete(&self) {
        if let Ok(mut slot) = self.0.write() {
            *slot = None;
        }
    }
}

/// Owns the token and the login flow.
pub struct LoginManager {
    token: RwLock<Option<String>>,
    store: Box<dyn TokenStore>,
    launcher: Box<dyn LoginLauncher>,
    events: EventSink,
    /// Serializes login windows: there is at most one.
    in_flight: tokio::sync::Mutex<()>,
    /// Bumped every time a login attempt finishes, so callers that queued behind a running
    /// attempt take its result instead of opening a second window.
    attempts: AtomicU64,
    last_attempt_succeeded: AtomicBool,
}

impl std::fmt::Debug for LoginManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoginManager")
            .field("is_logged", &self.is_logged())
            .finish_non_exhaustive()
    }
}

impl LoginManager {
    /// Loads a previously stored token, if any.
    #[must_use]
    pub fn new(
        store: Box<dyn TokenStore>,
        launcher: Box<dyn LoginLauncher>,
        events: EventSink,
    ) -> Self {
        let token = store.load();
        if token.is_some() {
            tracing::info!("previous token found!");
        } else {
            tracing::info!("token not found");
        }
        Self {
            token: RwLock::new(token),
            store,
            launcher,
            events,
            in_flight: tokio::sync::Mutex::new(()),
            attempts: AtomicU64::new(0),
            last_attempt_succeeded: AtomicBool::new(false),
        }
    }

    #[must_use]
    pub fn token(&self) -> Option<String> {
        self.token.read().ok().and_then(|t| t.clone())
    }

    #[must_use]
    pub fn is_logged(&self) -> bool {
        self.token.read().is_ok_and(|t| t.is_some())
    }

    /// Forgets the token and deletes it from storage.
    pub fn logout(&self) {
        if let Ok(mut token) = self.token.write() {
            *token = None;
        }
        (self.events)(CoreEvent::LoggedOut);
        self.store.delete();
    }

    /// Opens the login window (or waits for the one already open) and resolves to whether
    /// the user logged in. Closing the window first logs out, as in the original.
    pub async fn login(self: &Arc<Self>) -> bool {
        let seen = self.attempts.load(Ordering::Acquire);
        let _guard = self.in_flight.lock().await;
        if self.attempts.load(Ordering::Acquire) != seen {
            return self.last_attempt_succeeded.load(Ordering::Acquire);
        }

        let this = Arc::clone(self);
        let token = tokio::task::spawn_blocking(move || this.launcher.run_login())
            .await
            .unwrap_or_else(|error| {
                tracing::error!(%error, "login window task failed");
                None
            });

        let success = match token {
            Some(token) => {
                tracing::info!("Login process completed!");
                self.store.save(&token);
                if let Ok(mut slot) = self.token.write() {
                    *slot = Some(token);
                }
                (self.events)(CoreEvent::LoggedIn);
                true
            }
            None => {
                tracing::info!("Login process aborted!");
                self.logout();
                false
            }
        };
        self.last_attempt_succeeded
            .store(success, Ordering::Release);
        self.attempts.fetch_add(1, Ordering::AcqRel);
        success
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::engine::general_purpose::STANDARD;

    #[test]
    fn parses_the_moodlemobile_redirect() {
        let payload = STANDARD.encode("abc123sitehash:::TOKEN42:::private");
        let url = format!("moodlemobile://token={payload}");
        assert_eq!(parse_token_url(&url).as_deref(), Some("TOKEN42"));
    }

    #[test]
    fn tolerates_missing_padding_and_url_safe_alphabet() {
        let payload = STANDARD
            .encode("s:::tok?>")
            .replace('=', "")
            .replace('/', "_")
            .replace('+', "-");
        assert_eq!(
            parse_token_url(&format!("moodlemobile://token={payload}")).as_deref(),
            Some("tok?>")
        );
    }

    #[test]
    fn rejects_urls_without_a_token() {
        assert_eq!(parse_token_url("moodlemobile://nothing"), None);
        assert_eq!(
            parse_token_url(&format!(
                "moodlemobile://token={}",
                STANDARD.encode("no separator")
            )),
            None
        );
    }

    #[test]
    fn landing_page_detection() {
        assert!(is_logged_in_landing("https://webeep.polimi.it/my/"));
        assert!(is_logged_in_landing("https://webeep.polimi.it/my/?lang=it"));
        assert!(!is_logged_in_landing(
            "https://webeep.polimi.it/my/courses.php"
        ));
        assert!(!is_logged_in_landing("https://evil.example/my/"));
    }

    struct CountingLauncher(std::sync::atomic::AtomicUsize, Option<&'static str>);
    impl LoginLauncher for CountingLauncher {
        fn run_login(&self) -> Option<String> {
            self.0.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(50));
            self.1.map(str::to_owned)
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn concurrent_logins_share_one_window() {
        let manager = Arc::new(LoginManager::new(
            Box::<MemoryTokenStore>::default(),
            Box::new(CountingLauncher(Default::default(), Some("T"))),
            Arc::new(|_| {}),
        ));
        let (a, b) = tokio::join!(manager.login(), manager.login());
        assert!(a && b);
        assert_eq!(manager.token().as_deref(), Some("T"));
        // one completed attempt means one window: the second caller reused its result
        assert_eq!(manager.attempts.load(Ordering::SeqCst), 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn aborted_login_logs_out() {
        let store = MemoryTokenStore::default();
        store.save("old");
        let manager = Arc::new(LoginManager::new(
            Box::new(store),
            Box::new(CountingLauncher(Default::default(), None)),
            Arc::new(|_| {}),
        ));
        assert!(manager.is_logged());
        assert!(!manager.login().await);
        assert!(!manager.is_logged());
    }
}
