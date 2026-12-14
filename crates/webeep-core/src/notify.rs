//! Deciding which desktop notifications to show, and their text. The showing itself is
//! platform code. Port of the notification logic in `src/index.ts`.

use crate::events::NewFilesList;
use crate::i18n::{Namespace, Translator};
use crate::moodle::MoodleNotification;
use crate::store::{Persistence, SentNotification};

const WEEK_MS: i64 = 1000 * 60 * 60 * 24 * 7;

/// Records which notifications were already announced and returns the ones to announce
/// now: unread and never announced. Entries older than a week that WeBeep no longer
/// returns are forgotten.
pub fn take_unannounced(
    persistence: &mut Persistence,
    notifications: &[MoodleNotification],
    now_ms: i64,
) -> Vec<MoodleNotification> {
    persistence.sent_message_notifications.retain(|id, sent| {
        !(sent.sent_timestamp < now_ms - WEEK_MS && !notifications.iter().any(|n| n.id == *id))
    });
    let fresh: Vec<MoodleNotification> = notifications
        .iter()
        .filter(|n| !n.read && !persistence.sent_message_notifications.contains_key(&n.id))
        .cloned()
        .collect();
    for n in &fresh {
        persistence.sent_message_notifications.insert(
            n.id,
            SentNotification {
                sent_timestamp: now_ms,
            },
        );
    }
    fresh
}

/// Title and body of the "new files downloaded in background" notification.
///
/// As in the original, the title counts the files of the sync that just finished
/// (`batch_count`) while the body describes everything downloaded in background since the
/// window was last open (`accumulated`). `first_ever` is true until the first such
/// notification was shown; that one explains the feature instead of listing files.
#[must_use]
pub fn new_files_message(
    t: &Translator,
    accumulated: &NewFilesList,
    batch_count: usize,
    first_ever: bool,
) -> (String, String) {
    let files = accumulated;
    let count = i64::try_from(batch_count).unwrap_or(i64::MAX);
    let ns = Namespace::Notifications;
    let body = if first_ever {
        t.t(ns, "newFiles.body.firstNotification")
    } else if let (1, Some((course, Some(first)))) =
        (count, files.first().map(|(c, l)| (c, l.first())))
    {
        t.t_with(
            ns,
            "newFiles.body.singleFile",
            None,
            &[("filename", &first.filename), ("coursename", course)],
        )
    } else if count == 1 {
        t.t(ns, "newFiles.body.default")
    } else if files.len() == 1 {
        let course = files.keys().next().map_or("", String::as_str);
        t.t_with(
            ns,
            "newFiles.body.singleCourse",
            None,
            &[("coursename", course)],
        )
    } else {
        t.t_count(
            ns,
            "newFiles.body.multipleCourses",
            i64::try_from(files.len()).unwrap_or(i64::MAX),
        )
    };
    let title = t.t_count(ns, "newFiles.notificationTitle", count);
    (title, body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::NewFile;
    use crate::i18n::Language;

    fn notification(id: i64, read: bool) -> MoodleNotification {
        MoodleNotification {
            id,
            title: format!("n{id}"),
            htmlbody: String::new(),
            timecreated: 0,
            read,
            url: String::new(),
            courseid: None,
        }
    }

    #[test]
    fn announces_each_unread_notification_once() {
        let mut p = Persistence::default();
        let list = [notification(1, false), notification(2, true)];
        assert_eq!(take_unannounced(&mut p, &list, 1000).len(), 1);
        assert!(take_unannounced(&mut p, &list, 2000).is_empty());
    }

    #[test]
    fn forgets_old_entries_no_longer_listed() {
        let mut p = Persistence::default();
        p.sent_message_notifications
            .insert(9, SentNotification { sent_timestamp: 0 });
        p.sent_message_notifications.insert(
            8,
            SentNotification {
                sent_timestamp: WEEK_MS * 2,
            },
        );
        take_unannounced(&mut p, &[], WEEK_MS * 2 + 1);
        assert!(!p.sent_message_notifications.contains_key(&9));
        assert!(p.sent_message_notifications.contains_key(&8));
    }

    #[test]
    fn new_files_text() {
        let t = Translator::new(Language::En);
        let mut files = NewFilesList::new();
        let file = |n: &str| NewFile {
            filename: n.into(),
            absolute_path: n.into(),
            filesize: 1,
            updated: false,
        };
        files.insert("Analisi".into(), vec![file("a.pdf")]);
        assert_eq!(
            new_files_message(&t, &files, 1, false),
            (
                "A new file have been downloaded".into(),
                "a.pdf has been downloaded in Analisi".into()
            )
        );
        files.insert("Fisica".into(), vec![file("b.pdf")]);
        assert_eq!(
            new_files_message(&t, &files, 2, false).1,
            "New files for 2 different courses"
        );
        assert_eq!(
            new_files_message(&t, &files, 2, false).0,
            "2 new files have been downloaded"
        );
        assert_eq!(
            new_files_message(&t, &files, 2, true).1,
            t.t(Namespace::Notifications, "newFiles.body.firstNotification")
        );
    }
}
