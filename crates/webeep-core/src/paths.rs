//! A faithful port of the parts of Node's `path.posix` the original app relied on.
//!
//! The folder layout WeBeep Sync produces on disk is a function of `path.join`,
//! `path.extname` and `path.basename`. Using [`std::path`] instead would change where
//! files land for inputs with `.`/`..` segments, doubled slashes, or dot-files, so these
//! functions reproduce Node's algorithms on `/`-separated strings. Conversion to an OS
//! path happens once, at the filesystem boundary ([`to_os_relative`]).

use std::path::PathBuf;

/// `path.posix.normalize`.
#[must_use]
pub fn normalize(path: &str) -> String {
    if path.is_empty() {
        return ".".to_owned();
    }
    let is_absolute = path.starts_with('/');
    let trailing_separator = path.ends_with('/');

    let mut segments: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if segments.last().is_some_and(|last| *last != "..") {
                    segments.pop();
                } else if !is_absolute {
                    segments.push("..");
                }
            }
            other => segments.push(other),
        }
    }
    let mut normalized = segments.join("/");

    if normalized.is_empty() {
        return match (is_absolute, trailing_separator) {
            (true, _) => "/".to_owned(),
            (false, true) => "./".to_owned(),
            (false, false) => ".".to_owned(),
        };
    }
    if trailing_separator {
        normalized.push('/');
    }
    if is_absolute {
        normalized.insert(0, '/');
    }
    normalized
}

/// `path.posix.join`: joins the non-empty parts with `/` and normalizes the result.
#[must_use]
pub fn join<S: AsRef<str>>(parts: &[S]) -> String {
    let joined = parts
        .iter()
        .map(AsRef::as_ref)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("/");
    if joined.is_empty() {
        ".".to_owned()
    } else {
        normalize(&joined)
    }
}

/// `path.posix.extname`, ported statement for statement (including its handling of
/// dot-files and `..`).
#[must_use]
pub fn extname(path: &str) -> &str {
    let bytes = path.as_bytes();
    let mut start_dot: Option<usize> = None;
    let mut start_part = 0;
    let mut end: Option<usize> = None;
    let mut matched_slash = true;
    // 0: no non-dot character seen before the dot, 1: a second dot was seen, -1: a
    // non-dot character precedes the dot. Mirrors Node's `preDotState`.
    let mut pre_dot_state: i8 = 0;

    for i in (0..bytes.len()).rev() {
        let byte = bytes[i];
        if byte == b'/' {
            if !matched_slash {
                start_part = i + 1;
                break;
            }
            continue;
        }
        if end.is_none() {
            matched_slash = false;
            end = Some(i + 1);
        }
        if byte == b'.' {
            if start_dot.is_none() {
                start_dot = Some(i);
            } else if pre_dot_state != 1 {
                pre_dot_state = 1;
            }
        } else if start_dot.is_some() {
            pre_dot_state = -1;
        }
    }

    match (start_dot, end) {
        (Some(dot), Some(end))
            if pre_dot_state != 0
                && !(pre_dot_state == 1 && dot + 1 == end && dot == start_part + 1) =>
        {
            &path[dot..end]
        }
        _ => "",
    }
}

/// `path.posix.basename(path, suffix)`.
#[must_use]
pub fn basename<'a>(path: &'a str, suffix: &str) -> &'a str {
    let bytes = path.as_bytes();
    let mut start = 0;
    let mut matched_slash = true;

    if !suffix.is_empty() && suffix.len() <= path.len() {
        if suffix == path {
            return "";
        }
        let suffix = suffix.as_bytes();
        let mut ext_idx = suffix.len() as isize - 1;
        let mut first_non_slash_end: Option<usize> = None;
        let mut end: Option<usize> = None;
        for i in (0..bytes.len()).rev() {
            let byte = bytes[i];
            if byte == b'/' {
                if !matched_slash {
                    start = i + 1;
                    break;
                }
            } else {
                if first_non_slash_end.is_none() {
                    matched_slash = false;
                    first_non_slash_end = Some(i + 1);
                }
                if ext_idx >= 0 {
                    if byte == suffix[ext_idx as usize] {
                        ext_idx -= 1;
                        if ext_idx == -1 {
                            end = Some(i);
                        }
                    } else {
                        ext_idx = -1;
                        end = first_non_slash_end;
                    }
                }
            }
        }
        let end = match end {
            Some(end) if end == start => first_non_slash_end.unwrap_or(path.len()),
            Some(end) => end,
            None => path.len(),
        };
        return path.get(start..end).unwrap_or("");
    }

    let mut end: Option<usize> = None;
    for i in (0..bytes.len()).rev() {
        if bytes[i] == b'/' {
            if !matched_slash {
                start = i + 1;
                break;
            }
        } else if end.is_none() {
            matched_slash = false;
            end = Some(i + 1);
        }
    }
    end.map_or("", |end| &path[start..end])
}

/// Converts a `/`-separated relative path produced by [`join`] into an OS path.
///
/// Empty and `.` segments are dropped. `..` segments are dropped too: Moodle content is
/// untrusted input and must never resolve outside the download folder.
#[must_use]
pub fn to_os_relative(path: &str) -> PathBuf {
    path.split('/')
        .filter(|segment| !matches!(*segment, "" | "." | ".."))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn join_matches_node() {
        assert_eq!(join(&["Module", "/"]), "Module/");
        assert_eq!(join(&["Course", "Group/Module/"]), "Course/Group/Module/");
        assert_eq!(join(&["a", "", "b"]), "a/b");
        assert_eq!(join(&["", ""]), ".");
        assert_eq!(join(&["a/./b", "../c"]), "a/c");
        assert_eq!(join(&["..", "a"]), "../a");
        assert_eq!(join(&["/a", "../../b"]), "/b");
        assert_eq!(join(&["a//b", "c/"]), "a/b/c/");
    }

    #[test]
    fn extname_matches_node() {
        assert_eq!(extname("file.pdf"), ".pdf");
        assert_eq!(extname("a.b.c"), ".c");
        assert_eq!(extname(".bashrc"), "");
        assert_eq!(extname("file."), ".");
        assert_eq!(extname(".."), "");
        assert_eq!(extname("..x"), ".x");
        assert_eq!(extname("noext"), "");
        assert_eq!(extname("dir.d/file"), "");
        assert_eq!(extname("dir/file.txt/"), ".txt");
    }

    #[test]
    fn basename_matches_node() {
        assert_eq!(basename("file.pdf", ".pdf"), "file");
        assert_eq!(basename("file.pdf", ""), "file.pdf");
        assert_eq!(basename(".pdf", ".pdf"), "");
        assert_eq!(basename("a/b/c.txt", ".txt"), "c");
        assert_eq!(basename("a/b/", ""), "b");
        assert_eq!(basename("x.txt", ".md"), "x.txt");
    }

    #[test]
    fn os_relative_never_escapes() {
        let path = to_os_relative("../../etc/./passwd");
        assert_eq!(path, PathBuf::from("etc").join("passwd"));
    }
}
