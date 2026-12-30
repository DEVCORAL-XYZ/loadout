//! Looks for a newer version once a day, if you've asked it to. Nothing else in
//! Loadout goes online.

use crate::lang::tr;
use anyhow::{Context, Result, bail};
use std::process::{Command, Stdio};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::Duration;

/// Sends you on to the newest version's page, which has the version in its address.
const LATEST: &str = "https://github.com/DEVCORAL-XYZ/loadout/releases/latest";
const DAY: Duration = Duration::from_hours(24);
/// When logging in, we can be up before the network is.
const RETRY: Duration = Duration::from_mins(10);

/// Send it whether to look. `tell` gets the newer version if there is one, or what
/// went wrong.
pub fn start(tell: impl Fn(Result<Option<String>>) + Send + 'static) -> Sender<bool> {
    let (tx, wanted) = channel();
    std::thread::spawn(move || {
        let mut on = false;
        let mut wait = DAY;
        loop {
            match wanted.recv_timeout(wait) {
                Ok(new) => on = new,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            wait = DAY;
            if on {
                let found = newer();
                if found.is_err() {
                    wait = RETRY;
                }
                tell(found);
            }
        }
    });
    tx
}

fn newer() -> Result<Option<String>> {
    // Saves building in a whole web client for one address.
    let output = Command::new("curl")
        .args(["--silent", "--show-error", "--proto", "=https"])
        .args(["--max-time", "20", "--output", "/dev/null"])
        .args(["--write-out", "%{redirect_url}", LATEST])
        .stdin(Stdio::null())
        .output()
        .context(tr("curl isn't installed"))?;
    if !output.status.success() {
        bail!(tr("GitHub couldn't be reached"));
    }
    let address = String::from_utf8_lossy(&output.stdout);
    let version = version_in(&address).context(tr("GitHub gave an odd answer"))?;
    Ok((numbers(version) > numbers(env!("CARGO_PKG_VERSION"))).then(|| version.into()))
}

/// The "0.5.0" in ".../releases/tag/v0.5.0".
fn version_in(address: &str) -> Option<&str> {
    let version = address.trim().rsplit_once("/tag/v")?.1;
    numbers(version).map(|_| version)
}

fn numbers(version: &str) -> Option<[u32; 3]> {
    let parts: Vec<u32> = version
        .split('.')
        .map(|part| part.parse().ok())
        .collect::<Option<_>>()?;
    parts.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_compared_as_numbers() {
        let page = "https://github.com/DEVCORAL-XYZ/loadout/releases/tag/";
        assert_eq!(version_in(&format!("{page}v0.10.2\n")), Some("0.10.2"));
        for odd in ["", "v1", "v1.2", "v1.2.3-beta", "v1.2.3/../x", "0.1.0"] {
            assert_eq!(version_in(&format!("{page}{odd}")), None, "{odd}");
        }
        assert_eq!(version_in("https://github.com/login"), None);
        assert!(numbers("0.10.0") > numbers("0.9.3"));
        assert!(numbers("1.0.0") > numbers("0.99.0"));
        assert!(numbers(env!("CARGO_PKG_VERSION")).is_some());
    }
}
