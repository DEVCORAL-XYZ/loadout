//! Lets a second `loadout` command talk to the one that's running.

use crate::ui::{self, App};
use slint::Weak;
use std::io::{Read, Result, Write};
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::Duration;

/// How long the other side gets to say something.
const PATIENCE: Duration = Duration::from_secs(2);
const LONGEST_REQUEST: u64 = 4096;

fn socket() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map_or_else(std::env::temp_dir, PathBuf::from)
        .join("loadout.sock")
}

/// Fails if Loadout isn't running.
pub fn send(request: &str) -> Result<Answer> {
    let mut stream = UnixStream::connect(socket())?;
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.write_all(request.as_bytes())?;
    stream.shutdown(Shutdown::Write)?;
    let mut text = String::new();
    stream.read_to_string(&mut text)?;
    Ok(match text.split_once(' ') {
        Some(("ok", text)) => Ok(text.into()),
        Some((_, problem)) => Err(problem.into()),
        None => Err("Loadout didn't answer".into()),
    })
}

/// What to print, or what went wrong.
pub type Answer = std::result::Result<String, String>;

pub fn listen() -> Result<UnixListener> {
    let _ = std::fs::remove_file(socket()); // left over from a crash
    UnixListener::bind(socket())
}

pub fn stop_listening() {
    let _ = std::fs::remove_file(socket());
}

/// Answers requests until the program ends.
pub fn serve(listener: UnixListener, window: Weak<App>) {
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            if let Err(e) = answer(stream, &window) {
                eprintln!("Could not answer a loadout command: {e}");
            }
        }
    });
}

fn answer(mut stream: UnixStream, window: &Weak<App>) -> Result<()> {
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    let mut request = String::new();
    (&stream)
        .take(LONGEST_REQUEST)
        .read_to_string(&mut request)?;
    match ui::handle_request(window, request) {
        Ok(text) => write!(stream, "ok {text}"),
        Err(problem) => write!(stream, "error {problem}"),
    }
}
