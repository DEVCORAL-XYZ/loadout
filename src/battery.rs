//! Tells you when a battery is running low.

use crate::hidpp::Battery;
use std::collections::{HashMap, HashSet};

/// Percent. Also when the window starts showing the level in red.
pub const LOW: u8 = 15;
/// A battery has to get back above this before it can be low again. Readings
/// wobble, and nobody wants to be told twice.
const RECOVERED: u8 = 25;

/// Remembers who has been warned about, so each charge gets one notice.
#[derive(Default)]
pub struct Watch {
    warned: HashSet<String>,
}

impl Watch {
    /// Whether to say something about this reading.
    pub fn is_news(&mut self, device: &str, battery: Battery) -> bool {
        if battery.charging || battery.percent > RECOVERED {
            self.warned.remove(device);
            return false;
        }
        battery.percent <= LOW && self.warned.insert(device.into())
    }
}

/// Shows a desktop notification without waiting for it.
pub fn notify(device: &str, battery: Battery) {
    let title = format!("{device} battery is low");
    let text = format!("{}% left. Time to plug it in.", battery.percent);
    std::thread::spawn(move || {
        if let Err(e) = zbus::block_on(send(&title, &text)) {
            eprintln!("Could not show a notification: {e}");
        }
    });
}

async fn send(title: &str, text: &str) -> zbus::Result<()> {
    const SERVER: &str = "org.freedesktop.Notifications";
    let actions: [&str; 0] = [];
    let hints = HashMap::from([("desktop-entry", zbus::Variant::from("loadout"))]);
    let default_timeout = -1;
    let message = (
        "Loadout",
        0u32,
        "battery-low",
        title,
        text,
        &actions[..],
        hints,
        default_timeout,
    );
    let connection = zbus::Connection::session().await?;
    connection
        .call_method(
            Some(SERVER),
            "/org/freedesktop/Notifications",
            Some(SERVER),
            "Notify",
            &message,
        )
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warns_once_per_charge() {
        let mut watch = Watch::default();
        let mut news = |percent, charging| watch.is_news("mouse", Battery { percent, charging });
        assert!(!news(50, false));
        assert!(news(15, false));
        assert!(!news(14, false));
        assert!(!news(17, false)); // a wobble isn't a recharge
        assert!(!news(15, false));
        assert!(!news(15, true));
        assert!(news(12, false)); // unplugged again while still low
        assert!(!news(80, false));
        assert!(news(10, false));
        assert!(watch.is_news(
            "keyboard",
            Battery {
                percent: 5,
                charging: false
            }
        ));
    }

    /// Needs a desktop, so run it by hand: `cargo test -- --ignored`.
    #[test]
    #[ignore = "shows a real notification"]
    fn shows_a_notification() {
        zbus::block_on(send("Test battery is low", "12% left.")).unwrap();
    }
}
