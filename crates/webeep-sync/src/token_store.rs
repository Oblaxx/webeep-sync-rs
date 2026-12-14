//! The Moodle token in the OS credential store (Keychain, Credential Manager, Secret
//! Service), replacing Electron's `safeStorage`-encrypted `token` file.

use std::path::PathBuf;

use webeep_core::TokenStore;

const SERVICE: &str = "io.github.oblaxx.webeep-sync";
const ACCOUNT: &str = "moodle-token";

/// `WEBEEP_SYNC_TOKEN_STORE=file` skips the credential store and keeps the token in the
/// data folder. Meant for automated tests and headless machines.
pub const TOKEN_STORE_ENV: &str = "WEBEEP_SYNC_TOKEN_STORE";

/// Keyring-backed token storage. When no credential store is available (e.g. a Linux
/// session without Secret Service) it falls back to a file readable only by the user,
/// which is what Electron's `safeStorage` did on such systems too.
#[derive(Debug)]
pub struct KeyringTokenStore {
    fallback: PathBuf,
    service: &'static str,
    use_keyring: bool,
}

impl KeyringTokenStore {
    #[must_use]
    pub fn new(data_dir: &std::path::Path) -> Self {
        let use_keyring = std::env::var(TOKEN_STORE_ENV).map_or(true, |v| v != "file");
        Self {
            fallback: data_dir.join("token-fallback"),
            service: SERVICE,
            use_keyring,
        }
    }

    fn entry(&self) -> Option<keyring::Entry> {
        if !self.use_keyring {
            return None;
        }
        keyring::Entry::new(self.service, ACCOUNT)
            .inspect_err(|error| tracing::warn!(%error, "credential store unavailable"))
            .ok()
    }

    fn write_fallback(&self, token: &str) {
        if let Some(parent) = self.fallback.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        match std::fs::write(&self.fallback, token) {
            Ok(()) => restrict_permissions(&self.fallback),
            Err(error) => tracing::error!(%error, "cannot store the token"),
        }
    }
}

#[cfg(unix)]
fn restrict_permissions(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt as _;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
fn restrict_permissions(_path: &std::path::Path) {}

impl TokenStore for KeyringTokenStore {
    fn load(&self) -> Option<String> {
        if let Some(entry) = self.entry() {
            match entry.get_password() {
                Ok(token) => return Some(token),
                Err(keyring::Error::NoEntry) => {}
                Err(error) => {
                    tracing::warn!(%error, "cannot read the token from the credential store")
                }
            }
        }
        std::fs::read_to_string(&self.fallback)
            .ok()
            .filter(|t| !t.is_empty())
    }

    fn save(&self, token: &str) {
        match self.entry().map(|entry| entry.set_password(token)) {
            Some(Ok(())) => {
                let _ = std::fs::remove_file(&self.fallback);
            }
            Some(Err(error)) => {
                tracing::warn!(%error, "credential store refused the token, using the fallback file");
                self.write_fallback(token);
            }
            None => self.write_fallback(token),
        }
    }

    fn delete(&self) {
        if let Some(entry) = self.entry() {
            match entry.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => {}
                Err(error) => {
                    tracing::warn!(%error, "cannot delete the token from the credential store")
                }
            }
        }
        let _ = std::fs::remove_file(&self.fallback);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Round trip through the real OS credential store, under a test-only service name.
    /// Ignored by default (CI runners often have no unlocked keyring):
    /// `cargo test -p webeep-sync -- --ignored keyring`.
    #[test]
    #[ignore = "touches the real OS credential store"]
    fn keyring_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let store = KeyringTokenStore {
            fallback: dir.path().join("token-fallback"),
            service: "io.github.oblaxx.webeep-sync.test",
            use_keyring: true,
        };
        store.delete();
        assert_eq!(store.load(), None);
        store.save("test-token-123");
        assert_eq!(store.load().as_deref(), Some("test-token-123"));
        assert!(
            !dir.path().join("token-fallback").exists(),
            "keyring used, no fallback file"
        );
        store.delete();
        assert_eq!(store.load(), None);
    }

    #[test]
    fn file_store_when_keyring_disabled() {
        let dir = tempfile::tempdir().unwrap();
        let store = KeyringTokenStore {
            fallback: dir.path().join("t"),
            service: SERVICE,
            use_keyring: false,
        };
        store.save("abc");
        assert_eq!(store.load().as_deref(), Some("abc"));
        store.delete();
        assert_eq!(store.load(), None);
    }
}
