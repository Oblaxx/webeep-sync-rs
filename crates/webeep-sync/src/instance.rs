//! One running copy per user, like `app.requestSingleInstanceLock()`: a second launch asks
//! the first one to show its window and exits.

use std::fs::File;
use std::io::{BufRead as _, BufReader, Write as _};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::Path;
use std::time::Duration;

/// Held by the primary instance for its whole lifetime.
#[derive(Debug)]
pub struct PrimaryInstance {
    _lock: File,
    listener: TcpListener,
}

/// The outcome of trying to become the running instance.
#[derive(Debug)]
pub enum Instance {
    Primary(PrimaryInstance),
    /// Another instance is running and was asked to show itself.
    AlreadyRunning,
}

/// Takes the instance lock in `data_dir`, or wakes the instance that holds it.
pub fn acquire(data_dir: &Path) -> std::io::Result<Instance> {
    std::fs::create_dir_all(data_dir)?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(data_dir.join("instance.lock"))?;
    let port_file = data_dir.join("instance.port");

    if lock.try_lock().is_err() {
        if let Some(port) = std::fs::read_to_string(&port_file)
            .ok()
            .and_then(|p| p.trim().parse::<u16>().ok())
            && let Ok(mut stream) = TcpStream::connect_timeout(
                &(Ipv4Addr::LOCALHOST, port).into(),
                Duration::from_secs(2),
            )
        {
            let _ = stream.write_all(b"show\n");
        }
        return Ok(Instance::AlreadyRunning);
    }

    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    std::fs::write(&port_file, listener.local_addr()?.port().to_string())?;
    Ok(Instance::Primary(PrimaryInstance {
        _lock: lock,
        listener,
    }))
}

impl PrimaryInstance {
    /// Calls `on_show` (from a background thread) whenever another launch asks for the
    /// window.
    pub fn listen(self, on_show: impl Fn() + Send + 'static) {
        std::thread::Builder::new()
            .name("single-instance".into())
            .spawn(move || {
                let _lock = self._lock;
                for stream in self.listener.incoming().flatten() {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let mut line = String::new();
                    if BufReader::new(stream).read_line(&mut line).is_ok() && line.trim() == "show"
                    {
                        on_show();
                    }
                }
            })
            .expect("spawn single-instance listener");
    }
}
