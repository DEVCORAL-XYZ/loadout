//! Tells you when a battery is running low.

use crate::hidpp::Battery;
use crate::lang::fill;
use crate::notification;
use std::collections::HashSet;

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

    /// Whether it still needs charging.
    pub fn is_low(&self, device: &str) -> bool {
        self.warned.contains(device)
    }
}

/// Says so with a desktop notification.
pub fn notify(device: &str, battery: Battery) {
    let title = fill("{} battery is low", &[&device]);
    let text = fill("{}% left. Time to plug it in.", &[&battery.percent]);
    std::thread::spawn(move || notification::show(&title, &text, "battery-low"));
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
        assert!(!watch.is_low("mouse"));
        let mut news = |percent, charging| watch.is_news("mouse", Battery { percent, charging });
        assert!(news(10, false));
        assert!(!news(17, false));
        assert!(watch.is_low("mouse"));
        assert!(watch.is_news(
            "keyboard",
            Battery {
                percent: 5,
                charging: false
            }
        ));
    }
}
