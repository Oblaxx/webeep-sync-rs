//! Binds the Slint window to the engine. Everything here runs on the UI thread; engine
//! events arrive through [`dispatch`], which hops onto that thread.
//!
//! Port of the renderer-facing half of `src/index.ts` (the IPC handlers) plus the state
//! the React views kept.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use slint::{
    ComponentHandle as _, Model as _, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString,
    VecModel,
};
use webeep_core::i18n::{Language, Namespace, Translator};
use webeep_core::moodle::OnNetworkError;
use webeep_core::store::ThemeSource;
use webeep_core::util::{
    FolderNameError, elapsed_since, format_size, now_ms, validate_folder_name,
};
use webeep_core::{Core, CoreEvent, Course, MoodleNotification, NewFilesList, notify};

use crate::desktop;
use crate::post_text::{self, Block};
use crate::tray::{TrayAction, TrayHandle, TrayLabels};
use crate::view::{self, FilesSource, Panel, SyncView};
use crate::{
    Actions, CourseItem, FileProgressItem, MainWindow, NewFileGroup, NewFileItem, NotificationItem,
    PostBlock, SettingsModel, State, T,
};

/// The rendered blocks of one message. A refreshed list reuses them, so an open dialog
/// keeps receiving its pictures.
struct Body {
    html: String,
    blocks: Rc<VecModel<PostBlock>>,
}

/// Options decided at launch.
#[derive(Debug, Clone)]
pub struct LaunchOptions {
    pub dev: bool,
    /// Started at login: stay in the tray without a window.
    pub tray_only: bool,
}

/// The UI controller. One per process, owned by the UI thread.
pub struct App {
    window: MainWindow,
    core: Core,
    rt: tokio::runtime::Handle,
    options: LaunchOptions,
    view: RefCell<SyncView>,
    /// Files downloaded while the window was closed, shown when it reopens.
    background: RefCell<NewFilesList>,
    tray: RefCell<Option<TrayHandle>>,
    awake: RefCell<Option<keepawake::KeepAwake>>,
    progress_timer: slint::Timer,
    clock_timer: slint::Timer,
    visible: Cell<bool>,
    files_source: Cell<FilesSource>,
    bodies: RefCell<HashMap<i64, Body>>,
}

impl std::fmt::Debug for App {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("App").finish_non_exhaustive()
    }
}

thread_local! {
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

fn with_app(f: impl FnOnce(&Rc<App>)) {
    let app = APP.with(|slot| slot.borrow().clone());
    if let Some(app) = app {
        f(&app);
    }
}

/// Forwards an engine event to the UI thread. Safe to call from any thread.
pub fn dispatch(event: CoreEvent) {
    if let Err(error) = slint::invoke_from_event_loop(move || with_app(|app| app.handle(event))) {
        tracing::warn!(%error, "engine event dropped: UI event loop unavailable");
    }
}

/// Asks the UI thread to show the window (second launch, tray "Open").
pub fn request_show() {
    let _ = slint::invoke_from_event_loop(|| with_app(|app| app.show_window()));
}

/// Asks the UI thread to show one message (a click on its desktop notification).
pub fn request_open_notification(id: i64) {
    let _ = slint::invoke_from_event_loop(move || with_app(|app| app.open_notification(id)));
}

impl App {
    /// Builds the window, wires every callback and starts the background tasks.
    pub fn start(
        core: Core,
        rt: tokio::runtime::Handle,
        options: LaunchOptions,
    ) -> Result<Rc<Self>, slint::PlatformError> {
        let window = MainWindow::new()?;
        let app = Rc::new(Self {
            window,
            core,
            rt,
            options,
            view: RefCell::new(SyncView::default()),
            background: RefCell::new(NewFilesList::new()),
            tray: RefCell::new(None),
            awake: RefCell::new(None),
            progress_timer: slint::Timer::default(),
            clock_timer: slint::Timer::default(),
            visible: Cell::new(false),
            files_source: Cell::new(FilesSource::LastSync),
            bodies: RefCell::new(HashMap::new()),
        });
        APP.with(|slot| *slot.borrow_mut() = Some(Rc::clone(&app)));
        app.wire_callbacks();
        app.load_initial_state();

        let weak = Rc::downgrade(&app);
        app.clock_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_secs(60),
            move || {
                if let Some(app) = weak.upgrade() {
                    app.refresh_elapsed();
                }
            },
        );
        if !app.visible.get() {
            app.clock_timer.stop();
        }

        let close_app = Rc::downgrade(&app);
        app.window.window().on_close_requested(move || {
            if let Some(app) = close_app.upgrade() {
                app.on_window_closed();
            }
            slint::CloseRequestResponse::HideWindow
        });

        crate::tray::set_action_handler(|action| {
            let _ = slint::invoke_from_event_loop(move || with_app(|app| app.on_tray(action)));
        });
        Ok(app)
    }

    fn translator(&self) -> Translator {
        Translator::new(self.core.store.read(|d| d.settings.language))
    }

    fn tr(&self, key: &str) -> String {
        self.translator().t(Namespace::Client, key)
    }

    // ---- startup ------------------------------------------------------------------------

    fn load_initial_state(self: &Rc<Self>) {
        let settings = self.core.store.settings();
        let state = self.window.global::<State>();
        state.set_version(env!("CARGO_PKG_VERSION").into());
        state.set_show_open_at_login(!cfg!(target_os = "linux"));
        state.set_logged_in(self.core.login.is_logged());
        state.set_connected(self.core.moodle.is_connected());
        state.set_syncing(self.core.downloads.is_syncing());
        if let Some(name) = self.core.moodle.username() {
            state.set_username(name.into());
        }
        state.set_download_path(settings.download_path.clone().into());
        state.set_autosync(settings.autosync_enabled);
        state.set_autosync_index(view::interval_index(settings.autosync_interval));
        self.window
            .invoke_apply_theme(theme_index(settings.native_theme_source));
        // Sync openAtLogin from the OS (e.g. Task Manager Startup Apps) so external changes
        // are reflected instead of being overwritten.
        self.sync_open_at_login_from_os();
        self.sync_settings_model();
        self.refresh_elapsed();
        self.refresh_panel();

        // Courses from cache now, refreshed in background (`getCourses`).
        if self.core.login.is_logged() {
            let _runtime = self.rt.enter();
            let courses = self.core.moodle.courses();
            self.set_courses(&courses);
        }

        if settings.keep_open_in_background && settings.tray_icon {
            let weak = Rc::downgrade(self);
            // the tray must be created once the event loop runs (macOS requirement)
            slint::Timer::single_shot(Duration::ZERO, move || {
                if let Some(app) = weak.upgrade() {
                    app.ensure_tray(true);
                }
            });
        }

        if self.options.tray_only && settings.keep_open_in_background {
            tracing::debug!("Starting app in tray only");
            desktop::set_dock_visible(false);
        } else {
            self.show_window();
        }
    }

    fn sync_open_at_login_from_os(&self) {
        let Some(os_enabled) = desktop::is_open_at_login(self.options.dev) else {
            return;
        };
        let stored = self.core.store.read(|d| d.settings.open_at_login);
        if stored != os_enabled {
            tracing::debug!(stored, os_enabled, "syncing openAtLogin from OS");
            if let Err(error) = self
                .core
                .store
                .update(|d| d.settings.open_at_login = os_enabled)
            {
                tracing::error!(%error, "cannot save openAtLogin from OS");
            }
        }
    }

    fn sync_settings_model(&self) {
        let s = self.core.store.settings();
        self.window.global::<State>().set_settings(SettingsModel {
            theme: theme_index(s.native_theme_source),
            language: i32::from(s.language == Language::En),
            open_at_login: s.open_at_login,
            keep_open: s.keep_open_in_background,
            tray: s.tray_icon,
            notify_files: s.notification_on_new_files,
            notify_messages: s.notification_on_message,
            sync_new_courses: s.sync_new_courses,
            concurrent: i32::try_from(s.max_concurrent_downloads.clamp(1, 100)).unwrap_or(5),
        });
    }

    // ---- window -------------------------------------------------------------------------

    /// Shows (or focuses) the main window. A window reopened after being closed starts
    /// fresh, as a new Electron window did, and shows what synced in background.
    pub fn show_window(&self) {
        desktop::set_dock_visible(true);
        if !self.visible.get() {
            let mut view = self.view.borrow_mut();
            view.result = None;
            view.last_files.clear();
            view.progress = None;
            view.state = Some(self.core.downloads.state());
            view.background_files = std::mem::take(&mut *self.background.borrow_mut());
        }
        self.visible.set(true);
        self.clock_timer.restart();
        self.sync_open_at_login_from_os();
        self.sync_settings_model();
        self.refresh_panel();
        self.refresh_elapsed();
        if let Err(error) = self.window.show() {
            tracing::error!(%error, "cannot show the window");
        }
    }

    fn on_window_closed(&self) {
        self.visible.set(false);
        self.clock_timer.stop();
        self.window.set_settings_open(false);
        self.window.set_notifications_open(false);
        self.window.set_new_files_open(false);
        self.window.set_notification_open(false);
        desktop::set_dock_visible(false);
        if !self.core.store.read(|d| d.settings.keep_open_in_background) {
            let _ = slint::quit_event_loop();
        }
    }

    // ---- engine events ------------------------------------------------------------------

    fn handle(self: &Rc<Self>, event: CoreEvent) {
        let state = self.window.global::<State>();
        match event {
            CoreEvent::LoggedIn => {
                state.set_logged_in(true);
                self.window.set_settings_open(false);
                let moodle = Arc::clone(&self.core.moodle);
                self.rt
                    .spawn(async move { moodle.fetch_courses(OnNetworkError::RetryForever).await });
                self.refresh_panel();
            }
            CoreEvent::LoggedOut => {
                state.set_logged_in(false);
                self.core.moodle.clear_user();
                self.window.set_settings_open(false);
                self.refresh_panel();
            }
            CoreEvent::Username(name) => state.set_username(name.into()),
            CoreEvent::Connection(connected) => {
                state.set_connected(connected);
                self.refresh_panel();
            }
            CoreEvent::Courses(courses) => self.set_courses(&courses),
            CoreEvent::Notifications(list) => self.on_notifications(&list),
            CoreEvent::SyncStarted => {
                state.set_syncing(true);
                *self.awake.borrow_mut() = desktop::keep_awake();
                self.update_tray();
                self.refresh_elapsed();
            }
            CoreEvent::SyncState(download_state) => {
                self.view.borrow_mut().state = Some(download_state);
                if download_state == webeep_core::DownloadState::Downloading {
                    let weak = Rc::downgrade(self);
                    self.progress_timer.start(
                        slint::TimerMode::Repeated,
                        Duration::from_millis(100),
                        move || {
                            if let Some(app) = weak.upgrade() {
                                app.poll_progress();
                            }
                        },
                    );
                }
                self.refresh_panel();
            }
            CoreEvent::SyncFinished(result) => {
                self.progress_timer.stop();
                state.set_syncing(false);
                self.awake.borrow_mut().take();
                self.view.borrow_mut().result = Some(result);
                self.update_tray();
                self.refresh_panel();
                self.refresh_elapsed();
            }
            CoreEvent::NewFiles(files) => self.on_new_files(files),
        }
    }

    fn poll_progress(&self) {
        if let Some(progress) = self.core.downloads.progress() {
            self.view.borrow_mut().progress = Some(progress);
            self.refresh_panel();
        }
    }

    fn on_new_files(&self, files: NewFilesList) {
        if self.visible.get() {
            self.view.borrow_mut().last_files = files;
            self.refresh_panel();
            return;
        }
        let batch: usize = files.values().map(Vec::len).sum();
        {
            let mut background = self.background.borrow_mut();
            for (course, list) in files {
                background.entry(course).or_default().extend(list);
            }
        }
        let settings = self.core.store.settings();
        if batch > 0 && settings.keep_open_in_background && settings.notification_on_new_files {
            let first_ever = !self
                .core
                .store
                .read(|d| d.persistence.notifications_has_been_sent.unwrap_or(false));
            if first_ever {
                let _ = self
                    .core
                    .store
                    .update(|d| d.persistence.notifications_has_been_sent = Some(true));
            }
            let (title, body) = notify::new_files_message(
                &self.translator(),
                &self.background.borrow(),
                batch,
                first_ever,
            );
            desktop::notify(&title, &body);
        }
    }

    /// Fills the message list.
    pub fn set_notifications(&self, list: &[MoodleNotification]) {
        self.bodies
            .borrow_mut()
            .retain(|id, _| list.iter().any(|n| n.id == *id));
        let items: Vec<NotificationItem> = list
            .iter()
            .map(|n| NotificationItem {
                id: n.id.to_string().into(),
                title: n.title.clone().into(),
                body: self.body(n),
                date: view::format_timestamp(n.timecreated).into(),
                url: n.url.clone().into(),
                read: n.read,
            })
            .collect();
        let unread = list.iter().filter(|n| !n.read).count();
        let state = self.window.global::<State>();
        state.set_notifications(ModelRc::new(VecModel::from(items)));
        state.set_unread(i32::try_from(unread).unwrap_or(i32::MAX));
    }

    fn body(&self, notification: &MoodleNotification) -> ModelRc<PostBlock> {
        let mut bodies = self.bodies.borrow_mut();
        let html = &notification.htmlbody;
        let body = bodies
            .entry(notification.id)
            .and_modify(|body| {
                if body.html != *html {
                    *body = render_body(html);
                }
            })
            .or_insert_with(|| render_body(html));
        ModelRc::from(Rc::clone(&body.blocks))
    }

    /// Downloads the pictures of an opened message; until then each is shown as a link.
    fn load_images(&self, id: i64) {
        let bodies = self.bodies.borrow();
        let Some(body) = bodies.get(&id) else {
            return;
        };
        for block in body.blocks.iter() {
            if block.source.is_empty() || block.loaded {
                continue;
            }
            let moodle = Arc::clone(&self.core.moodle);
            let source = block.source.to_string();
            self.rt.spawn(async move {
                let Some(bytes) = moodle.fetch_image(&source).await else {
                    return;
                };
                let decoded = tokio::task::spawn_blocking(move || decode_image(&bytes)).await;
                let Ok(Some(pixels)) = decoded else {
                    return;
                };
                let _ = slint::invoke_from_event_loop(move || {
                    with_app(|app| app.show_image(id, &source, &pixels));
                });
            });
        }
    }

    fn show_image(&self, id: i64, source: &str, pixels: &SharedPixelBuffer<Rgba8Pixel>) {
        let bodies = self.bodies.borrow();
        let Some(body) = bodies.get(&id) else {
            return;
        };
        for (row, mut block) in body.blocks.iter().enumerate() {
            if block.source == source {
                block.image = slint::Image::from_rgba8(pixels.clone());
                block.loaded = true;
                body.blocks.set_row_data(row, block);
            }
        }
    }

    /// Brings the window forward with one message open.
    fn open_notification(&self, id: i64) {
        if self.visible.get() {
            // showing a window again is the portable way to bring it to the front
            let window = self.window.window();
            let (position, maximized) = (window.position(), window.is_maximized());
            window.set_minimized(false);
            if let Err(error) = window.hide() {
                tracing::debug!(%error, "cannot raise the window");
            }
            self.show_window();
            window.set_position(position);
            window.set_maximized(maximized);
        } else {
            self.show_window();
        }
        self.window.set_settings_open(false);
        self.window.set_new_files_open(false);
        self.window.set_notifications_open(true);
        let id_text = SharedString::from(id.to_string());
        let model = self.window.global::<State>().get_notifications();
        if let Some(item) = model.iter().find(|n| n.id == id_text) {
            self.window.invoke_show_notification(item);
        }
    }

    fn on_notifications(&self, list: &[MoodleNotification]) {
        self.set_notifications(list);

        let fresh = self
            .core
            .store
            .update(|d| notify::take_unannounced(&mut d.persistence, list, now_ms()))
            .unwrap_or_default();
        let settings = self.core.store.settings();
        if settings.keep_open_in_background && settings.notification_on_message {
            let title = self
                .translator()
                .t(Namespace::Notifications, "newMessage.notificationTitle");
            for n in fresh {
                let id = n.id;
                desktop::notify_clickable(&title, &n.title, move || request_open_notification(id));
            }
        }
    }

    fn set_courses(&self, courses: &[Course]) {
        let items: Vec<CourseItem> = courses
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let (r, g, b) = view::course_color(i);
                CourseItem {
                    id: c.id.to_string().into(),
                    fullname: c.fullname.clone().into(),
                    name: c.name.clone().into(),
                    should_sync: c.should_sync,
                    accent: slint::Color::from_rgb_u8(r, g, b),
                }
            })
            .collect();
        self.window
            .global::<State>()
            .set_courses(ModelRc::new(VecModel::from(items)));
    }

    // ---- derived UI state ---------------------------------------------------------------

    fn refresh_elapsed(&self) {
        let last = self.core.store.read(|d| d.persistence.last_synced);
        let text = view::elapsed_text(&self.translator(), elapsed_since(last, now_ms()));
        self.window.global::<State>().set_elapsed(text.into());
    }

    fn refresh_panel(&self) {
        let state = self.window.global::<State>();
        let panel = self.view.borrow().panel(
            &self.translator(),
            state.get_connected(),
            state.get_logged_in(),
        );
        match panel {
            Panel::Message { text, error } => {
                state.set_progress_kind(0);
                state.set_status_text(text.into());
                state.set_status_error(error);
            }
            Panel::NewFiles { text, source } => {
                state.set_progress_kind(2);
                state.set_status_text(text.into());
                state.set_status_error(false);
                self.files_source.set(source);
            }
            Panel::Progress(progress) => {
                state.set_progress_kind(1);
                state.set_total_progress(view::ratio(progress.downloaded, progress.total));
                state.set_total_text(
                    view::progress_text(progress.downloaded, progress.total).into(),
                );
                let files: Vec<FileProgressItem> = progress
                    .files
                    .iter()
                    .map(|f| FileProgressItem {
                        name: f.filename.clone().into(),
                        path: f.absolute_path.to_string_lossy().into_owned().into(),
                        detail: view::progress_text(f.downloaded, f.total).into(),
                        progress: view::ratio(f.downloaded, f.total),
                    })
                    .collect();
                state.set_files(ModelRc::new(VecModel::from(files)));
            }
        }
    }

    fn fill_new_files_dialog(&self) {
        let source = self.files_source.get();
        let view = self.view.borrow();
        let files = view.files(source);
        let groups: Vec<NewFileGroup> = files
            .iter()
            .map(|(course, list)| NewFileGroup {
                course: course.clone().into(),
                files: ModelRc::new(VecModel::from(
                    list.iter()
                        .map(|f| NewFileItem {
                            name: f.filename.clone().into(),
                            path: f.absolute_path.to_string_lossy().into_owned().into(),
                            size: format_size(f.filesize as f64).into(),
                            updated: f.updated,
                        })
                        .collect::<Vec<_>>(),
                )),
            })
            .collect();
        let count = i64::try_from(files.values().map(Vec::len).sum::<usize>()).unwrap_or(0);
        let state = self.window.global::<State>();
        state.set_new_files(ModelRc::new(VecModel::from(groups)));
        state.set_new_files_title(
            self.translator()
                .t_count(Namespace::Client, "newFiles.newFiles", count)
                .into(),
        );
    }

    // ---- tray ---------------------------------------------------------------------------

    fn tray_labels(&self) -> TrayLabels {
        let t = self.translator();
        let ns = Namespace::Tray;
        let syncing = self.core.downloads.is_syncing();
        let autosync = self.core.store.read(|d| d.settings.autosync_enabled);
        let toggle = t.t(ns, if autosync { "toggle.off" } else { "toggle.on" });
        TrayLabels {
            open: t.t(ns, "open"),
            open_folder: t.t(ns, "openFolder"),
            sync: if syncing {
                format!("{} — {}", t.t(ns, "stopSyncing"), t.t(ns, "syncInProgress"))
            } else {
                t.t(ns, "syncNow")
            },
            toggle_autosync: t.t_with(ns, "toggleAutosync", None, &[("toggle", &toggle)]),
            quit: t.t(ns, "quit"),
        }
    }

    fn ensure_tray(&self, wanted: bool) {
        let mut tray = self.tray.borrow_mut();
        match (wanted, tray.is_some()) {
            (true, false) => *tray = TrayHandle::create(self.tray_labels()),
            (false, true) => *tray = None,
            _ => {}
        }
    }

    fn update_tray(&self) {
        if let Some(tray) = self.tray.borrow().as_ref() {
            tray.update(self.tray_labels());
        }
    }

    fn on_tray(self: &Rc<Self>, action: TrayAction) {
        match action {
            TrayAction::Open => self.show_window(),
            TrayAction::OpenFolder => desktop::open_path(&self.core.download_path()),
            TrayAction::SyncOrStop => self.sync_or_stop(),
            TrayAction::ToggleAutosync => {
                let enabled = !self.core.store.read(|d| d.settings.autosync_enabled);
                self.set_autosync(enabled);
            }
            TrayAction::Quit => {
                let _ = slint::quit_event_loop();
            }
        }
    }

    // ---- user actions -------------------------------------------------------------------

    fn sync_or_stop(&self) {
        if !self.core.login.is_logged() {
            self.login();
        } else if self.core.downloads.is_syncing() {
            self.core.downloads.stop();
        } else {
            let downloads = Arc::clone(&self.core.downloads);
            self.rt.spawn(async move { downloads.sync().await });
        }
    }

    fn login(&self) {
        let login = Arc::clone(&self.core.login);
        self.rt.spawn(async move { login.login().await });
    }

    fn set_autosync(&self, enabled: bool) {
        if let Err(error) = self
            .core
            .store
            .update(|d| d.settings.autosync_enabled = enabled)
        {
            tracing::error!(%error, "cannot save autosync");
        }
        self.window.global::<State>().set_autosync(enabled);
        self.update_tray();
    }

    fn choose_folder(&self) {
        let Some(folder) = rfd::FileDialog::new()
            .set_title("select download folder")
            .pick_folder()
        else {
            return;
        };
        let path = folder.to_string_lossy().into_owned();
        if let Err(error) = self
            .core
            .store
            .update(|d| d.settings.download_path = path.clone())
        {
            tracing::error!(%error, "cannot save the download folder");
            return;
        }
        self.window.global::<State>().set_download_path(path.into());
    }

    fn folder_error(&self, name: &str) -> String {
        match validate_folder_name(name) {
            Ok(()) => String::new(),
            Err(FolderNameError::TooShort) => self.tr("courseList.row.tooShort"),
            Err(FolderNameError::TooLong) => self.tr("courseList.row.tooLong"),
            Err(FolderNameError::InvalidCharacters) => {
                format!(
                    "{}{}",
                    self.tr("courseList.row.invalidCharacters"),
                    ":*?\"<>|"
                )
            }
        }
    }

    fn rename_course(&self, id: &str, name: &str) -> String {
        let name = name.trim();
        let error = self.folder_error(name);
        if !error.is_empty() {
            return error;
        }
        let Ok(id) = id.parse::<i64>() else {
            return String::new();
        };
        match self.core.rename_course(id, name) {
            Ok(()) => {
                self.update_course(id, |c| c.name = name.into());
                String::new()
            }
            Err(error) => {
                tracing::error!(%error, "rename failed");
                self.tr("courseList.row.errPerm")
            }
        }
    }

    fn update_course(&self, id: i64, change: impl FnOnce(&mut CourseItem)) {
        let model = self.window.global::<State>().get_courses();
        let id = SharedString::from(id.to_string());
        if let Some((row, mut item)) = model.iter().enumerate().find(|(_, c)| c.id == id) {
            change(&mut item);
            model.set_row_data(row, item);
        }
    }

    fn apply_theme(&self, index: i32) {
        let theme = match index {
            1 => ThemeSource::Light,
            2 => ThemeSource::Dark,
            _ => ThemeSource::System,
        };
        self.window.invoke_apply_theme(index);
        if let Err(error) = self
            .core
            .store
            .update(|d| d.settings.native_theme_source = theme)
        {
            tracing::error!(%error, "cannot save theme");
        }
    }

    /// The side effects of `set-settings`.
    fn apply_settings(&self, model: &SettingsModel) {
        let language_before = self.core.store.read(|d| d.settings.language);
        let result = self.core.store.update(|d| {
            let s = &mut d.settings;
            s.language = if model.language == 0 {
                Language::It
            } else {
                Language::En
            };
            s.open_at_login = model.open_at_login;
            s.keep_open_in_background = model.keep_open;
            s.tray_icon = model.tray;
            s.notification_on_new_files = model.notify_files;
            s.notification_on_message = model.notify_messages;
            s.sync_new_courses = model.sync_new_courses;
            s.max_concurrent_downloads = i64::from(model.concurrent).clamp(1, 100);
            s.clone()
        });
        let settings = match result {
            Ok(settings) => settings,
            Err(error) => {
                tracing::error!(%error, "cannot save settings");
                return;
            }
        };

        self.ensure_tray(settings.keep_open_in_background && settings.tray_icon);
        if settings.language != language_before {
            tracing::debug!("language changed to: {}", settings.language.code());
            let t = self.window.global::<T>();
            t.set_rev(t.get_rev() + 1);
            self.refresh_elapsed();
            self.refresh_panel();
            self.update_tray();
        }
        desktop::set_open_at_login(settings.open_at_login, self.options.dev);
        self.sync_open_at_login_from_os();
        self.sync_settings_model();
    }

    fn wire_callbacks(self: &Rc<Self>) {
        let t = self.window.global::<T>();
        let weak = Rc::downgrade(self);
        t.on_translate(move |key, count, _rev| {
            let Some(app) = weak.upgrade() else {
                return key;
            };
            let translator = app.translator();
            let text = if count < 0 {
                translator.t(Namespace::Client, &key)
            } else {
                translator.t_count(Namespace::Client, &key, i64::from(count))
            };
            text.into()
        });

        let actions = self.window.global::<Actions>();
        macro_rules! on {
            ($setter:ident, |$app:ident $(, $arg:ident)*| $body:expr) => {{
                let weak = Rc::downgrade(self);
                actions.$setter(move |$($arg),*| {
                    let Some($app) = weak.upgrade() else { return Default::default() };
                    $body
                });
            }};
        }

        on!(on_sync_or_stop, |app| app.sync_or_stop());
        on!(on_login, |app| app.login());
        on!(on_logout, |app| app.core.login.logout());
        on!(on_open_folder, |app| desktop::open_path(
            &app.core.download_path()
        ));
        on!(on_choose_folder, |app| app.choose_folder());
        on!(on_set_autosync, |app, enabled| app.set_autosync(enabled));
        on!(on_set_interval, |app, index| {
            if let Some(ms) = view::interval_ms(index) {
                if let Err(error) = app.core.store.update(|d| d.settings.autosync_interval = ms) {
                    tracing::error!(%error, "cannot save interval");
                }
                app.window.global::<State>().set_autosync_index(index);
            }
        });
        on!(on_set_should_sync, |app, id, should_sync| {
            if let Ok(id) = id.parse::<i64>() {
                if let Err(error) = app.core.set_should_sync(id, should_sync) {
                    tracing::error!(%error, "cannot save course choice");
                }
                app.update_course(id, |c| c.should_sync = should_sync);
            }
        });
        on!(on_validate_folder, |app, name| app
            .folder_error(name.trim_start())
            .into());
        on!(on_rename_course, |app, id, name| app
            .rename_course(&id, &name)
            .into());
        on!(on_open_url, |app, url| {
            let _ = &app;
            desktop::open_url(&url);
        });
        on!(on_mark_read, |app, id| {
            if let Ok(id) = id.parse::<i64>() {
                let moodle = Arc::clone(&app.core.moodle);
                app.rt
                    .spawn(async move { moodle.mark_notification_read(id).await });
            }
        });
        on!(on_mark_all_read, |app| {
            let moodle = Arc::clone(&app.core.moodle);
            app.rt
                .spawn(async move { moodle.mark_all_notifications_read().await });
        });
        on!(on_load_images, |app, id| {
            if let Ok(id) = id.parse::<i64>() {
                app.load_images(id);
            }
        });
        on!(on_refresh_notifications, |app| {
            let moodle = Arc::clone(&app.core.moodle);
            app.rt
                .spawn(async move { moodle.fetch_notifications().await });
        });
        on!(on_reveal, |app, path| {
            let _ = &app;
            desktop::reveal_path(&PathBuf::from(path.as_str()));
        });
        on!(on_open_file, |app, path| {
            let _ = &app;
            desktop::open_path(&PathBuf::from(path.as_str()));
        });
        on!(on_preview_theme, |app, index| app.apply_theme(index));
        on!(on_prepare_settings, |app| {
            app.sync_open_at_login_from_os();
            app.sync_settings_model();
        });
        on!(on_apply_settings, |app, model| app.apply_settings(&model));
        on!(on_new_files_viewed, |app| app.fill_new_files_dialog());
    }

    /// The window, for screenshot tests.
    #[must_use]
    pub fn window(&self) -> &MainWindow {
        &self.window
    }
}

fn render_body(html: &str) -> Body {
    let blocks: Vec<PostBlock> = post_text::post_blocks(html)
        .into_iter()
        .map(|block| match block {
            Block::Text { markdown, plain } => PostBlock {
                text: post_text::styled(&markdown, &plain),
                ..PostBlock::default()
            },
            Block::Image { source, alt, link } => PostBlock {
                url: link.unwrap_or_else(|| source.clone()).into(),
                source: source.into(),
                alt: alt.into(),
                ..PostBlock::default()
            },
        })
        .collect();
    Body {
        html: html.to_owned(),
        blocks: Rc::new(VecModel::from(blocks)),
    }
}

/// Decodes a downloaded picture, refusing absurdly large ones.
fn decode_image(bytes: &[u8]) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    reader.limits(limits);
    let picture = reader.decode().ok()?.into_rgba8();
    Some(SharedPixelBuffer::clone_from_slice(
        picture.as_raw(),
        picture.width(),
        picture.height(),
    ))
}

fn theme_index(theme: ThemeSource) -> i32 {
    match theme {
        ThemeSource::System => 0,
        ThemeSource::Light => 1,
        ThemeSource::Dark => 2,
    }
}
