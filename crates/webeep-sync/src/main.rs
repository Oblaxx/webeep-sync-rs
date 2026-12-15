//! WeBeep Sync: keeps the files of your WeBeep (PoliMi Moodle) courses synced in a local
//! folder. Native Rust port of <https://github.com/toto04/webeep-sync>.

// No console window on Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app_dirs;
mod desktop;
mod dev_hooks;
mod instance;
mod logging;
mod login_window;
mod post_text;
mod token_store;
mod tray;
mod ui;
mod view;

use std::process::ExitCode;
use std::sync::Arc;

use webeep_core::moodle::WEBEEP_BASE_URL;
use webeep_core::{Core, CoreConfig, SettingsDefaults};

mod generated {
    // Code generated from ui/*.slint.
    #![allow(missing_debug_implementations, clippy::all, clippy::todo)]
    slint::include_modules!();
}
pub use generated::*;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == login_window::LOGIN_WINDOW_FLAG) {
        return login_window::run();
    }

    let dev = args.iter().any(|a| a == "--dev");
    let tray_only = args
        .iter()
        .any(|a| a == desktop::TRAY_ONLY_FLAG || a == "--hidden");
    let data_dir = app_dirs::data_dir();
    logging::init(&data_dir, dev, &args);

    // exits if another instance is already open, after asking it to show its window
    let instance = match instance::acquire(&data_dir) {
        Ok(instance::Instance::AlreadyRunning) => {
            tracing::info!("another instance is running, focusing it");
            return ExitCode::SUCCESS;
        }
        Ok(instance::Instance::Primary(primary)) => Some(primary),
        Err(error) => {
            tracing::warn!(%error, "single-instance check unavailable");
            None
        }
    };

    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(4)
        .enable_all()
        .thread_name("webeep-sync")
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            tracing::error!(%error, "cannot start the async runtime");
            return ExitCode::FAILURE;
        }
    };

    let config = CoreConfig {
        store_path: data_dir.join("store.json"),
        defaults: SettingsDefaults {
            download_path: app_dirs::default_download_path(),
            language: app_dirs::default_language(),
        },
        base_url: std::env::var("WEBEEP_SYNC_BASE_URL")
            .unwrap_or_else(|_| WEBEEP_BASE_URL.to_owned()),
    };
    let core = match Core::new(
        &config,
        Box::new(token_store::KeyringTokenStore::new(&data_dir)),
        Box::new(login_window::ProcessLoginLauncher),
        Arc::new(ui::dispatch),
    ) {
        Ok(core) => core,
        Err(error) => {
            tracing::error!(%error, "cannot load the settings store");
            return ExitCode::FAILURE;
        }
    };
    let background = core.clone();
    let app = match ui::App::start(
        core,
        runtime.handle().clone(),
        ui::LaunchOptions { dev, tray_only },
    ) {
        Ok(app) => app,
        Err(error) => {
            tracing::error!(%error, "cannot create the window");
            return ExitCode::FAILURE;
        }
    };
    // Only now can engine events reach the window: the UI backend exists.
    {
        let _guard = runtime.enter();
        background.start_background_tasks();
    }
    if let Some(instance) = instance {
        instance.listen(ui::request_show);
    }
    dev_hooks::install(&app);
    tracing::info!("App ready!");

    let result = slint::run_event_loop_until_quit();
    drop(app);
    runtime.shutdown_timeout(std::time::Duration::from_secs(1));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(%error, "event loop failed");
            ExitCode::FAILURE
        }
    }
}
