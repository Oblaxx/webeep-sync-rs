//! The interactive WeBeep login, in the operating system's own web view (WKWebView on
//! macOS, WebView2 on Windows, WebKitGTK on Linux).
//!
//! It runs as a short-lived child process (`webeep-sync --login-window`) because the web
//! view toolkit and Slint each want to own the process's main event loop. The child prints
//! `TOKEN <token>` on stdout and exits 0 when the login completes, or exits 1 when the user
//! closes the window first.

use std::io::{BufRead as _, BufReader};
use std::process::{Command, ExitCode, Stdio};

use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::WindowBuilder;
use webeep_core::LoginLauncher;
use webeep_core::login::{
    LOGIN_ENTRY_URL, TOKEN_LAUNCH_URL, TOKEN_SCHEME, is_logged_in_landing, parse_token_url,
};
use wry::WebViewBuilder;

/// Command-line flag that turns the process into the login window.
pub const LOGIN_WINDOW_FLAG: &str = "--login-window";
/// Overrides the login entry URL (used to test the flow against a local server).
pub const LOGIN_ENTRY_ENV: &str = "WEBEEP_SYNC_LOGIN_ENTRY";
/// When set, every navigation's host and path is printed to stderr (never query strings,
/// which can carry credentials or the token).
pub const LOGIN_TRACE_ENV: &str = "WEBEEP_SYNC_LOGIN_TRACE";

const TOKEN_PREFIX: &str = "TOKEN ";

#[derive(Debug)]
enum UserEvent {
    /// The SSO landed on /my/: ask for a mobile token.
    RequestToken,
    /// The token arrived on the moodlemobile:// scheme.
    Token(String),
}

/// Entry point of the `--login-window` child process.
pub fn run() -> ExitCode {
    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let window = match WindowBuilder::new()
        .with_title("WeBeep Sync — Login")
        .with_inner_size(tao::dpi::LogicalSize::new(1000.0, 600.0))
        .build(&event_loop)
    {
        Ok(window) => window,
        Err(error) => {
            eprintln!("cannot open the login window: {error}");
            return ExitCode::FAILURE;
        }
    };

    let navigation_proxy = event_loop.create_proxy();
    let protocol_proxy = event_loop.create_proxy();
    let entry = std::env::var(LOGIN_ENTRY_ENV).unwrap_or_else(|_| LOGIN_ENTRY_URL.to_owned());
    let trace = std::env::var_os(LOGIN_TRACE_ENV).is_some();

    let builder = WebViewBuilder::new()
        .with_url(&entry)
        .with_navigation_handler(move |url: String| {
            if trace {
                let shown = url::Url::parse(&url)
                    .map(|u| {
                        format!(
                            "{}://{}{}",
                            u.scheme(),
                            u.host_str().unwrap_or(""),
                            u.path()
                        )
                    })
                    .unwrap_or_else(|_| "<unparsable>".into());
                eprintln!(
                    "navigate: {}",
                    if url.starts_with(TOKEN_SCHEME) {
                        "moodlemobile://<token>"
                    } else {
                        &shown
                    }
                );
            }
            if url.starts_with(&format!("{TOKEN_SCHEME}:")) {
                if let Some(token) = parse_token_url(&url) {
                    let _ = navigation_proxy.send_event(UserEvent::Token(token));
                }
                return false;
            }
            if is_logged_in_landing(&url) {
                // login completed: redirect to the mobile token endpoint instead
                let _ = navigation_proxy.send_event(UserEvent::RequestToken);
                return false;
            }
            true
        })
        // Some engines hand the custom-scheme redirect to a protocol handler instead of
        // the navigation handler; catch it there too.
        .with_custom_protocol(TOKEN_SCHEME.to_owned(), move |_id, request| {
            if let Some(token) = parse_token_url(&request.uri().to_string()) {
                let _ = protocol_proxy.send_event(UserEvent::Token(token));
            }
            wry::http::Response::builder()
                .status(204)
                .body(std::borrow::Cow::Borrowed(&[][..]))
                .expect("static response")
        });

    #[cfg(any(target_os = "windows", target_os = "macos"))]
    let webview = builder.build(&window);
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let webview = {
        use tao::platform::unix::WindowExtUnix as _;
        use wry::WebViewBuilderExtUnix as _;
        match window.default_vbox() {
            Some(vbox) => builder.build_gtk(vbox),
            None => {
                eprintln!("cannot open the login window: no GTK container");
                return ExitCode::FAILURE;
            }
        }
    };
    let webview = match webview {
        Ok(webview) => webview,
        Err(error) => {
            eprintln!("cannot create the web view: {error}");
            return ExitCode::FAILURE;
        }
    };

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(UserEvent::RequestToken) => {
                if let Err(error) = webview.load_url(TOKEN_LAUNCH_URL) {
                    eprintln!("cannot request the token: {error}");
                }
            }
            Event::UserEvent(UserEvent::Token(token)) => {
                println!("{TOKEN_PREFIX}{token}");
                std::process::exit(0);
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                std::process::exit(1);
            }
            _ => {}
        }
    });
}

/// Opens the login window as a child process and waits for it.
#[derive(Debug, Default)]
pub struct ProcessLoginLauncher;

impl LoginLauncher for ProcessLoginLauncher {
    fn run_login(&self) -> Option<String> {
        tracing::debug!("Creating Login Window...");
        let exe = std::env::current_exe()
            .inspect_err(|error| tracing::error!(%error, "cannot locate own executable"))
            .ok()?;
        let mut child = Command::new(exe)
            .arg(LOGIN_WINDOW_FLAG)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .inspect_err(|error| tracing::error!(%error, "cannot open the login window"))
            .ok()?;

        let token = child.stdout.take().and_then(|stdout| {
            BufReader::new(stdout)
                .lines()
                .map_while(Result::ok)
                .find_map(|line| line.strip_prefix(TOKEN_PREFIX).map(str::to_owned))
        });
        let _ = child.wait();
        token.filter(|t| !t.is_empty())
    }
}
