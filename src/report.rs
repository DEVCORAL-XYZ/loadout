//! What a device can do, as text to paste into a bug report. Leaves out anything
//! personal, like serial numbers.

use crate::hidpp::{Device, Setting};
use std::fmt::Write;

/// The version of Loadout and what it runs on.
pub fn heading() -> String {
    let release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let name = release
        .lines()
        .find_map(|line| line.strip_prefix("PRETTY_NAME="))
        .map_or("Linux", |name| name.trim_matches('"'));
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let version = env!("CARGO_PKG_VERSION");
    if desktop.is_empty() {
        format!("Loadout {version} on {name}")
    } else {
        format!("Loadout {version} on {name}, {desktop}")
    }
}

/// Several lines about one device.
pub fn describe(device: &mut Device) -> String {
    let mut lines = vec![format!(
        "{} ({:?}, {})",
        device.name,
        device.kind,
        device.path.display()
    )];
    if let Some(battery) = device.battery() {
        lines.push(format!("  battery   {battery}"));
    }
    if let Ok(dpi) = device.get(Setting::Dpi)
        && let [lowest, .., highest] = device.dpi_steps[..]
    {
        lines.push(format!(
            "  speed     {dpi} DPI (supports {lowest} to {highest})"
        ));
    }
    if let Some(version) = &device.firmware {
        lines.push(format!("  firmware  {version}"));
    }
    if let Some(hz) = device.report_rate() {
        lines.push(format!("  polling   {hz} Hz"));
    }
    for zone in &device.zones {
        let mut effects = String::new();
        for (_, id) in &zone.effects {
            let _ = write!(effects, " {id:x}");
        }
        lines.push(format!("  lighting  {}, effects{effects}", zone.name));
    }
    // For adding support for devices we don't have.
    if let Ok(features) = device.feature_list() {
        let ids: Vec<String> = features.iter().map(|id| format!("{id:04x}")).collect();
        lines.push(format!("  features  {}", ids.join(" ")));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hidpp::fake::full_mouse;

    #[test]
    fn a_report_says_what_the_device_can_do() {
        let (mut mouse, _) = full_mouse().open();
        let text = describe(&mut mouse);
        assert!(text.starts_with("FAKE MOUSE (Mouse, /fake)\n"), "{text}");
        assert!(text.contains("400 DPI (supports 100 to 800)"), "{text}");
        assert!(text.contains("Primary, effects 1"), "{text}");
        assert!(heading().starts_with("Loadout "));
    }
}
