//! Log setup. Port of `src/modules/logger.ts`: one file per run in `app_logs/`, level from
//! `--log=NONE|WARN|INFO|DEBUG` (default INFO), and console output instead in `--dev`.

use std::path::Path;
use std::sync::Mutex;

use tracing_subscriber::EnvFilter;

pub fn init(data_dir: &Path, dev: bool, args: &[String]) {
    let level = args
        .iter()
        .find_map(|a| a.strip_prefix("--log="))
        .map_or("info", |level| match level {
            "NONE" => "off",
            "WARN" => "warn",
            "DEBUG" => "debug",
            _ => "info",
        });
    let filter = EnvFilter::try_from_env("WEBEEP_SYNC_LOG").unwrap_or_else(|_| {
        EnvFilter::new(format!("warn,webeep_core={level},webeep_sync={level}"))
    });

    let builder = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(true);
    if dev {
        builder.with_writer(std::io::stderr).init();
        return;
    }

    let folder = data_dir.join("app_logs");
    let file = std::fs::create_dir_all(&folder).and_then(|()| {
        let name = chrono::Utc::now()
            .format("%Y-%m-%dT%H.%M.%S.log")
            .to_string();
        std::fs::File::create(folder.join(name))
    });
    match file {
        Ok(file) => builder
            .with_ansi(false)
            .with_writer(Mutex::new(file))
            .init(),
        Err(_) => builder.with_writer(std::io::stderr).init(),
    }
    tracing::info!("-- WeBeep Sync LOG BEGIN -- Log Level: {level}");
}
