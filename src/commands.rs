//! Runs a profile's own commands as its game starts and closes.

use crate::lang::tr;
use crate::notification;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// How long the last game's command may take before the next game's starts anyway.
const PATIENCE: Duration = Duration::from_secs(2);

/// Runs one, then the other. Either can be empty.
pub fn run(first: &str, second: &str) {
    // Started right here, as Loadout may be about to quit.
    let first = start(first);
    let second = second.to_string();
    std::thread::spawn(move || {
        let waiting_since = Instant::now();
        let mut first = first;
        while let Some((child, _)) = &mut first
            && matches!(child.try_wait(), Ok(None))
            && waiting_since.elapsed() < PATIENCE
        {
            std::thread::sleep(Duration::from_millis(20));
        }
        let second = start(&second);
        for (child, command) in first.into_iter().chain(second) {
            finish(child, &command);
        }
    });
}

fn start(command: &str) -> Option<(Child, String)> {
    use std::os::unix::process::CommandExt;
    let command = command.trim();
    if command.is_empty() {
        return None;
    }
    let mut shell = Command::new("sh");
    // SAFETY: both calls are async-signal-safe, and the set lives on this stack.
    // Loadout holds back the signals that end programs, and children would too, so
    // nothing could close them.
    unsafe {
        shell.pre_exec(|| {
            let mut none: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&raw mut none);
            libc::sigprocmask(libc::SIG_SETMASK, &raw const none, std::ptr::null_mut());
            Ok(())
        });
    }
    let child = shell
        .args(["-c", command])
        .current_dir(std::env::home_dir().unwrap_or_else(|| "/".into()))
        .stdin(Stdio::null())
        .process_group(0) // so Ctrl+C on Loadout leaves it alone
        .spawn()
        .map_err(|e| eprintln!("Could not run \"{command}\": {e}"))
        .ok()?;
    Some((child, command.into()))
}

/// Waits for it, and speaks up if the program wasn't there to run.
fn finish(mut child: Child, command: &str) {
    const NOT_ALLOWED: i32 = 126;
    const NOT_FOUND: i32 = 127;
    let code = child.wait().ok().and_then(|status| status.code());
    if matches!(code, Some(NOT_ALLOWED | NOT_FOUND)) {
        notification::show(tr("A command didn't work"), command, "dialog-warning");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_can_be_closed() {
        // Held back here, as in `main`.
        // SAFETY: plain libc calls on a signal set that lives on this stack.
        unsafe {
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigaddset(&raw mut set, libc::SIGTERM);
            libc::pthread_sigmask(libc::SIG_BLOCK, &raw const set, std::ptr::null_mut());
        }
        let (mut child, _) = start("exec sleep 5").unwrap();
        // SAFETY: the child is ours and hasn't been waited for.
        unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
        let status = child.wait().unwrap();
        assert_eq!(status.code(), None, "it ran to the end");
    }

    #[test]
    fn commands_run_in_order() {
        let file = std::env::temp_dir().join(format!("loadout-commands-{}", std::process::id()));
        let path = file.display();
        run(
            &format!("sleep 0.1; echo closed >> '{path}'"),
            &format!("echo started >> '{path}'"),
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut text = String::new();
        while !text.contains("started") && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
            text = std::fs::read_to_string(&file).unwrap_or_default();
        }
        let _ = std::fs::remove_file(&file);
        assert_eq!(text, "closed\nstarted\n");
        assert!(start("  ").is_none());
    }
}
