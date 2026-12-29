//! Some headsets, like the PRO X Wireless, only play your voice back while a
//! program is using their mic. This keeps the mic open and discards the audio.

use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};

/// Never fall back to another mic if the headset goes away.
const STREAM_PROPERTIES: &str = r#"{
    node.dont-fallback = true
    node.dont-reconnect = true
    media.name = "Headset voice playback"
}"#;

/// Closes the mic when dropped.
pub struct OpenMic(Child);

impl OpenMic {
    /// `product` is the headset's USB product ID.
    pub fn start(product: u16) -> Result<Self> {
        let dump = Command::new("pw-dump")
            .output()
            .context("PipeWire's tools are not installed")?;
        ensure!(dump.status.success(), "PipeWire is not running");
        let node = find_mic(&serde_json::from_slice(&dump.stdout)?, product)
            .context("its mic was not found")?;
        let mut command = Command::new("pw-record");
        command
            .args(["-P", STREAM_PROPERTIES])
            .args(["--raw", "--channels", "1", "--target", &node, "-"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // SAFETY: prctl is async-signal-safe. It closes the mic even if Loadout is killed.
        unsafe {
            command.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                Ok(())
            });
        }
        Ok(OpenMic(command.spawn()?))
    }

    pub fn is_running(&mut self) -> bool {
        matches!(self.0.try_wait(), Ok(None))
    }
}

impl Drop for OpenMic {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Name of the audio source that belongs to a Logitech USB product.
fn find_mic(dump: &Value, product: u16) -> Option<String> {
    let props = |o: &Value| o["info"]["props"].clone();
    let objects = dump.as_array()?;
    let id = format!("{product:#06x}");
    let device = objects.iter().find(|o| {
        let p = props(o);
        p["media.class"] == "Audio/Device"
            && p["device.vendor.id"] == "0x046d"
            && p["device.product.id"] == id.as_str()
    })?["id"]
        .as_u64()?;
    objects.iter().map(props).find_map(|p| {
        (p["media.class"] == "Audio/Source" && p["device.id"].as_u64() == Some(device))
            .then(|| p["node.name"].as_str().map(str::to_string))?
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn picks_the_headset_and_not_another_mic() {
        let device = |id, vendor, product| {
            json!({"id": id, "info": {"props": {
                "media.class": "Audio/Device",
                "device.vendor.id": vendor,
                "device.product.id": product,
            }}})
        };
        let node = |id, class, device, name| {
            json!({"id": id, "info": {"props": {
                "media.class": class,
                "device.id": device,
                "node.name": name,
            }}})
        };
        let dump = json!([
            device(1, "0x3142", "0x0c33"),
            device(2, "0x046d", "0x0aba"),
            node(3, "Audio/Source", 1, "fifine"),
            node(4, "Audio/Sink", 2, "speakers"),
            node(5, "Audio/Source", 2, "headset"),
            {"id": 6, "info": null},
        ]);
        assert_eq!(find_mic(&dump, 0x0ABA).as_deref(), Some("headset"));
        assert_eq!(find_mic(&dump, 0x0AB5), None);
    }
}
