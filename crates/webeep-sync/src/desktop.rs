//! Operating-system integration: notifications, launch at login, keeping the machine
//! awake during a sync, opening files, and the macOS Dock icon.

use std::path::Path;

/// Bundle identifier, also used as the notification sender on macOS.
pub const APP_ID: &str = "io.github.webeep-sync-rs";
pub const APP_NAME: &str = "WeBeep Sync";

/// Arguments the login item starts the app with (tray only, no window).
pub const TRAY_ONLY_FLAG: &str = "--tray-only";

/// What has to be in place before the first notification.
fn prepare_notifications() {
    #[cfg(target_os = "macos")]
    {
        static INIT: std::sync::Once = std::sync::Once::new();
        INIT.call_once(|| {
            if let Err(error) = notify_rust::set_application(APP_ID) {
                tracing::debug!(%error, "notification sender not set (unbundled build?)");
            }
        });
    }
    #[cfg(windows)]
    ensure_windows_aumid();
}

/// Shows a desktop notification. Failures are logged, never fatal.
pub fn notify(title: &str, body: &str) {
    prepare_notifications();
    let mut notification = notify_rust::Notification::new();
    notification.summary(title).body(body).appname(APP_NAME);
    #[cfg(windows)]
    notification.app_id(APP_ID);
    #[cfg(target_os = "linux")]
    notification.icon("webeep-sync");
    if let Err(error) = notification.show() {
        tracing::warn!(%error, "cannot show notification");
    }
}

/// Shows a notification and runs `on_click`, on some other thread, if it is clicked.
pub fn notify_clickable(title: &str, body: &str, on_click: impl FnOnce() + Send + 'static) {
    prepare_notifications();

    #[cfg(windows)]
    {
        let mut on_click = Some(on_click);
        let shown = tauri_winrt_notification::Toast::new(APP_ID)
            .title(title)
            .text1(body)
            .on_activated(move |_| {
                if let Some(on_click) = on_click.take() {
                    on_click();
                }
                Ok(())
            })
            .show();
        if let Err(error) = shown {
            tracing::warn!(%error, "cannot show notification");
        }
    }

    // macOS and Linux report the click to whoever waits for it, so a thread waits.
    #[cfg(not(windows))]
    {
        let (title, body) = (title.to_owned(), body.to_owned());
        let waiter = std::thread::Builder::new()
            .name("notification".into())
            .spawn(move || wait_for_click(&title, &body, on_click));
        if let Err(error) = waiter {
            tracing::warn!(%error, "cannot show notification");
        }
    }
}

#[cfg(target_os = "macos")]
fn wait_for_click(title: &str, body: &str, on_click: impl FnOnce()) {
    use mac_notification_sys::{Notification, NotificationResponse};

    let response = Notification::new()
        .title(title)
        .message(body)
        .wait_for_click(true)
        .send();
    match response {
        Ok(NotificationResponse::Click) => on_click(),
        Ok(_) => {}
        Err(error) => tracing::warn!(%error, "cannot show notification"),
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn wait_for_click(title: &str, body: &str, on_click: impl FnOnce()) {
    let shown = notify_rust::Notification::new()
        .summary(title)
        .body(body)
        .appname(APP_NAME)
        .icon("webeep-sync")
        // the action a click on the notification itself invokes
        .action("default", "WeBeep")
        .show();
    match shown {
        Ok(handle) => handle.wait_for_action(|action| {
            if action == "default" {
                on_click();
            }
        }),
        Err(error) => tracing::warn!(%error, "cannot show notification"),
    }
}

/// Registers our per-user `AppUserModelId` on Windows so toast notifications display
/// "WeBeep Sync" and our icon instead of falling back to Windows PowerShell.
#[cfg(windows)]
fn ensure_windows_aumid() {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        let icon_path = crate::app_dirs::data_dir().join("app-icon.png");
        if !icon_path.exists() {
            if let Some(parent) = icon_path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::write(
                &icon_path,
                include_bytes!("../../../packaging/icons/icon-256x256.png"),
            );
        }
        let key_path = format!(r"SOFTWARE\Classes\AppUserModelId\{APP_ID}");
        match windows_registry::CURRENT_USER.create(&key_path) {
            Ok(key) => {
                let _ = key.set_string("DisplayName", APP_NAME);
                let _ = key.set_string("IconBackgroundColor", "0");
                if icon_path.exists() {
                    let _ = key.set_string("IconUri", icon_path.to_string_lossy());
                }
            }
            Err(error) => {
                tracing::warn!(%error, "cannot register Windows notification AppUserModelId");
            }
        }
    });
}

fn build_auto_launch(dev: bool) -> Option<auto_launch::AutoLaunch> {
    if dev || cfg!(target_os = "linux") {
        return None;
    }
    let path = launch_path()?;
    // AppleScript login items on macOS only accept `--hidden` / `--minimized`.
    let args: &[&str] = if cfg!(target_os = "macos") {
        &["--hidden"]
    } else {
        &[TRAY_ONLY_FLAG]
    };
    auto_launch::AutoLaunchBuilder::new()
        .set_app_name(APP_NAME)
        .set_app_path(&path)
        .set_args(args)
        .set_macos_launch_mode(auto_launch::MacOSLaunchMode::AppleScript)
        .set_windows_enable_mode(auto_launch::WindowsEnableMode::CurrentUser)
        .build()
        .inspect_err(|error| tracing::warn!(%error, "launch at login unavailable"))
        .ok()
}

/// Queries the OS for whether launch at login is currently enabled (Windows Task Manager's
/// `StartupApproved` override, or macOS System Settings Login Items). Returns `None` on
/// Linux, in `--dev`, or on error.
pub fn is_open_at_login(dev: bool) -> Option<bool> {
    let auto = build_auto_launch(dev)?;
    auto.is_enabled()
        .inspect_err(|error| tracing::warn!(%error, "cannot read launch at login state"))
        .ok()
}

/// Registers or removes the login item. A no-op on Linux and in `--dev`, as in the
/// original.
pub fn set_open_at_login(enabled: bool, dev: bool) {
    let Some(auto) = build_auto_launch(dev) else {
        return;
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

/// The executable (or `.app` bundle on macOS) the login item should start.
fn launch_path() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    #[cfg(target_os = "macos")]
    if let Some(bundle) = macos_bundle_path(&exe) {
        return Some(bundle.to_string_lossy().into_owned());
    }
    Some(exe.to_string_lossy().into_owned())
}

/// Resolves `<bundle>.app` from `<bundle>.app/Contents/MacOS/<bin>`.
#[cfg(any(target_os = "macos", test))]
fn macos_bundle_path(exe: &Path) -> Option<&Path> {
    let macos_dir = exe.parent()?;
    if macos_dir.file_name()?.to_str()? != "MacOS" {
        return None;
    }
    let contents_dir = macos_dir.parent()?;
    if contents_dir.file_name()?.to_str()? != "Contents" {
        return None;
    }
    let bundle = contents_dir.parent()?;
    (bundle.extension()?.to_str()? == "app").then_some(bundle)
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

/// Opens a web or mail link in the default application; anything else is refused.
pub fn open_url(url: &str) {
    match url::Url::parse(url) {
        Ok(parsed) if matches!(parsed.scheme(), "http" | "https" | "mailto") => {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_macos_app_bundle_from_executable() {
        let exe = Path::new("/Applications/WeBeep Sync.app/Contents/MacOS/webeep-sync");
        assert_eq!(
            macos_bundle_path(exe),
            Some(Path::new("/Applications/WeBeep Sync.app"))
        );
        assert_eq!(
            macos_bundle_path(Path::new("/usr/local/bin/webeep-sync")),
            None
        );
    }
}
