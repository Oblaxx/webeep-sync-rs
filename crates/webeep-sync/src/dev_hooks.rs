//! Test hooks driven by environment variables, used to verify the rendered UI without a
//! WeBeep account. Inert unless the variables are set.
//!
//! - `WEBEEP_SYNC_DEMO=main|progress|settings|notifications|newfiles|dark` fills the window
//!   with sample data and opens the named view.
//! - `WEBEEP_SYNC_SCREENSHOT=<file.png>` renders the window to a PNG and quits, after
//!   `WEBEEP_SYNC_SCREENSHOT_DELAY_MS` (default 1500).

use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle as _, ModelRc, VecModel};

use crate::ui::App;
use crate::{CourseItem, FileProgressItem, NewFileGroup, NewFileItem, NotificationItem, State};

pub fn install(app: &Rc<App>) {
    if let Ok(demo) = std::env::var("WEBEEP_SYNC_DEMO") {
        demo_data(app, &demo);
    }
    if let Ok(path) = std::env::var("WEBEEP_SYNC_SCREENSHOT") {
        let weak = Rc::downgrade(app);
        let delay = std::env::var("WEBEEP_SYNC_SCREENSHOT_DELAY_MS")
            .ok()
            .and_then(|d| d.parse().ok())
            .unwrap_or(1500);
        slint::Timer::single_shot(Duration::from_millis(delay), move || {
            if let Some(app) = weak.upgrade() {
                save_snapshot(&app, &path);
            }
            let _ = slint::quit_event_loop();
        });
    }
}

fn save_snapshot(app: &App, path: &str) {
    match app.window().window().take_snapshot() {
        Ok(buffer) => {
            let image = image::RgbaImage::from_raw(
                buffer.width(),
                buffer.height(),
                buffer.as_bytes().to_vec(),
            );
            match image.map(|img| img.save(path)) {
                Some(Ok(())) => eprintln!("screenshot saved to {path}"),
                Some(Err(error)) => eprintln!("cannot save screenshot: {error}"),
                None => eprintln!("cannot build screenshot image"),
            }
        }
        Err(error) => eprintln!("cannot take snapshot: {error}"),
    }
}

fn demo_data(app: &App, demo: &str) {
    let window = app.window();
    let state = window.global::<State>();
    state.set_logged_in(true);
    state.set_username("Ada Lovelace".into());
    state.set_elapsed("2 hours ago".into());
    let courses = [
        (
            "054321 - Analisi Matematica I (Rossi)",
            "Analisi Matematica I",
            true,
        ),
        (
            "054322 - Fisica Sperimentale (Bianchi)",
            "Fisica Sperimentale",
            true,
        ),
        (
            "054323 - Fondamenti di Informatica (Verdi)",
            "Informatica",
            false,
        ),
        (
            "054324 - Geometria e Algebra Lineare (Neri)",
            "Geometria",
            true,
        ),
    ];
    let items: Vec<CourseItem> = courses
        .iter()
        .enumerate()
        .map(|(i, (full, name, sync))| {
            let (r, g, b) = crate::view::course_color(i);
            CourseItem {
                id: i.to_string().into(),
                fullname: (*full).into(),
                name: (*name).into(),
                should_sync: *sync,
                accent: slint::Color::from_rgb_u8(r, g, b),
            }
        })
        .collect();
    state.set_courses(ModelRc::new(VecModel::from(items)));
    state.set_unread(1);
    state.set_notifications(ModelRc::new(VecModel::from(vec![
        NotificationItem {
            id: "1".into(),
            title: "Analisi I: esercitazione di venerdì spostata".into(),
            body: "Ciao a tutti,\nl'esercitazione di venerdì è spostata alle 14:15 in aula 3.1.\n\nBuono studio!".into(),
            date: "14/12/2026, 10:42".into(),
            url: "https://webeep.polimi.it/mod/forum/discuss.php?d=1".into(),
            read: false,
        },
        NotificationItem {
            id: "2".into(),
            title: "Fisica: caricati i risultati della prova in itinere".into(),
            body: "I risultati sono disponibili.".into(),
            date: "12/12/2026, 18:03".into(),
            url: String::new().into(),
            read: true,
        },
    ])));

    match demo {
        "progress" => {
            state.set_syncing(true);
            state.set_progress_kind(1);
            state.set_total_progress(0.42);
            state.set_total_text("12.6MB/30.0MB · 42%".into());
            state.set_files(ModelRc::new(VecModel::from(vec![
                FileProgressItem {
                    name: "Lezione 12 - Integrali.pdf".into(),
                    path: "".into(),
                    detail: "3.1MB/4.0MB · 77.5%".into(),
                    progress: 0.775,
                },
                FileProgressItem {
                    name: "Esercitazione 5.pdf".into(),
                    path: "".into(),
                    detail: "0.4MB/2.2MB · 18.1%".into(),
                    progress: 0.181,
                },
            ])));
        }
        "newfiles" => {
            state.set_progress_kind(2);
            state.set_status_text("3 new files downloaded".into());
            state.set_new_files_title("3 new files downloaded".into());
            let file = |n: &str, s: &str, u: bool| NewFileItem {
                name: n.into(),
                path: "".into(),
                size: s.into(),
                updated: u,
            };
            state.set_new_files(ModelRc::new(VecModel::from(vec![
                NewFileGroup {
                    course: "Analisi Matematica I".into(),
                    files: ModelRc::new(VecModel::from(vec![
                        file("Lezione 12.pdf", "4.0MB", false),
                        file("Esercizi 5.pdf", "1.2MB", true),
                    ])),
                },
                NewFileGroup {
                    course: "Fisica Sperimentale".into(),
                    files: ModelRc::new(VecModel::from(vec![file(
                        "Laboratorio 3.zip",
                        "12.4MB",
                        false,
                    )])),
                },
            ])));
            window.set_new_files_open(true);
        }
        "settings" => window.set_settings_open(true),
        "notifications" => window.set_notifications_open(true),
        "notification" => {
            window.set_open_notification(state.get_notifications().row_data(0).unwrap_or_default());
            window.set_notification_open(true);
        }
        "dark" => window.invoke_apply_theme(2),
        _ => {
            state.set_progress_kind(0);
            state.set_status_text("Everything is up to date!".into());
        }
    }
}

use slint::Model as _;
