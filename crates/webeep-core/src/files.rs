//! Turning `core_course_get_contents` into the list of files to keep on disk.
//!
//! Port of `MoodleClient.getFileInfos`; the folder layout it produces is the contract
//! with every existing WeBeep Sync download folder, so it is covered by the differential
//! parity tests in `tests/parity.rs`.

use serde::{Deserialize, Deserializer, Serialize};

use crate::paths;
use crate::util::sanitize_path;

/// Module types whose contents are never downloaded, to avoid junk files.
pub const EXCLUDED_MODNAMES: [&str; 8] = [
    "page", "forum", "url", "wooclap", "choice", "feedback", "label", "lesson",
];

/// WeBeep sends `null` for fields that do not apply (e.g. `filepath` on links). The
/// original never looked at them, so a `null` must not reject the whole course.
fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// One section of a course as returned by `core_course_get_contents`.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Section {
    #[serde(default)]
    pub id: i64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub modules: Vec<Module>,
}

/// One activity or resource inside a [`Section`].
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Module {
    #[serde(default)]
    pub id: i64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub modname: String,
    /// Absent for modules without downloadable content.
    pub contents: Option<Vec<Content>>,
}

/// One entry of a module's `contents`.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Content {
    #[serde(rename = "type")]
    #[serde(default, deserialize_with = "null_as_default")]
    pub kind: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub filename: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub filepath: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub filesize: u64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub fileurl: String,
    #[serde(default)]
    pub timecreated: Option<i64>,
    #[serde(default)]
    pub timemodified: Option<i64>,
}

/// A file that belongs in the download folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileInfo {
    pub coursename: String,
    pub filename: String,
    /// `/`-separated folder relative to the download folder, as Node's `path.join` built it.
    pub filepath: String,
    pub filesize: u64,
    pub fileurl: String,
    pub timecreated: Option<i64>,
    pub timemodified: Option<i64>,
    /// The file already exists locally and is being replaced by a newer version.
    #[serde(default)]
    pub updating: bool,
}

impl FileInfo {
    /// `/`-separated path of the file relative to the download folder.
    #[must_use]
    pub fn relative_path(&self) -> String {
        paths::join(&[self.filepath.as_str(), self.filename.as_str()])
    }
}

/// Builds the file list for one course, with the same naming, foldering, sanitizing and
/// de-duplication rules as the original.
#[must_use]
pub fn build_file_infos(course_name: &str, sections: &[Section]) -> Vec<FileInfo> {
    let mut files: Vec<FileInfo> = Vec::new();

    for section in sections {
        for module in &section.modules {
            if EXCLUDED_MODNAMES.contains(&module.modname.as_str()) {
                continue;
            }
            let Some(contents) = &module.contents else {
                continue;
            };

            for content in contents {
                if content.kind != "file" {
                    continue;
                }

                let mut filename = content.filename.clone();
                let mut filepath = content.filepath.clone();

                // A single-file resource is shown on WeBeep under the module name.
                if module.modname == "resource" && contents.len() == 1 {
                    filename = format!("{}{}", module.name, paths::extname(&filename));
                } else {
                    filepath = paths::join(&[module.name.as_str(), filepath.as_str()]);
                }

                filename = filename.replace(['/', '\\'], "_");

                // "Materiali"-like sections are the only folder in many courses, so they
                // do not get a folder of their own.
                if !section.name.to_lowercase().contains("material") {
                    filepath = paths::join(&[section.name.as_str(), filepath.as_str()]);
                }
                filepath = paths::join(&[course_name, filepath.as_str()]);

                filename = sanitize_path(&filename);
                filepath = sanitize_path(&filepath);

                let mut i = 1usize;
                while files
                    .iter()
                    .any(|f| f.filepath == filepath && f.filename == filename)
                {
                    let ext = paths::extname(&filename).to_owned();
                    let mut base = paths::basename(&filename, &ext).to_owned();
                    if i > 1 {
                        // drop the " (n)" appended on the previous iteration
                        let suffix_len = 3 + (i - 1).to_string().len();
                        base.truncate(base.len().saturating_sub(suffix_len));
                    }
                    filename = format!("{base} ({i}){ext}");
                    i += 1;
                }

                files.push(FileInfo {
                    coursename: course_name.to_owned(),
                    filename,
                    filepath,
                    filesize: content.filesize,
                    fileurl: content.fileurl.clone(),
                    timecreated: content.timecreated,
                    timemodified: content.timemodified,
                    updating: false,
                });
            }
        }
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, path: &str) -> Content {
        Content {
            kind: "file".into(),
            filename: name.into(),
            filepath: path.into(),
            filesize: 10,
            fileurl: format!("https://x/{name}"),
            timecreated: Some(1),
            timemodified: Some(2),
        }
    }

    #[test]
    fn single_resource_takes_module_name() {
        let sections = vec![Section {
            id: 1,
            name: "Materiali".into(),
            modules: vec![Module {
                id: 1,
                name: "Lezione 1".into(),
                modname: "resource".into(),
                contents: Some(vec![file("slides_v2.pdf", "/")]),
            }],
        }];
        let files = build_file_infos("Analisi", &sections);
        assert_eq!(files[0].filename, "Lezione 1.pdf");
        assert_eq!(files[0].filepath, "Analisi/");
        assert_eq!(files[0].relative_path(), "Analisi/Lezione 1.pdf");
    }

    #[test]
    fn duplicates_get_numbered() {
        let sections = vec![Section {
            id: 1,
            name: "Week 1".into(),
            modules: vec![Module {
                id: 1,
                name: "Folder".into(),
                modname: "folder".into(),
                contents: Some(vec![
                    file("a.pdf", "/"),
                    file("a.pdf", "/"),
                    file("a.pdf", "/"),
                ]),
            }],
        }];
        let names: Vec<_> = build_file_infos("C", &sections)
            .into_iter()
            .map(|f| f.filename)
            .collect();
        assert_eq!(names, ["a.pdf", "a (1).pdf", "a (2).pdf"]);
    }

    #[test]
    fn excluded_and_non_files_are_skipped() {
        let mut url = file("x", "/");
        url.kind = "url".into();
        let sections = vec![Section {
            id: 1,
            name: "S".into(),
            modules: vec![
                Module {
                    id: 1,
                    name: "F".into(),
                    modname: "forum".into(),
                    contents: Some(vec![file("f.pdf", "/")]),
                },
                Module {
                    id: 2,
                    name: "R".into(),
                    modname: "folder".into(),
                    contents: Some(vec![url]),
                },
                Module {
                    id: 3,
                    name: "E".into(),
                    modname: "folder".into(),
                    contents: None,
                },
            ],
        }];
        assert!(build_file_infos("C", &sections).is_empty());
    }

    #[test]
    fn real_moodle_nulls_are_tolerated() {
        let sections: Vec<Section> = serde_json::from_str(
            r#"[{"id":1,"name":"S","modules":[
                {"id":1,"name":"Link","modname":"url","contents":[
                    {"type":"url","filename":"x","filepath":null,"filesize":0,"fileurl":"u",
                     "timecreated":null,"timemodified":null}]},
                {"id":2,"name":"F","modname":"folder","contents":[
                    {"type":"file","filename":"a.pdf","filepath":null,"filesize":null,"fileurl":"u"}]},
                {"id":3,"name":"E","modname":"folder","contents":null}
            ]}]"#,
        )
        .expect("nulls must not reject the whole course");
        let files = build_file_infos("C", &sections);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].relative_path(), "C/S/F/a.pdf");
    }
}
