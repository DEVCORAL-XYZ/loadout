//! Asks for permission to use Logitech devices, by installing our udev rule.

use crate::lang::tr;
use anyhow::{Context, Result, bail, ensure};
use std::io::Write;
use std::process::{Command, Stdio};

const RULE: &str = include_str!("../packaging/70-loadout.rules");

/// Run as root, with the rule as its input.
const INSTALL: &str = "umask 022 \
    && mkdir -p /etc/udev/rules.d \
    && cat > /etc/udev/rules.d/70-loadout.rules \
    && udevadm control --reload \
    && udevadm trigger --subsystem-match=hidraw --settle";

/// Shows the desktop's own password window and waits for it. `false` if the
/// user changed their mind.
pub fn ask() -> Result<bool> {
    let mut child = Command::new("pkexec")
        .args(["/bin/sh", "-c", INSTALL])
        .stdin(Stdio::piped())
        .spawn()
        .context("pkexec is not installed")?;
    let mut input = child.stdin.take().context("no way to send the rule")?;
    // Fails if the window is closed first, which the exit code tells us anyway.
    let _ = input.write_all(RULE.as_bytes());
    drop(input);
    match child.wait()?.code() {
        Some(126) => return Ok(false),
        Some(127) => bail!(tr(
            "you're not allowed to do this, or nothing could ask for a password"
        )),
        code => ensure!(code == Some(0), "the rule could not be installed"),
    }
    Ok(true)
}
