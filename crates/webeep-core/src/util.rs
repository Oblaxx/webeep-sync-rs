//! Small pure helpers ported from `src/util.ts` and `src/client/views/MainView.tsx`.

use std::sync::LazyLock;

use regex::Regex;

static INVALID_WHITESPACE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\n\t\r]+").expect("static regex"));
static INVALID_WINDOWS_CHARS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"[:*?"<>|]"#).expect("static regex"));
static PADDED_SLASH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r" *\.? */ *").expect("static regex"));
static PADDED_BACKSLASH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r" *\.? *\\ *").expect("static regex"));
static COURSE_DEFAULT_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\d+ - (.+) \(.+\)").expect("static regex"));

/// Replaces characters that break file systems (Windows especially) and strips spaces
/// and a trailing dot around path separators. Port of `sanitizePath`.
#[must_use]
pub fn sanitize_path(input: &str) -> String {
    let s = INVALID_WHITESPACE.replace_all(input, " ");
    let s = INVALID_WINDOWS_CHARS.replace_all(&s, "_");
    let s = PADDED_SLASH.replace_all(&s, "/");
    PADDED_BACKSLASH.replace_all(&s, "\\").into_owned()
}

/// The folder name a course gets by default: `"123 - Analisi I (Rossi)"` becomes
/// `"Analisi I"`. Port of `getDefaultName`.
#[must_use]
pub fn course_default_name(fullname: &str) -> &str {
    COURSE_DEFAULT_NAME
        .captures(fullname)
        .and_then(|captures| captures.get(1))
        .map_or(fullname, |m| m.as_str())
}

/// Human readable size with decimal units, e.g. `1.5MB`. Port of `formatSize`.
///
/// JavaScript's `toFixed(1)` rounds exact ties up where Rust's formatter rounds them to
/// even; a tie at one decimal is only representable in binary when the fractional part is
/// exactly `.25` or `.75`, so those two cases are rounded up by hand.
#[must_use]
pub fn format_size(bytes: f64) -> String {
    const SUFFIXES: [&str; 5] = ["B", "kB", "MB", "GB", "TB"];
    let mut size = bytes;
    let mut index = 0;
    while size > 1000.0 && index < SUFFIXES.len() - 1 {
        size /= 1000.0;
        index += 1;
    }
    format!("{}{}", js_to_fixed_1(size), SUFFIXES[index])
}

fn js_to_fixed_1(value: f64) -> String {
    let fraction = value.fract().abs();
    if value >= 0.0 && (fraction == 0.25 || fraction == 0.75) {
        format!("{:.1}", ((value * 10.0) + 0.5).floor() / 10.0)
    } else {
        format!("{value:.1}")
    }
}

/// Inserts zero-width spaces after `\`, `/` and `+` so long paths can wrap.
#[must_use]
pub fn breakable_string(input: &str) -> String {
    input
        .replace('\\', "\\\u{200B}")
        .replace('/', "/\u{200B}")
        .replace('+', "+\u{200B}")
}

/// How long ago the last sync happened, bucketed the way the main view shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Elapsed {
    Never,
    Now,
    Minutes(i64),
    Hours(i64),
    Days(i64),
    Months,
}

/// Port of `readableTime`. A `last_synced` of `None` or `0` means "never", as `!0` is true
/// in JavaScript.
#[must_use]
pub fn elapsed_since(last_synced_ms: Option<i64>, now_ms: i64) -> Elapsed {
    let Some(last) = last_synced_ms.filter(|&t| t != 0) else {
        return Elapsed::Never;
    };
    let seconds = (now_ms - last) as f64 / 1000.0;
    if seconds < 60.0 {
        return Elapsed::Now;
    }
    let minutes = (seconds / 60.0).floor();
    if minutes < 60.0 {
        return Elapsed::Minutes(minutes as i64);
    }
    let hours = (minutes / 60.0).floor();
    if hours < 24.0 {
        return Elapsed::Hours(hours as i64);
    }
    let days = (hours / 24.0).floor();
    if days < 31.0 {
        return Elapsed::Days(days as i64);
    }
    Elapsed::Months
}

/// Milliseconds since the Unix epoch, the unit every timestamp in the store uses.
#[must_use]
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// Why a folder name typed in the course list is rejected. Mirrors `checkInputValidity`
/// in `CourseRow.tsx`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderNameError {
    TooShort,
    TooLong,
    InvalidCharacters,
}

/// Validates a course folder name. Lengths are counted in UTF-16 units, like the
/// `input.value.length` the original checked.
pub fn validate_folder_name(name: &str) -> Result<(), FolderNameError> {
    let length = name.encode_utf16().count();
    if length < 1 {
        Err(FolderNameError::TooShort)
    } else if length >= 255 {
        Err(FolderNameError::TooLong)
    } else if name.contains([':', '*', '?', '"', '<', '>', '|']) {
        Err(FolderNameError::InvalidCharacters)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_examples() {
        assert_eq!(sanitize_path("a:b*c?d"), "a_b_c_d");
        assert_eq!(sanitize_path("Course /Group. /x"), "Course/Group/x");
        assert_eq!(sanitize_path("line\n\tbreak"), "line break");
        assert_eq!(sanitize_path("a \\ b"), "a\\b");
    }

    #[test]
    fn default_names() {
        assert_eq!(
            course_default_name("054321 - Analisi I (Rossi)"),
            "Analisi I"
        );
        assert_eq!(course_default_name("Plain name"), "Plain name");
    }

    #[test]
    fn format_size_rounds_like_javascript() {
        assert_eq!(format_size(0.0), "0.0B");
        assert_eq!(format_size(1000.0), "1000.0B");
        assert_eq!(format_size(1250.0), "1.3kB");
        assert_eq!(format_size(1750.0), "1.8kB");
        assert_eq!(format_size(1_500_000.0), "1.5MB");
        assert_eq!(format_size(5e15), "5000.0TB");
    }

    #[test]
    fn elapsed_buckets() {
        let now = 1_000_000_000_000;
        assert_eq!(elapsed_since(None, now), Elapsed::Never);
        assert_eq!(elapsed_since(Some(0), now), Elapsed::Never);
        assert_eq!(elapsed_since(Some(now - 59_000), now), Elapsed::Now);
        assert_eq!(elapsed_since(Some(now - 61_000), now), Elapsed::Minutes(1));
        assert_eq!(elapsed_since(Some(now - 3_600_000), now), Elapsed::Hours(1));
        assert_eq!(
            elapsed_since(Some(now - 86_400_000 * 2), now),
            Elapsed::Days(2)
        );
        assert_eq!(
            elapsed_since(Some(now - 86_400_000 * 40), now),
            Elapsed::Months
        );
    }

    #[test]
    fn folder_names() {
        assert_eq!(validate_folder_name(""), Err(FolderNameError::TooShort));
        assert_eq!(
            validate_folder_name(&"a".repeat(255)),
            Err(FolderNameError::TooLong)
        );
        assert_eq!(
            validate_folder_name("a:b"),
            Err(FolderNameError::InvalidCharacters)
        );
        assert_eq!(validate_folder_name("Analisi I"), Ok(()));
    }
}
