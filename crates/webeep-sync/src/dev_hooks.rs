//! Test hooks driven by environment variables, used to verify the rendered UI without a
//! WeBeep account. Inert unless the variables are set.
//!
//! - `WEBEEP_SYNC_DEMO=main|progress|settings|notifications|newfiles|dark` fills the window
//!   with sample data and opens the named view. `notification` opens a message, whose
//!   HTML can come from the file named by `WEBEEP_SYNC_DEMO_HTML`.
//! - `WEBEEP_SYNC_SCREENSHOT=<file.png>` renders the window to a PNG and quits, after
//!   `WEBEEP_SYNC_SCREENSHOT_DELAY_MS` (default 1500).

use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle as _, ModelRc, VecModel};
use webeep_core::MoodleNotification;

use crate::ui::App;
use crate::{CourseItem, FileProgressItem, NewFileGroup, NewFileItem, State};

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
    let sample = std::env::var("WEBEEP_SYNC_DEMO_HTML")
        .ok()
        .and_then(|file| std::fs::read_to_string(file).ok())
        .unwrap_or_else(|| {
            "<p>Ciao a tutti,</p><p>l'esercitazione di <b>venerdì</b> è spostata alle 14:15 \
             in <a href=\"https://webeep.polimi.it\">aula 3.1</a>.</p><p>Buono studio!</p>"
                .to_owned()
        });
    let notification = |id, title: &str, htmlbody: String, read| MoodleNotification {
        id,
        title: title.into(),
        htmlbody,
        timecreated: 1_797_241_320,
        read,
        url: "https://webeep.polimi.it/mod/forum/discuss.php?d=1".into(),
        courseid: None,
    };
    app.set_notifications(&[
        // read, so that opening it in a demo calls nothing
        notification(
            1,
            "Analisi I: esercitazione di venerdì spostata",
            sample,
            true,
        ),
        notification(
            2,
            "Fisica: caricati i risultati della prova in itinere",
            "I risultati sono disponibili.".into(),
            false,
        ),
    ]);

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
            window.invoke_show_notification(
                state.get_notifications().row_data(0).unwrap_or_default(),
            );
        }
        "dark" => window.invoke_apply_theme(2),
        _ => {
            state.set_progress_kind(0);
            state.set_status_text("Everything is up to date!".into());
        }
    }
}

use slint::Model as _;
