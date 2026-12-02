//! One Ramble at a time.
//!
//! A second launch (a double-click while Ramble sits in the tray, a
//! Start-menu click) must not start a second copy: two would fight over
//! the shortcut, the mic and the settings file. Instead the newcomer
//! knocks on the running copy's local socket and exits, and the running
//! copy shows its window, as the tray's Show does.
//!
//! Ported from baucord's `instance.rs`, with its fix for the restart
//! after an update: the copy the updater starts is told so in
//! [`RELAUNCH_ENV`], and waits for the old one to exit instead of
//! knocking on it. Without that, the new copy found the old one still
//! answering, took it for a running Ramble and quit, and the app closed
//! and never came back (baucord 1.2.0).
//!
//! The socket is a named pipe on Windows and a socket file in a folder
//! only this user can write elsewhere: `$XDG_RUNTIME_DIR` on Linux, the
//! app's data folder on macOS (and on Linux without one). A shared name
//! (Linux's abstract namespace, `/tmp`) let another account on the same
//! machine take the name first, and every launch then knocked on a
//! stranger and quit. The newcomer always knocks before binding: a live
//! copy answers the same way everywhere, while a refused bind means
//! different things per OS (a stale file after a crash, a held pipe
//! name on Windows).

use std::io::prelude::*;
use std::io::{self, BufReader};
use std::time::{Duration, Instant};

#[cfg(not(windows))]
use interprocess::local_socket::GenericFilePath;
#[cfg(windows)]
use interprocess::local_socket::GenericNamespaced;
use interprocess::local_socket::prelude::*;
use interprocess::local_socket::{Listener, ListenerOptions, Name, Stream};

/// Set by the updater on the copy it starts after installing: the copy
/// still answering the socket is the one exiting to make way.
pub const RELAUNCH_ENV: &str = "RAMBLE_RELAUNCH_AFTER_UPDATE";

/// How long a relaunched copy waits for the old one to exit. Exit is
/// normally tens of milliseconds; closing the mic can take a few
/// hundred.
const RELAUNCH_WAIT: Duration = Duration::from_secs(15);

/// How long a knock's line may take to arrive.
const KNOCK_WAIT: Duration = Duration::from_secs(1);

/// Who got here first.
pub enum Claim {
    /// This process. The listener runs on its own thread for the
    /// program's life and calls `on_show` for every knock.
    First,
    /// Another copy answered; it has been asked to show its window.
    AlreadyRunning,
}

/// Claims the one instance. Runs before the logger: a second copy must
/// exit without touching the running one's log. A guard that can't be
/// set up at all counts as being first: running beats refusing to.
pub fn claim(on_show: impl Fn() + Send + 'static) -> Claim {
    let Ok(name) = socket_name() else {
        return Claim::First;
    };
    if std::env::var_os(RELAUNCH_ENV).is_some() {
        wait_for_previous(&name);
    }
    // Knock first, on every platform (see the module's notes).
    if knock(name.clone()).is_ok() {
        return Claim::AlreadyRunning;
    }
    match ListenerOptions::new().name(name.clone()).create_sync() {
        Ok(listener) => {
            serve(listener, on_show);
            Claim::First
        }
        Err(e) if e.kind() == io::ErrorKind::AddrInUse => {
            // Nobody answered, yet the name is taken: a stale socket
            // file from a crash. Take it over.
            if let Ok(listener) = ListenerOptions::new()
                .name(name)
                .try_overwrite(true)
                .create_sync()
            {
                serve(listener, on_show);
            }
            Claim::First
        }
        Err(_) => {
            // Lost a race with a copy that bound between our knock and
            // our bind (Windows says PermissionDenied): knock again.
            if knock(name).is_ok() {
                Claim::AlreadyRunning
            } else {
                Claim::First
            }
        }
    }
}

/// After an update: the old copy started us and is exiting. Waits until
/// its socket stops answering (a bare connect: the listener ignores a
/// connection that says nothing). A copy still there after
/// [`RELAUNCH_WAIT`] is hung, and the normal knock then decides.
fn wait_for_previous(name: &Name<'static>) {
    let started = Instant::now();
    while started.elapsed() < RELAUNCH_WAIT {
        if Stream::connect(name.clone()).is_err() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// `ramble-<user>` as a named pipe: pipe names are per session on
/// Windows, and the user name keeps two accounts apart under one
/// session's terminal services.
#[cfg(windows)]
fn socket_name() -> io::Result<Name<'static>> {
    let user = std::env::var("USERNAME").unwrap_or_default();
    // Only what every pipe name accepts.
    let user: String = user
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    format!("ramble-{user}.sock").to_ns_name::<GenericNamespaced>()
}

/// `ramble.sock` in a folder only this user can write (see the module's
/// notes).
#[cfg(not(windows))]
fn socket_name() -> io::Result<Name<'static>> {
    let dir = dirs::runtime_dir()
        .or_else(|| dirs::data_local_dir().map(|d| d.join("ramble")))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no per-user folder"))?;
    std::fs::create_dir_all(&dir)?;
    Ok(dir
        .join("ramble.sock")
        .to_fs_name::<GenericFilePath>()?
        .into_owned())
}

/// Asks the running copy to show its window.
fn knock(name: Name<'static>) -> io::Result<()> {
    let mut conn = Stream::connect(name)?;
    conn.write_all(b"show\n")?;
    conn.flush()
}

/// Answers knocks for the program's life.
fn serve(listener: Listener, on_show: impl Fn() + Send + 'static) {
    let _ = std::thread::Builder::new()
        .name("ramble-instance".into())
        .spawn(move || {
            let mut line = String::new();
            for conn in listener.incoming() {
                let Ok(conn) = conn else { continue };
                // A knock is one short line, said at once: a peer that
                // says more, or nothing, is not waited on.
                let _ = conn.set_recv_timeout(Some(KNOCK_WAIT));
                line.clear();
                if BufReader::new(conn).take(16).read_line(&mut line).is_ok()
                    && line.trim() == "show"
                {
                    on_show();
                }
            }
        });
}
