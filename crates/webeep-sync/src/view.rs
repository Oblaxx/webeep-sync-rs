//! Pure view-model logic: what the sync panel shows, and text formatting for the UI.

use std::sync::LazyLock;

use regex::Regex;
use webeep_core::download::Progress;
use webeep_core::i18n::{Namespace, Translator};
use webeep_core::util::{Elapsed, format_size};
use webeep_core::{DownloadState, NewFilesList, SyncResult};

/// Autosync interval choices, in hours, in the order of the combo box.
pub const INTERVAL_HOURS: [i64; 7] = [1, 2, 8, 12, 24, 48, 168];
const HOUR_MS: i64 = 60 * 60 * 1000;

/// Combo box index for an interval, or -1 when it is not one of the choices.
#[must_use]
pub fn interval_index(interval_ms: i64) -> i32 {
    INTERVAL_HOURS
        .iter()
        .position(|&h| h * HOUR_MS == interval_ms)
        .map_or(-1, |i| i32::try_from(i).unwrap_or(-1))
}

/// Interval in milliseconds for a combo box index.
#[must_use]
pub fn interval_ms(index: i32) -> Option<i64> {
    usize::try_from(index)
        .ok()
        .and_then(|i| INTERVAL_HOURS.get(i))
        .map(|h| h * HOUR_MS)
}

/// Which "new files" list the panel refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilesSource {
    /// Downloaded by the last sync while the window was open.
    LastSync,
    /// Downloaded in background while the window was closed.
    Background,
}

/// What the sync panel shows.
#[derive(Debug, Clone, PartialEq)]
pub enum Panel {
    Message { text: String, error: bool },
    Progress(Progress),
    NewFiles { text: String, source: FilesSource },
}

/// Everything the sync panel depends on. Port of the state in `SyncProgress.tsx`.
#[derive(Debug, Default)]
pub struct SyncView {
    pub state: Option<DownloadState>,
    pub result: Option<SyncResult>,
    pub last_files: NewFilesList,
    pub background_files: NewFilesList,
    /// Last progress received; like the original, it is kept after the sync ends.
    pub progress: Option<Progress>,
}

fn count(files: &NewFilesList) -> i64 {
    i64::try_from(files.values().map(Vec::len).sum::<usize>()).unwrap_or(i64::MAX)
}

fn result_key(result: SyncResult) -> &'static str {
    match result {
        SyncResult::Success => "success",
        SyncResult::Stopped => "stopped",
        SyncResult::NetworkError => "networkError",
        SyncResult::FsError => "fsError",
        SyncResult::UnknownError => "unknownError",
    }
}

fn state_key(state: DownloadState) -> &'static str {
    match state {
        DownloadState::Idle => "idle",
        DownloadState::FetchingCourses => "fetchingCourses",
        DownloadState::FetchingFiles => "fetchingFiles",
        DownloadState::Downloading => "downloading",
    }
}

impl SyncView {
    /// The `switch (downloadState)` of `SyncProgress.tsx`, fall-throughs included.
    #[must_use]
    pub fn panel(&self, t: &Translator, connected: bool, logged_in: bool) -> Panel {
        let ns = Namespace::Client;
        let state = self.state.unwrap_or(DownloadState::Idle);
        let status = |s: DownloadState| Panel::Message {
            text: t.t(ns, &format!("syncProgress.statusMessage.{}", state_key(s))),
            error: false,
        };
        match state {
            DownloadState::Idle => {
                if let Some(result) = self.result {
                    let files = count(&self.last_files);
                    if result == SyncResult::Success && files != 0 {
                        return Panel::NewFiles {
                            text: t.t_count(ns, "syncProgress.newFiles", files),
                            source: FilesSource::LastSync,
                        };
                    }
                    return Panel::Message {
                        text: t.t(
                            ns,
                            &format!("syncProgress.resultMessage.{}", result_key(result)),
                        ),
                        error: result != SyncResult::Success,
                    };
                }
                let background = count(&self.background_files);
                if background != 0 {
                    return Panel::NewFiles {
                        text: t.t_count(ns, "syncProgress.prevNewFiles", background),
                        source: FilesSource::Background,
                    };
                }
                if !connected {
                    return Panel::Message {
                        text: t.t(ns, "syncProgress.noConnection"),
                        error: false,
                    };
                }
                if !logged_in {
                    return Panel::Message {
                        text: t.t(ns, "syncProgress.noLogin"),
                        error: false,
                    };
                }
                // falls through to the downloading case
                self.progress
                    .clone()
                    .map_or_else(|| status(state), Panel::Progress)
            }
            DownloadState::Downloading => self
                .progress
                .clone()
                .map_or_else(|| status(state), Panel::Progress),
            other => status(other),
        }
    }

    #[must_use]
    pub fn files(&self, source: FilesSource) -> &NewFilesList {
        match source {
            FilesSource::LastSync => &self.last_files,
            FilesSource::Background => &self.background_files,
        }
    }
}

/// "Last synced" text. Port of `readableTime`'s strings.
#[must_use]
pub fn elapsed_text(t: &Translator, elapsed: Elapsed) -> String {
    let ns = Namespace::Client;
    let key = "mainView.readableTime";
    match elapsed {
        Elapsed::Never => t.t(ns, &format!("{key}.never")),
        Elapsed::Now => t.t(ns, &format!("{key}.now")),
        Elapsed::Minutes(n) => t.t_count(ns, &format!("{key}.minute"), n),
        Elapsed::Hours(n) => t.t_count(ns, &format!("{key}.hour"), n),
        Elapsed::Days(n) => t.t_count(ns, &format!("{key}.day"), n),
        Elapsed::Months => t.t(ns, &format!("{key}.months")),
    }
}

/// `"1.2MB/5.0MB · 24.0%"`.
#[must_use]
pub fn progress_text(downloaded: u64, total: u64) -> String {
    format!(
        "{}/{} · {}%",
        format_size(downloaded as f64),
        format_size(total as f64),
        percent(downloaded, total)
    )
}

/// `Math.floor(perc * 1000) / 10`, with 0/0 shown as 0.
#[must_use]
pub fn percent(downloaded: u64, total: u64) -> f64 {
    if total == 0 {
        return 0.0;
    }
    (downloaded as f64 / total as f64 * 1000.0).floor() / 10.0
}

#[must_use]
pub fn ratio(downloaded: u64, total: u64) -> f32 {
    if total == 0 {
        0.0
    } else {
        (downloaded as f64 / total as f64).clamp(0.0, 1.0) as f32
    }
}

/// The course colour of the original: `hsl(index * 40, 80%, 55%)`.
#[must_use]
pub fn course_color(index: usize) -> (u8, u8, u8) {
    let hue = (index as f64 * 40.0) % 360.0;
    let (s, l) = (0.8, 0.55);
    let c = (1.0 - (2.0 * l - 1.0_f64).abs()) * s;
    let x = c * (1.0 - ((hue / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match hue {
        h if h < 60.0 => (c, x, 0.0),
        h if h < 120.0 => (x, c, 0.0),
        h if h < 180.0 => (0.0, c, x),
        h if h < 240.0 => (0.0, x, c),
        h if h < 300.0 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let to = |v: f64| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    (to(r), to(g), to(b))
}

static DROPPED_BLOCKS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?is)<(script|style|head)\b.*?</(script|style|head)\s*>").expect("static regex")
});
static LINE_BREAKS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)<br\s*/?>|</(p|div|li|h[1-6]|tr|blockquote)\s*>").expect("static regex")
});
static TAGS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<[^>]*>").expect("static regex"));
static NUMERIC_ENTITY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"&#(x[0-9a-fA-F]+|[0-9]+);").expect("static regex"));
static BLANK_LINES: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\n[ \t]*\n(\s*\n)+").expect("static regex"));

/// Plain-text rendering of a forum-post notification body.
#[must_use]
pub fn html_to_text(html: &str) -> String {
    let text = DROPPED_BLOCKS.replace_all(html, "");
    let text = LINE_BREAKS.replace_all(&text, "\n");
    let text = TAGS.replace_all(&text, "");
    let text = NUMERIC_ENTITY.replace_all(&text, |caps: &regex::Captures<'_>| {
        let code = &caps[1];
        let value = code.strip_prefix(['x', 'X']).map_or_else(
            || code.parse().ok(),
            |hex| u32::from_str_radix(hex, 16).ok(),
        );
        value
            .and_then(char::from_u32)
            .map(String::from)
            .unwrap_or_default()
    });
    let text = text
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&amp;", "&");
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    BLANK_LINES
        .replace_all(lines.join("\n").trim(), "\n\n")
        .into_owned()
}

/// `14/12/2026, 11:30`, the it-IT short date-time the original showed.
#[must_use]
pub fn format_timestamp(seconds: i64) -> String {
    use chrono::TimeZone as _;
    chrono::Local
        .timestamp_opt(seconds, 0)
        .single()
        .map(|d| d.format("%-d/%-m/%Y, %H:%M").to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use webeep_core::i18n::Language;
    use webeep_core::{NewFile, download::FileProgress};

    fn t() -> Translator {
        Translator::new(Language::En)
    }

    fn list(n: usize) -> NewFilesList {
        let mut l = NewFilesList::new();
        l.insert(
            "C".into(),
            (0..n)
                .map(|i| NewFile {
                    filename: format!("{i}"),
                    absolute_path: i.to_string().into(),
                    filesize: 1,
                    updated: false,
                })
                .collect(),
        );
        l
    }

    #[test]
    fn idle_panel_follows_the_original_priorities() {
        let mut v = SyncView::default();
        assert_eq!(
            v.panel(&t(), true, false),
            Panel::Message {
                text: "Login to start syncing!".into(),
                error: false
            }
        );
        assert_eq!(
            v.panel(&t(), false, true),
            Panel::Message {
                text: "Waiting for connection...".into(),
                error: false
            }
        );
        assert_eq!(
            v.panel(&t(), true, true),
            Panel::Message {
                text: "Ready to download".into(),
                error: false
            }
        );

        v.background_files = list(3);
        assert_eq!(
            v.panel(&t(), false, false),
            Panel::NewFiles {
                text: "3 new files downloaded in background".into(),
                source: FilesSource::Background
            }
        );

        v.result = Some(SyncResult::Success);
        assert_eq!(
            v.panel(&t(), true, true),
            Panel::Message {
                text: "Everything is up to date!".into(),
                error: false
            }
        );
        v.last_files = list(1);
        assert_eq!(
            v.panel(&t(), true, true),
            Panel::NewFiles {
                text: "1 new file downloaded".into(),
                source: FilesSource::LastSync
            }
        );
        v.result = Some(SyncResult::NetworkError);
        assert!(matches!(
            v.panel(&t(), true, true),
            Panel::Message { error: true, .. }
        ));
    }

    #[test]
    fn busy_states_show_status_or_progress() {
        let mut v = SyncView {
            state: Some(DownloadState::FetchingFiles),
            ..Default::default()
        };
        assert_eq!(
            v.panel(&t(), true, true),
            Panel::Message {
                text: "Looking for new files to download...".into(),
                error: false
            }
        );
        v.state = Some(DownloadState::Downloading);
        let progress = Progress {
            downloaded: 1,
            total: 2,
            files: vec![FileProgress {
                filename: "a".into(),
                absolute_path: "a".into(),
                downloaded: 1,
                total: 2,
            }],
        };
        v.progress = Some(progress.clone());
        assert_eq!(v.panel(&t(), true, true), Panel::Progress(progress));
    }

    #[test]
    fn intervals_round_trip() {
        assert_eq!(interval_index(2 * HOUR_MS), 1);
        assert_eq!(interval_index(3 * HOUR_MS), -1);
        assert_eq!(interval_ms(6), Some(168 * HOUR_MS));
        assert_eq!(interval_ms(-1), None);
    }

    #[test]
    fn colors_match_css_hsl() {
        assert_eq!(course_color(0), (232, 48, 48)); // hsl(0, 80%, 55%)
        assert_eq!(course_color(3), (48, 232, 48)); // hsl(120, 80%, 55%)
        assert_eq!(course_color(9), (232, 48, 48)); // 360deg wraps to red
    }

    #[test]
    fn notification_html_becomes_text() {
        let html = r#"<div class="forum-post"><p>Ciao &amp; benvenuti<br/>riga 2</p><p>&#232; tutto &lt;ok&gt;</p><script>x()</script></div>"#;
        assert_eq!(html_to_text(html), "Ciao & benvenuti\nriga 2\nè tutto <ok>");
    }

    #[test]
    fn percentages_floor_like_the_original() {
        assert_eq!(percent(1, 3), 33.3);
        assert_eq!(percent(0, 0), 0.0);
        assert_eq!(progress_text(1500, 3000), "1.5kB/3.0kB · 50%");
    }
}
