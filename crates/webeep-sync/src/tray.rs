//! Tray icon and its menu. Port of `src/modules/tray.ts`.
//!
//! macOS and Windows want the tray on the UI (main) thread; Linux wants it on a GTK thread.
//! Either way the rest of the app talks to it through [`TrayHandle`] with plain messages.

use std::sync::mpsc::{Receiver, Sender, channel};

use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

/// What a menu click asks the app to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    Open,
    OpenFolder,
    SyncOrStop,
    ToggleAutosync,
    Quit,
}

/// Labels for the current language and state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayLabels {
    pub open: String,
    pub open_folder: String,
    /// "Sync now" or "Stop syncing (Sync in progress...)".
    pub sync: String,
    pub toggle_autosync: String,
    pub quit: String,
}

#[derive(Debug)]
enum Command {
    Update(TrayLabels),
    Destroy,
}

struct Tray {
    _icon: TrayIcon,
    open: MenuItem,
    open_folder: MenuItem,
    sync: MenuItem,
    autosync: MenuItem,
    quit: MenuItem,
}

impl Tray {
    fn build(labels: &TrayLabels) -> Result<Self, tray_icon::Error> {
        let open = MenuItem::with_id("open", &labels.open, true, None);
        let open_folder = MenuItem::with_id("open-folder", &labels.open_folder, true, None);
        let sync = MenuItem::with_id("sync", &labels.sync, true, None);
        let autosync = MenuItem::with_id("autosync", &labels.toggle_autosync, true, None);
        let quit = MenuItem::with_id("quit", &labels.quit, true, None);
        let menu = Menu::new();
        let separator = || PredefinedMenuItem::separator();
        for item in [&open as &dyn tray_icon::menu::IsMenuItem, &open_folder] {
            let _ = menu.append(item);
        }
        let _ = menu.append(&separator());
        let _ = menu.append(&sync);
        let _ = menu.append(&autosync);
        let _ = menu.append(&separator());
        let _ = menu.append(&quit);

        let icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("WeBeep Sync")
            .with_icon(tray_image())
            .build()?;
        Ok(Self {
            _icon: icon,
            open,
            open_folder,
            sync,
            autosync,
            quit,
        })
    }

    fn update(&self, labels: &TrayLabels) {
        self.open.set_text(&labels.open);
        self.open_folder.set_text(&labels.open_folder);
        self.sync.set_text(&labels.sync);
        self.autosync.set_text(&labels.toggle_autosync);
        self.quit.set_text(&labels.quit);
    }
}

fn tray_image() -> Icon {
    // The original tray image: a full-colour icon, so it is never drawn as a macOS template
    // (a template keeps only the alpha shape, which turns it into a blank disc).
    let bytes: &[u8] = include_bytes!("../../../packaging/icons/tray@2x.png");
    let image = image::load_from_memory(bytes)
        .expect("bundled tray icon is a PNG")
        .into_rgba8();
    let (width, height) = image.dimensions();
    Icon::from_rgba(image.into_raw(), width, height).expect("valid tray icon")
}

/// Routes menu clicks to `on_action` (called on an arbitrary thread).
pub fn set_action_handler(on_action: impl Fn(TrayAction) + Send + Sync + 'static) {
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
        let action = match event.id().0.as_str() {
            "open" => TrayAction::Open,
            "open-folder" => TrayAction::OpenFolder,
            "sync" => TrayAction::SyncOrStop,
            "autosync" => TrayAction::ToggleAutosync,
            "quit" => TrayAction::Quit,
            _ => return,
        };
        on_action(action);
    })));
}

/// Controls a tray icon living on its own thread or on the UI thread.
pub struct TrayHandle {
    commands: Sender<Command>,
    #[cfg(not(target_os = "linux"))]
    _poller: slint::Timer,
}

impl TrayHandle {
    /// Creates the tray. On macOS and Windows this must be called on the UI thread while
    /// the event loop runs.
    pub fn create(labels: TrayLabels) -> Option<Self> {
        tracing::debug!("Setting up tray");
        let (commands, receiver) = channel::<Command>();

        #[cfg(target_os = "linux")]
        {
            std::thread::Builder::new()
                .name("tray-gtk".into())
                .spawn(move || run_gtk_tray(&labels, receiver))
                .ok()?;
            Some(Self { commands })
        }

        #[cfg(not(target_os = "linux"))]
        {
            let tray = match Tray::build(&labels) {
                Ok(tray) => tray,
                Err(error) => {
                    tracing::warn!(%error, "cannot create the tray icon");
                    return None;
                }
            };
            let tray = std::cell::RefCell::new(Some(tray));
            let poller = slint::Timer::default();
            poller.start(
                slint::TimerMode::Repeated,
                std::time::Duration::from_millis(100),
                move || {
                    drain(&receiver, &mut tray.borrow_mut());
                },
            );
            Some(Self {
                commands,
                _poller: poller,
            })
        }
    }

    pub fn update(&self, labels: TrayLabels) {
        let _ = self.commands.send(Command::Update(labels));
    }
}

impl std::fmt::Debug for TrayHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrayHandle").finish_non_exhaustive()
    }
}

impl Drop for TrayHandle {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Destroy);
    }
}

fn drain(receiver: &Receiver<Command>, tray: &mut Option<Tray>) {
    while let Ok(command) = receiver.try_recv() {
        match command {
            Command::Update(labels) => {
                if let Some(tray) = tray.as_ref() {
                    tray.update(&labels);
                }
            }
            Command::Destroy => *tray = None,
        }
    }
}

#[cfg(target_os = "linux")]
fn run_gtk_tray(labels: &TrayLabels, receiver: Receiver<Command>) {
    if let Err(error) = gtk::init() {
        tracing::warn!(%error, "GTK unavailable, no tray icon");
        return;
    }
    let mut tray = match Tray::build(labels) {
        Ok(tray) => Some(tray),
        Err(error) => {
            tracing::warn!(%error, "cannot create the tray icon");
            return;
        }
    };
    gtk::glib::timeout_add_local(std::time::Duration::from_millis(100), move || {
        drain(&receiver, &mut tray);
        if tray.is_none() {
            gtk::main_quit();
            return gtk::glib::ControlFlow::Break;
        }
        gtk::glib::ControlFlow::Continue
    });
    gtk::main();
}
