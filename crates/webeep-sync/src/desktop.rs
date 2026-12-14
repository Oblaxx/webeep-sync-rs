//! Operating-system integration: notifications, launch at login, keeping the machine
//! awake during a sync, opening files, and the macOS Dock icon.

use std::path::Path;

/// Bundle identifier, also used as the notification sender on macOS.
pub const APP_ID: &str = "io.github.oblaxx.webeep-sync";
pub const APP_NAME: &str = "WeBeep Sync";

/// Arguments the login item starts the app with (tray only, no window).
pub const TRAY_ONLY_FLAG: &str = "--tray-only";

/// Shows a desktop notification. Failures are logged, never fatal.
pub fn notify(title: &str, body: &str) {
    #[cfg(target_os = "macos")]
    {
        static INIT: std::sync::Once = std::sync::Once::new();
        INIT.call_once(|| {
            if let Err(error) = notify_rust::set_application(APP_ID) {
                tracing::debug!(%error, "notification sender not set (unbundled build?)");
            }
        });
    }
    let mut notification = notify_rust::Notification::new();
    notification.summary(title).body(body).appname(APP_NAME);
    #[cfg(target_os = "linux")]
    notification.icon("webeep-sync");
    if let Err(error) = notification.show() {
        tracing::warn!(%error, "cannot show notification");
    }
}

/// Registers or removes the login item. A no-op on Linux and in `--dev`, as in the
/// original.
pub fn set_open_at_login(enabled: bool, dev: bool) {
    if dev || cfg!(target_os = "linux") {
        return;
    }
    let Some(path) = launch_path() else { return };
    let auto = auto_launch::AutoLaunchBuilder::new()
        .set_app_name(APP_NAME)
        .set_app_path(&path)
        .set_args(&[TRAY_ONLY_FLAG])
        .set_macos_launch_mode(auto_launch::MacOSLaunchMode::LaunchAgent)
        .set_windows_enable_mode(auto_launch::WindowsEnableMode::CurrentUser)
        .build();
    let auto = match auto {
        Ok(auto) => auto,
        Err(error) => {
            tracing::warn!(%error, "launch at login unavailable");
            return;
        }
    };
    let current = auto.is_enabled().unwrap_or(false);
    if current == enabled {
        tracing::debug!("openAtLogin is already {enabled}");
        return;
    }
    tracing::debug!("Setting openAtLogin to {enabled}");
    let result = if enabled {
        auto.enable()
    } else {
        auto.disable()
    };
    if let Err(error) = result {
        tracing::warn!(%error, "cannot change launch at login");
    }
}

/// The executable the login item should start.
fn launch_path() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.to_string_lossy().into_owned())
}

/// Keeps the system from sleeping while a sync runs (`powerSaveBlocker`
/// "prevent-app-suspension"). Dropping the guard releases it.
pub fn keep_awake() -> Option<keepawake::KeepAwake> {
    keepawake::Builder::default()
        .idle(true)
        .reason("Syncing WeBeep files")
        .app_name(APP_NAME)
        .app_reverse_domain(APP_ID)
        .create()
        .inspect_err(|error| tracing::debug!(%error, "cannot prevent sleep"))
        .ok()
}

pub fn open_path(path: &Path) {
    if let Err(error) = opener::open(path) {
        tracing::warn!(%error, path = %path.display(), "cannot open");
    }
}

pub fn reveal_path(path: &Path) {
    if let Err(error) = opener::reveal(path) {
        tracing::warn!(%error, path = %path.display(), "cannot reveal");
    }
}

/// Opens an http(s) link in the default browser; anything else is refused.
pub fn open_url(url: &str) {
    match url::Url::parse(url) {
        Ok(parsed) if matches!(parsed.scheme(), "http" | "https") => {
            if let Err(error) = opener::open_browser(url) {
                tracing::warn!(%error, "cannot open link");
            }
        }
        _ => tracing::warn!(url, "refusing to open non-web link"),
    }
}

/// Shows or hides the Dock icon (`app.dock.show()` / `app.dock.hide()`).
#[cfg(target_os = "macos")]
pub fn set_dock_visible(visible: bool) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};

    let Some(mtm) = MainThreadMarker::new() else {
        tracing::warn!("dock visibility changed off the main thread");
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    let policy = if visible {
        NSApplicationActivationPolicy::Regular
    } else {
        NSApplicationActivationPolicy::Accessory
    };
    app.setActivationPolicy(policy);
    if visible {
        #[allow(deprecated)]
        app.activateIgnoringOtherApps(true);
    }
}

#[cfg(not(target_os = "macos"))]
pub fn set_dock_visible(_visible: bool) {}
