//! Logitech HID++ 2.0 over /dev/hidraw.
//!
//! Protocol details (function numbers, lighting payload layouts, the battery
//! voltage curve) were learned from Solaar, GPL-2.0-or-later,
//! <https://github.com/pwr-Solaar/Solaar>.
//!
//! Lighting is sent with the "don't persist" flag and DPI writes are volatile.
//! Headsets may remember sound and power settings by themselves. Onboard "host
//! mode" is never enabled, because it breaks the function keys on the G915 TKL.
//! That also means the polling rate is read-only: devices refuse to change it.

#[cfg(test)]
pub mod fake;

use anyhow::{Context, Result, anyhow, bail};
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const LONG: u8 = 0x11;
const LONG_LEN: usize = 20;
/// How long a keyboard may take to let go of its lighting.
const HANDOVER: Duration = Duration::from_millis(if cfg!(test) { 0 } else { 100 });
const TIMEOUT: Duration = Duration::from_millis(if cfg!(test) { 250 } else { 600 });

/// A PRO X Wireless with this firmware got stuck restarting after its equaliser was
/// changed: <https://github.com/pwr-Solaar/Solaar/issues/3323>.
const BAD_EQUALIZER: &str = "12.01.B0203";

/// HID++ feature IDs. Each feature has numbered functions, which are the second
/// argument of `Device::call`.
mod feature {
    /// Lists the others.
    pub const FEATURE_SET: u16 = 0x0001;
    pub const FIRMWARE: u16 = 0x0003;
    pub const NAME: u16 = 0x0005;
    pub const BATTERY_STATUS: u16 = 0x1000;
    pub const BATTERY_VOLTAGE: u16 = 0x1001;
    pub const UNIFIED_BATTERY: u16 = 0x1004;
    pub const ADC: u16 = 0x1F20;
    pub const ADJUSTABLE_DPI: u16 = 0x2201;
    /// Newer mice, like the PRO X SUPERLIGHT 2, have this instead.
    pub const EXTENDED_DPI: u16 = 0x2202;
    pub const BRIGHTNESS: u16 = 0x8040;
    pub const REPORT_RATE: u16 = 0x8060;
    pub const EXTENDED_REPORT_RATE: u16 = 0x8061;
    pub const COLOR_LED: u16 = 0x8070;
    pub const RGB_EFFECTS: u16 = 0x8071;
    pub const ONBOARD_PROFILES: u16 = 0x8100;
    pub const SIDETONE: u16 = 0x8300;
    pub const EQUALIZER: u16 = 0x8310;
    pub const KEYBOARD_LAYOUT: u16 = 0x4540;
    pub const KEY_LIGHTS: u16 = 0x8081;
    pub const ALL: [u16; 18] = [
        ONBOARD_PROFILES,
        FIRMWARE,
        BRIGHTNESS,
        SIDETONE,
        EQUALIZER,
        NAME,
        BATTERY_STATUS,
        BATTERY_VOLTAGE,
        UNIFIED_BATTERY,
        ADC,
        ADJUSTABLE_DPI,
        EXTENDED_DPI,
        REPORT_RATE,
        EXTENDED_REPORT_RATE,
        COLOR_LED,
        RGB_EFFECTS,
        KEYBOARD_LAYOUT,
        KEY_LIGHTS,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Keyboard,
    Mouse,
    Headset,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
}

impl std::fmt::Display for Battery {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let suffix = if self.charging { ", charging" } else { "" };
        write!(f, "{}%{suffix}", self.percent)
    }
}

#[derive(Clone, Debug)]
pub struct Zone {
    pub index: u8,
    pub name: &'static str,
    pub effects: Vec<(u8, u16)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Effect {
    Off,
    Static,
    Breathe,
    Cycle,
    /// A rainbow moving across the keys.
    Wave,
    /// Spreads out from each key you press.
    Ripple,
}

impl Effect {
    /// Every way to ask for this effect, best first: its ID and settings. Devices
    /// have different versions, and a mouse with one light can't do a wave at all, so
    /// those end with the closest thing to it.
    fn options(self, [r, g, b]: [u8; 3]) -> Vec<(u16, [u8; 10])> {
        const PERIOD: [u8; 2] = 5000u16.to_be_bytes();
        const RIPPLE_PERIOD: [u8; 2] = 20u16.to_be_bytes();
        const TO_THE_RIGHT: u8 = 1;
        let [p1, p2] = PERIOD;
        let [q1, q2] = RIPPLE_PERIOD;
        let mut options = match self {
            Self::Off => vec![(0x00, [0; 10])],
            Self::Static => vec![(0x01, [r, g, b, 0, 0, 0, 0, 0, 0, 0])],
            Self::Breathe => vec![(0x0A, [r, g, b, p1, p2, 0, 100, 0, 0, 0])],
            Self::Cycle => vec![
                (0x03, [0, 0, 0, 0, 0, p1, p2, 100, 0, 0]),
                (0x15, [0, 255, 0, 0, 0, 0, p1, p2, 100, 0]),
            ],
            Self::Wave => vec![
                (0x16, [0, 255, 0, 0, 0, 0, p1, p2, 100, TO_THE_RIGHT]),
                // The period is split up here, as g810-led found on a real G815.
                (0x04, [0, 0, 0, 0, 0, 0, p2, TO_THE_RIGHT, 100, p1]),
            ],
            Self::Ripple => vec![
                (0x17, [r, g, b, 255, 0, 0, q1, q2, 0, 0]),
                (0x0B, [r, g, b, 0, q1, q2, 0, 0, 0, 0]),
            ],
        };
        match self {
            Self::Wave => options.extend(Self::Cycle.options([r, g, b])),
            Self::Ripple => options.extend(Self::Static.options([r, g, b])),
            _ => {}
        }
        options
    }
}

/// A single number that can be changed on a device.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Setting {
    Dpi,
    /// 0 up to `Device::brightness_max`.
    Brightness,
    /// 0 to 100.
    Sidetone,
    /// Minutes, 0 for never.
    AutoOff,
}

impl Setting {
    pub const ALL: [Setting; 4] = [Self::Dpi, Self::Brightness, Self::Sidetone, Self::AutoOff];

    fn feature(self) -> u16 {
        match self {
            Self::Dpi => feature::ADJUSTABLE_DPI,
            Self::Brightness => feature::BRIGHTNESS,
            Self::Sidetone => feature::SIDETONE,
            Self::AutoOff => feature::ADC,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct EqualizerInfo {
    pub min: i8,
    pub max: i8,
    pub bands_hz: Vec<u16>,
}

/// Colours for single keys, by the number of their light.
pub type KeyColors = BTreeMap<u8, [u8; 3]>;

pub struct Device {
    pub path: PathBuf,
    pub name: String,
    pub kind: Kind,
    pub dpi_steps: Vec<u16>,
    pub zones: Vec<Zone>,
    /// Every light that can have a colour of its own. Only for keyboards.
    pub key_lights: Vec<u8>,
    /// Whether it has the European shape, with a tall Enter.
    pub iso: bool,
    /// Whether single keys may still have colours from us.
    painted: bool,
    pub brightness_max: u16,
    pub firmware: Option<String>,
    file: File,
    features: HashMap<u16, u8>,
    /// Whether the last request got a reply.
    pub answering: bool,
}

enum Answer {
    Reply([u8; 16]),
    Refused(u8),
    Busy,
    /// No reply in time, or out of reach.
    Nothing,
}

/// Every Logitech hidraw node that can carry HID++ long reports.
pub fn candidates() -> Vec<PathBuf> {
    let Ok(dir) = fs::read_dir("/sys/class/hidraw") else {
        return vec![];
    };
    let mut found: Vec<PathBuf> = dir
        .flatten()
        .filter(|e| {
            let dev = e.path().join("device");
            let uevent = fs::read_to_string(dev.join("uevent")).unwrap_or_default();
            let descriptor = fs::read(dev.join("report_descriptor")).unwrap_or_default();
            uevent.contains(":0000046D:") && descriptor.windows(2).any(|w| w == [0x85, LONG])
        })
        .map(|e| Path::new("/dev").join(e.file_name()))
        .collect();
    found.sort();
    found
}

impl Device {
    /// Fails for receivers, sleeping devices and anything not speaking HID++ 2.0.
    pub fn open(path: &Path) -> Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)
            .with_context(|| format!("cannot open {}", path.display()))?;
        Self::from_file(path, file)
    }

    fn from_file(path: &Path, file: File) -> Result<Self> {
        let mut dev = Device {
            path: path.into(),
            name: String::new(),
            kind: Kind::Other,
            dpi_steps: vec![],
            zones: vec![],
            key_lights: vec![],
            iso: false,
            painted: false,
            brightness_max: 100,
            firmware: None,
            file,
            features: HashMap::new(),
            answering: true,
        };
        for id in feature::ALL {
            let [hi, lo] = id.to_be_bytes();
            let index = dev.request(0, 0, &[hi, lo])?[0];
            if index != 0 {
                dev.features.insert(id, index);
            }
        }
        dev.read_name()?;
        dev.dpi_steps = dev.read_dpi_steps().unwrap_or_default();
        dev.zones = dev.read_zones().unwrap_or_default();
        if dev.kind == Kind::Keyboard {
            dev.key_lights = dev.read_key_lights().unwrap_or_default();
            dev.iso = dev.read_iso().unwrap_or_default();
        }
        dev.firmware = dev.read_firmware().ok().flatten();
        if dev.kind == Kind::Headset && dev.firmware.as_deref() == Some(BAD_EQUALIZER) {
            dev.features.remove(&feature::EQUALIZER);
        }
        if let Ok(r) = dev.call(feature::BRIGHTNESS, 0, &[]) {
            dev.brightness_max = u16::from_be_bytes([r[0], r[1]]);
        }
        Ok(dev)
    }

    fn request(&mut self, index: u8, function: u8, params: &[u8]) -> Result<[u8; 16]> {
        const BUSY_TRIES: usize = 10;
        for _ in 0..BUSY_TRIES {
            let was_answering = std::mem::replace(&mut self.answering, false);
            let mut answer = self.exchange(index, function, params)?;
            if matches!(answer, Answer::Nothing) && was_answering {
                // Sleeping wireless devices often miss the request that wakes them.
                answer = self.exchange(index, function, params)?;
            }
            self.answering = !matches!(answer, Answer::Nothing);
            match answer {
                Answer::Reply(reply) => return Ok(reply),
                Answer::Refused(code) => bail!("device refused: {}", refusal(code)),
                Answer::Busy => std::thread::sleep(Duration::from_millis(30)),
                Answer::Nothing => bail!("asleep or switched off"),
            }
        }
        bail!("device is busy")
    }

    /// Sends one request and waits for its reply.
    fn exchange(&mut self, index: u8, function: u8, params: &[u8]) -> Result<Answer> {
        let mut buf = [0u8; 64];
        while matches!(self.file.read(&mut buf), Ok(n) if n > 0) {} // drop stale input

        let sets_effect = function == 1 && self.features.get(&feature::RGB_EFFECTS) == Some(&index);
        let id = if sets_effect {
            OPENRGB_ID
        } else {
            software_id()
        };
        let call = function << 4 | id;
        let mut msg = [0u8; LONG_LEN];
        msg[..4].copy_from_slice(&[LONG, 0xFF, index, call]);
        msg[4..4 + params.len()].copy_from_slice(params);
        self.file.write_all(&msg)?;

        let deadline = Instant::now() + TIMEOUT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(Answer::Nothing);
            }
            let mut pfd = libc::pollfd {
                fd: self.file.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: pfd is one valid pollfd that outlives the call.
            let ready = unsafe { libc::poll(&mut pfd, 1, left.as_millis() as i32 + 1) };
            if ready <= 0 {
                continue;
            }
            if pfd.revents & (libc::POLLERR | libc::POLLHUP) != 0 {
                bail!("device disconnected");
            }
            let n = match self.file.read(&mut buf) {
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => continue,
                Err(e) => return Err(e.into()),
            };
            if n < 7 || !matches!(buf[0], 0x10 | LONG) {
                continue;
            }
            if buf[2] == index && buf[3] == call {
                let mut out = [0; 16];
                let len = n.min(LONG_LEN) - 4;
                out[..len].copy_from_slice(&buf[4..4 + len]);
                return Ok(Answer::Reply(out));
            }
            if matches!(buf[2], 0x8F | 0xFF) && buf[3] == index && buf[4] == call {
                return match (buf[2], buf[5]) {
                    (0xFF, 8) => Ok(Answer::Busy),
                    (0xFF, code) => Ok(Answer::Refused(code)),
                    // Receivers speak the older HID++ 1.0, also on behalf of devices
                    // that are out of reach.
                    (_, 1) => bail!("this is a receiver or an older device"),
                    (_, 4 | 8 | 9) => Ok(Answer::Nothing),
                    (_, code) => bail!("unknown error {code:#04x} from its receiver"),
                };
            }
        }
    }

    fn call(&mut self, id: u16, function: u8, params: &[u8]) -> Result<[u8; 16]> {
        let index = *self
            .features
            .get(&id)
            .ok_or_else(|| anyhow!("feature {id:#06x} not supported"))?;
        self.request(index, function, params)
    }

    /// Whether it was unplugged. Plugged back in, it can get the same path again, but
    /// this connection stays dead.
    pub fn is_gone(&self) -> bool {
        is_dead(&self.file)
    }

    pub fn responds(&mut self) -> bool {
        self.call(feature::NAME, 0, &[]).is_ok()
    }

    fn read_name(&mut self) -> Result<()> {
        let len = self.call(feature::NAME, 0, &[])?[0] as usize;
        let mut raw = Vec::new();
        while raw.len() < len {
            raw.extend(self.call(feature::NAME, 1, &[raw.len() as u8])?);
        }
        raw.truncate(len);
        self.name = String::from_utf8_lossy(&raw)
            .trim_matches(['\0', ' '])
            .to_string();
        self.kind = match self.call(feature::NAME, 2, &[])?[0] {
            0 => Kind::Keyboard,
            3 => Kind::Mouse,
            8 => Kind::Headset,
            _ => Kind::Other,
        };
        Ok(())
    }

    pub fn battery(&mut self) -> Option<Battery> {
        if let Ok(r) = self.call(feature::UNIFIED_BATTERY, 1, &[]) {
            // Some devices leave the percentage at 0 and only give a rough level.
            // These are Solaar's numbers for them.
            let percent = match (r[0], r[1]) {
                (0, 8) => 90,
                (0, 4) => 50,
                (0, 2) => 20,
                (0, 1) => 5,
                (percent, _) => percent,
            };
            return Some(Battery {
                percent,
                charging: matches!(r[2], 1..=3),
            });
        }
        if let Ok(r) = self.call(feature::BATTERY_VOLTAGE, 0, &[]) {
            let percent = voltage_to_percent(u16::from_be_bytes([r[0], r[1]]));
            return Some(Battery {
                percent,
                charging: r[2] & 0x80 != 0,
            });
        }
        // Headsets report raw battery voltage, and an error while switched off.
        if let Ok(r) = self.call(feature::ADC, 0, &[]) {
            let percent = voltage_to_percent(u16::from_be_bytes([r[0], r[1]]));
            return (r[2] & 1 != 0).then_some(Battery {
                percent,
                charging: r[2] & 2 != 0,
            });
        }
        let r = self.call(feature::BATTERY_STATUS, 0, &[]).ok()?;
        Some(Battery {
            percent: r[0],
            charging: matches!(r[2], 1..=4),
        })
    }

    /// Reports what the device hears from its buttons and from other apps. Blocks until
    /// it's unplugged or `heard` returns false.
    pub fn watcher(&self) -> impl FnOnce(&dyn Fn(Heard) -> bool) + Send + 'static {
        let path = self.path.clone();
        let indexes: Vec<u8> = [
            feature::ONBOARD_PROFILES,
            feature::ADJUSTABLE_DPI,
            feature::EXTENDED_DPI,
            feature::BRIGHTNESS,
        ]
        .iter()
        .filter_map(|id| self.features.get(id).copied())
        .collect();
        let lights = [
            feature::COLOR_LED,
            feature::RGB_EFFECTS,
            feature::KEY_LIGHTS,
        ]
        .map(|id| self.features.get(&id).copied());
        move |heard| {
            let Ok(mut file) = File::open(path) else {
                return;
            };
            let mut buf = [0u8; 64];
            while let Ok(n) = file.read(&mut buf) {
                let news = news(&buf[..n], &indexes, lights);
                if n == 0 || news.is_some_and(|news| !heard(news)) {
                    return;
                }
            }
        }
    }

    /// USB product ID, from the kernel's "HID_ID=0003:0000046D:00000ABA".
    pub fn product_id(&self) -> Option<u16> {
        let uevent = Path::new("/sys/class/hidraw")
            .join(self.path.file_name()?)
            .join("device/uevent");
        let text = fs::read_to_string(uevent).ok()?;
        let id = text
            .lines()
            .find_map(|l| l.strip_prefix("HID_ID="))?
            .rsplit(':')
            .next()?;
        u32::from_str_radix(id, 16).ok()?.try_into().ok()
    }

    pub fn supports(&self, setting: Setting) -> bool {
        self.features.contains_key(&setting.feature())
            || (setting == Setting::Dpi && self.has_extended_dpi())
    }

    fn has_extended_dpi(&self) -> bool {
        self.features.contains_key(&feature::EXTENDED_DPI)
    }

    pub fn get(&mut self, setting: Setting) -> Result<u16> {
        let id = setting.feature();
        Ok(match setting {
            Setting::Dpi if self.has_extended_dpi() => {
                let r = self.call(feature::EXTENDED_DPI, 5, &[0])?;
                u16::from_be_bytes([r[1], r[2]])
            }
            Setting::Dpi => {
                let r = self.call(id, 2, &[0])?;
                let current = u16::from_be_bytes([r[1], r[2]]);
                if current == 0 {
                    u16::from_be_bytes([r[3], r[4]])
                } else {
                    current
                }
            }
            Setting::Brightness => {
                let r = self.call(id, 1, &[])?;
                u16::from_be_bytes([r[0], r[1]])
            }
            Setting::Sidetone => self.call(id, 0, &[])?[0].into(),
            Setting::AutoOff => self.call(id, 1, &[])?[0].into(),
        })
    }

    /// Returns the value really used, which is the nearest one the device supports.
    pub fn set(&mut self, setting: Setting, value: u16) -> Result<u16> {
        let value = match setting {
            Setting::Dpi => *self
                .dpi_steps
                .iter()
                .min_by_key(|s| s.abs_diff(value))
                .context("DPI is not adjustable")?,
            Setting::Brightness => value.min(self.brightness_max),
            Setting::Sidetone => value.min(100),
            Setting::AutoOff => value.min(255),
        };
        let [hi, lo] = value.to_be_bytes();
        let id = setting.feature();
        match setting {
            Setting::Dpi if self.has_extended_dpi() => self.set_extended_dpi(value)?,
            Setting::Dpi => self.call(id, 3, &[0, hi, lo])?,
            Setting::Brightness => self.call(id, 2, &[hi, lo])?,
            Setting::Sidetone => self.call(id, 1, &[lo])?,
            Setting::AutoOff => self.call(id, 2, &[lo])?,
        };
        if setting == Setting::Brightness {
            return self.get(setting); // keyboards round it to one of a few levels
        }
        Ok(value)
    }

    fn set_extended_dpi(&mut self, value: u16) -> Result<[u8; 16]> {
        const HAS_SEPARATE_Y: u8 = 1;
        let [hi, lo] = value.to_be_bytes();
        let abilities = self.call(feature::EXTENDED_DPI, 1, &[0])?[2];
        // The lift-off distance is sent along with the speed, so keep what's set.
        let lift_off = self.call(feature::EXTENDED_DPI, 5, &[0])?[9];
        let [y_hi, y_lo] = if abilities & HAS_SEPARATE_Y == 0 {
            [0, 0]
        } else {
            [hi, lo]
        };
        let msg = [0, hi, lo, y_hi, y_lo, lift_off];
        self.call(feature::EXTENDED_DPI, 6, &msg)
    }

    pub fn equalizer_info(&mut self) -> Result<EqualizerInfo> {
        let r = self.call(feature::EQUALIZER, 0, &[])?;
        let (count, range) = (r[0] as usize, r[1] as i8);
        let mut bands_hz = Vec::new();
        while bands_hz.len() < count {
            let page = self.call(feature::EQUALIZER, 1, &[bands_hz.len() as u8])?;
            bands_hz.extend(
                page[1..15]
                    .as_chunks()
                    .0
                    .iter()
                    .map(|c| u16::from_be_bytes(*c)),
            );
        }
        bands_hz.truncate(count);
        Ok(EqualizerInfo {
            min: if r[3] == 0 {
                range.saturating_neg()
            } else {
                r[3] as i8
            },
            max: if r[4] == 0 { range } else { r[4] as i8 },
            bands_hz,
        })
    }

    /// Gain per band in dB.
    pub fn equalizer(&mut self, bands: usize) -> Result<Vec<i8>> {
        let r = self.call(feature::EQUALIZER, 2, &[0])?;
        Ok(r.iter().take(bands).map(|b| *b as i8).collect())
    }

    pub fn set_equalizer(&mut self, levels: &[i8]) -> Result<()> {
        let mut msg = vec![2];
        msg.extend(levels.iter().take(15).map(|l| *l as u8));
        self.call(feature::EQUALIZER, 3, &msg)?;
        Ok(())
    }

    fn read_firmware(&mut self) -> Result<Option<String>> {
        for i in 0..self.call(feature::FIRMWARE, 0, &[])?[0] {
            let r = self.call(feature::FIRMWARE, 1, &[i])?;
            if r[0] & 0x0F == 0 {
                return Ok(Some(firmware_version(&r)));
            }
        }
        Ok(None)
    }

    /// The ID of everything the device can do, whether or not we use it.
    pub fn feature_list(&mut self) -> Result<Vec<u16>> {
        let [hi, lo] = feature::FEATURE_SET.to_be_bytes();
        let index = self.request(0, 0, &[hi, lo])?[0];
        let count = self.request(index, 0, &[])?[0];
        (1..=count)
            .map(|i| {
                let r = self.request(index, 1, &[i])?;
                Ok(u16::from_be_bytes([r[0], r[1]]))
            })
            .collect()
    }

    /// Polling rate in Hz.
    pub fn report_rate(&mut self) -> Option<u16> {
        const EXTENDED: [u16; 7] = [125, 250, 500, 1000, 2000, 4000, 8000];
        if let Ok(r) = self.call(feature::EXTENDED_REPORT_RATE, 2, &[]) {
            return EXTENDED.get(r[0] as usize).copied();
        }
        let ms = self.call(feature::REPORT_RATE, 1, &[]).ok()?[0];
        (ms > 0).then(|| 1000 / u16::from(ms))
    }

    fn read_dpi_steps(&mut self) -> Result<Vec<u16>> {
        let extended = self.has_extended_dpi();
        let mut raw = Vec::new();
        for page in 0..16 {
            if extended {
                // Values can be split across two pages.
                let reply = self.call(feature::EXTENDED_DPI, 2, &[0, 0, page])?;
                raw.extend_from_slice(&reply[3..]);
            } else {
                let reply = self.call(feature::ADJUSTABLE_DPI, 1, &[0, 0, page])?;
                raw.extend_from_slice(&reply[1..15]);
            }
            if raw.ends_with(&[0, 0]) {
                break;
            }
        }
        Ok(parse_dpi_steps(&raw))
    }

    /// The G903 lists both kinds of lighting. libratbag uses the older one there.
    fn has_rgb_effects(&self) -> bool {
        self.features.contains_key(&feature::RGB_EFFECTS)
            && !self.features.contains_key(&feature::COLOR_LED)
    }

    fn read_zones(&mut self) -> Result<Vec<Zone>> {
        // 0x8071 answers everything through function 0 and shifts zone info by a byte.
        let rgb = self.has_rgb_effects();
        let (id, zone_fn, effect_fn, shift) = if rgb {
            (feature::RGB_EFFECTS, 0, 0, 1)
        } else {
            (feature::COLOR_LED, 1, 2, 0)
        };
        let count = if rgb {
            self.call(id, 0, &[0xFF, 0xFF, 0])?[2]
        } else {
            self.call(id, 0, &[])?[0]
        };
        let mut zones = Vec::new();
        for index in 0..count {
            let r = self.call(id, zone_fn, &[index, 0xFF, 0])?;
            let name = match u16::from_be_bytes([r[1 + shift], r[2 + shift]]) {
                1 => "Primary",
                2 => "Logo",
                3 => "Left",
                4 => "Right",
                _ => "Lighting",
            };
            let mut effects = Vec::new();
            for e in 0..r[3 + shift] {
                let r = self.call(id, effect_fn, &[index, e, 0])?;
                effects.push((e, u16::from_be_bytes([r[2], r[3]])));
            }
            zones.push(Zone {
                index,
                name,
                effects,
            });
        }
        Ok(zones)
    }

    fn read_key_lights(&mut self) -> Result<Vec<u8>> {
        const PAGE: usize = 14 * 8;
        let mut lights = Vec::new();
        for page in 0..3u8 {
            let bits = &self.call(feature::KEY_LIGHTS, 0, &[0, page])?[2..];
            let first = usize::from(page) * PAGE;
            let on = (0..PAGE).filter(|i| bits[i / 8] >> (i % 8) & 1 != 0);
            lights.extend(on.filter_map(|i| u8::try_from(first + i).ok()));
        }
        // 0 and 255 aren't lights.
        lights.retain(|light| !matches!(light, 0 | 255));
        Ok(lights)
    }

    /// Only the American layouts, 1 and 2, have a wide Enter.
    fn read_iso(&mut self) -> Result<bool> {
        Ok(self.call(feature::KEYBOARD_LAYOUT, 0, &[])?[0] > 2)
    }

    /// Whether it has enough lights for waves and ripples.
    pub fn has_patterns(&self) -> bool {
        const PATTERNS: [u16; 4] = [0x04, 0x0B, 0x16, 0x17];
        let mut effects = self.zones.iter().flat_map(|z| &z.effects);
        effects.any(|(_, id)| PATTERNS.contains(id))
    }

    /// Apply one effect to every zone, until the device loses power. Single keys can
    /// differ from a plain colour.
    pub fn set_lighting(&mut self, effect: Effect, color: [u8; 3], keys: &KeyColors) -> Result<()> {
        let rgb = self.has_rgb_effects();
        if rgb {
            // Set (1) full software control (3), leaving idle dimming to the device (5).
            self.call(feature::RGB_EFFECTS, 5, &[1, 3, 5])?;
            // The lights sleep when nobody types for a while, and effects stay dark then.
            let power = self.call(feature::RGB_EFFECTS, 8, &[0]);
            if power.is_ok_and(|r| r[1] == ASLEEP) {
                self.call(feature::RGB_EFFECTS, 8, &[1, AWAKE])?;
            }
        } else {
            self.call(feature::COLOR_LED, 8, &[1])?;
        }
        for zone in self.zones.clone() {
            let slot = |id| zone.effects.iter().find(|(_, e)| *e == id).map(|e| e.0);
            let mut options = effect.options(color).into_iter();
            let Some((slot, params)) = options.find_map(|(id, p)| Some((slot(id)?, p))) else {
                continue;
            };
            let mut msg = vec![zone.index, slot];
            msg.extend(params);
            if rgb {
                msg.push(1); // apply now, in RAM only
                self.call(feature::RGB_EFFECTS, 1, &msg)?;
            } else {
                self.call(feature::COLOR_LED, 3, &msg)?;
            }
        }
        if effect == Effect::Static && (!keys.is_empty() || self.painted) {
            let first_time = !std::mem::replace(&mut self.painted, true);
            self.paint_keys(color, keys)?;
            if first_time {
                // Solaar found that it can miss the first one after taking control.
                self.paint_keys(color, keys)?;
            }
        }
        Ok(())
    }

    /// The colours of single keys lie on top of everything else, so this sets them all.
    fn paint_keys(&mut self, others: [u8; 3], keys: &KeyColors) -> Result<()> {
        const AT_ONCE: usize = 13;
        let mut by_color: BTreeMap<[u8; 3], Vec<u8>> = BTreeMap::new();
        for light in &self.key_lights {
            let color = keys.get(light).copied().unwrap_or(others);
            by_color.entry(color).or_default().push(*light);
        }
        if by_color.is_empty() {
            return Ok(());
        }
        for (color, lights) in by_color {
            for some in lights.chunks(AT_ONCE) {
                let msg = [&color[..], some].concat();
                self.call(feature::KEY_LIGHTS, 6, &msg)?;
            }
        }
        self.call(feature::KEY_LIGHTS, 7, &[0])?; // now show them
        Ok(())
    }

    /// What another app has lit up, such as OpenRGB, one entry per light. Empty when
    /// the device runs its own lighting or can't say.
    pub fn others_lighting(&mut self) -> Vec<Vec<u8>> {
        let mut read = || {
            if self.call(feature::COLOR_LED, 7, &[])?[0] != 1 {
                return Ok(vec![]);
            }
            let zones: Vec<u8> = self.zones.iter().map(|z| z.index).collect();
            zones
                .into_iter()
                .map(|zone| Ok(self.call(feature::COLOR_LED, 14, &[zone])?[..12].to_vec()))
                .collect::<Result<_>>()
        };
        read().unwrap_or_default()
    }

    /// Hand lighting back to the device, or to what `others_lighting` found.
    pub fn release_lighting(&mut self, others: &[Vec<u8>]) -> Result<()> {
        self.painted = false;
        if !self.has_rgb_effects() {
            let in_control = !others.is_empty();
            self.call(feature::COLOR_LED, 8, &[in_control.into()])?;
            for light in others {
                self.call(feature::COLOR_LED, 3, light)?;
            }
            return Ok(());
        }
        // The G915 takes control back if an effect was set moments ago, so check.
        for _ in 0..5 {
            self.call(feature::RGB_EFFECTS, 5, &[1, 0, 0])?;
            std::thread::sleep(HANDOVER);
            if self.call(feature::RGB_EFFECTS, 5, &[0])?[1] == 0 {
                return Ok(());
            }
        }
        bail!("lighting could not be handed back")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heard {
    /// A button changed the DPI, profile or brightness.
    Button,
    /// Another app changed the lights.
    OtherLighting,
}

/// What a message means, going by the feature indexes of the buttons and of the lights:
/// `COLOR_LED`, `RGB_EFFECTS` and `KEY_LIGHTS`.
fn news(msg: &[u8], buttons: &[u8], lights: [Option<u8>; 3]) -> Option<Heard> {
    if msg.len() < 7 || !matches!(msg[0], 0x10 | LONG) {
        return None;
    }
    let (index, function, id) = (msg[2], msg[3] >> 4, msg[3] & 0x0F);
    // Events carry software ID 0; replies carry the ID of whoever asked.
    if id == 0 {
        return buttons.contains(&index).then_some(Heard::Button);
    }
    let place = lights.iter().position(|i| *i == Some(index));
    let repaints = match (place, function) {
        (Some(0), 3) | (Some(2), 7) => true,
        // Taking control. Handing it back, or only asking, has a 0 here.
        (Some(1), 5) => msg[4] == 1 && msg[5] != 0,
        (Some(1), 1) => id != OPENRGB_ID, // that could be us
        _ => false,
    };
    (repaints && id != software_id()).then_some(Heard::OtherLighting)
}

/// Power modes of the lights.
const AWAKE: u8 = 1;
const ASLEEP: u8 = 3;

/// Tags our requests so replies to other HID++ programs are ignored. That includes a
/// second `loadout`, so it's not the same for each. 0 is for events.
///
/// Left out: 1 is the kernel's, and 7, 14 and 15 are OpenRGB's.
fn software_id() -> u8 {
    const FREE: [u8; 11] = [2, 3, 4, 5, 6, 8, 9, 10, 11, 12, 13];
    FREE[std::process::id() as usize % FREE.len()]
}

/// OpenRGB 1.1 takes anyone else's reply about an effect for the keyboard going idle.
/// It then dims it and paints its own colours again, so those requests carry its ID.
const OPENRGB_ID: u8 = 7;

fn is_dead(file: &File) -> bool {
    let mut pfd = libc::pollfd {
        fd: file.as_raw_fd(),
        events: 0, // errors are always reported
        revents: 0,
    };
    // SAFETY: pfd is one valid pollfd that outlives the call.
    unsafe { libc::poll(&mut pfd, 1, 0) };
    pfd.revents & (libc::POLLERR | libc::POLLHUP) != 0
}

/// The error codes of HID++ 2.0.
fn refusal(code: u8) -> String {
    let reason = match code {
        2 => "invalid argument",
        3 => "value out of range",
        4 => "hardware error",
        5 => "not allowed",
        6 => "no such feature",
        7 => "no such function",
        9 => "unsupported",
        _ => return format!("unknown error {code:#04x}"),
    };
    reason.into()
}

fn firmware_version(r: &[u8; 16]) -> String {
    let build = u16::from_be_bytes([r[6], r[7]]);
    let version = format!("{:02X}.{:02X}", r[4], r[5]);
    if build == 0 {
        version
    } else {
        format!("{version}.B{build:04X}")
    }
}

/// Values are literal DPIs, except 0b111 in the top bits: "step by N up to the next value".
fn parse_dpi_steps(raw: &[u8]) -> Vec<u16> {
    let mut steps: Vec<u16> = Vec::new();
    let mut words = raw.as_chunks().0.iter().map(|c| u16::from_be_bytes(*c));
    while let Some(word) = words.next().filter(|w| *w != 0) {
        if word >> 13 == 0b111 {
            let step = word & 0x1FFF;
            let (Some(&from), Some(to)) = (steps.last(), words.next()) else {
                break;
            };
            if step == 0 || to <= from {
                break;
            }
            steps.extend((from..=to).step_by(step as usize).skip(1));
        } else {
            steps.push(word);
        }
    }
    steps
}

fn voltage_to_percent(mv: u16) -> u8 {
    const CURVE: [(u16, u8); 13] = [
        (4186, 100),
        (4067, 90),
        (3989, 80),
        (3922, 70),
        (3859, 60),
        (3811, 50),
        (3778, 40),
        (3751, 30),
        (3717, 20),
        (3671, 10),
        (3646, 5),
        (3579, 2),
        (3500, 0),
    ];
    if mv >= CURVE[0].0 {
        return 100;
    }
    for pair in CURVE.windows(2) {
        let ((hi_mv, hi), (lo_mv, lo)) = (pair[0], pair[1]);
        if mv >= lo_mv {
            let share = f32::from(mv - lo_mv) / f32::from(hi_mv - lo_mv);
            return (f32::from(lo) + share * f32::from(hi - lo)).round() as u8;
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::fake::{fake_mouse, full_headset, full_mouse};
    use super::*;

    #[test]
    fn reads_and_sets_a_mouse() {
        let mut fake = fake_mouse();
        fake.features.push(feature::ADJUSTABLE_DPI);
        fake.replies.extend([
            (
                feature::ADJUSTABLE_DPI,
                1,
                vec![],
                vec![0, 0, 100, 0xE0, 50, 3, 0x20, 0, 0],
            ),
            (feature::ADJUSTABLE_DPI, 2, vec![], vec![0, 1, 0x90]),
            (feature::ADJUSTABLE_DPI, 3, vec![], vec![]),
        ]);
        let (mut mouse, remote) = fake.open();
        assert_eq!(
            (mouse.name.as_str(), mouse.kind),
            ("FAKE MOUSE", Kind::Mouse)
        );
        assert_eq!(mouse.get(Setting::Dpi).unwrap(), 400);
        assert_eq!(mouse.set(Setting::Dpi, 610).unwrap(), 600);
        let calls = remote.calls.lock().unwrap();
        let (_, function, params) = calls.last().unwrap();
        assert_eq!((*function, &params[..3]), (3, &[0, 2, 0x58][..]));
    }

    #[test]
    fn reads_and_sets_a_newer_mouse() {
        const DPI: u16 = feature::EXTENDED_DPI;
        let mut fake = fake_mouse();
        fake.features.extend([DPI, feature::EXTENDED_REPORT_RATE]);
        // 100 to 32000 in steps of 50, with the last value split across pages.
        let first = vec![
            0, 0, 0, 0, 100, 0xE0, 50, 3, 0x20, 0xE0, 100, 0x0F, 0xA0, 0xE0, 200, 0x7D,
        ];
        fake.replies.extend([
            (DPI, 1, vec![], vec![0, 0, 3]),
            (DPI, 2, vec![0, 0, 0], first),
            (DPI, 2, vec![0, 0, 1], vec![0, 0, 1, 0]),
            (
                DPI,
                5,
                vec![],
                vec![0, 6, 0x40, 3, 0x20, 6, 0x40, 3, 0x20, 2],
            ),
            (DPI, 6, vec![], vec![]),
            (feature::EXTENDED_REPORT_RATE, 2, vec![], vec![5]),
        ]);
        let (mut mouse, remote) = fake.open();
        assert!(mouse.supports(Setting::Dpi));
        assert_eq!(mouse.dpi_steps.first(), Some(&100));
        assert_eq!(mouse.dpi_steps.last(), Some(&32000));
        assert_eq!(mouse.get(Setting::Dpi).unwrap(), 1600);
        assert_eq!(mouse.report_rate(), Some(4000));
        assert_eq!(mouse.set(Setting::Dpi, 870).unwrap(), 900);
        let calls = remote.calls.lock().unwrap();
        let (_, function, params) = calls.last().unwrap();
        // Both directions, and the lift-off distance it already had.
        assert_eq!(
            (*function, &params[..6]),
            (6, &[0, 3, 0x84, 3, 0x84, 2][..])
        );
    }

    #[test]
    fn refused_requests_are_errors() {
        let (mut mouse, _) = fake_mouse().open();
        assert!(mouse.get(Setting::Dpi).is_err());
        assert!(mouse.battery().is_none());
        assert!(!mouse.supports(Setting::Sidetone));
    }

    #[test]
    fn notices_a_dead_connection() {
        let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        let file = File::from(std::os::fd::OwnedFd::from(ours));
        assert!(!is_dead(&file));
        drop(theirs);
        assert!(is_dead(&file));
    }

    #[test]
    fn rough_battery_levels_become_percentages() {
        let percent = |reply: [u8; 3]| {
            let mut fake = fake_mouse();
            fake.features.push(feature::UNIFIED_BATTERY);
            let id = feature::UNIFIED_BATTERY;
            fake.replies.push((id, 1, vec![], reply.to_vec()));
            fake.open().0.battery().unwrap().percent
        };
        assert_eq!(percent([82, 4, 0]), 82);
        assert_eq!(percent([0, 4, 0]), 50);
        assert_eq!(percent([0, 1, 0]), 5);
        assert_eq!(percent([0, 0, 0]), 0);
    }

    #[test]
    fn lists_every_feature() {
        let mut fake = fake_mouse();
        fake.features.push(feature::FEATURE_SET);
        fake.replies.extend([
            (feature::FEATURE_SET, 0, vec![], vec![2]),
            (feature::FEATURE_SET, 1, vec![1], vec![0x22, 0x01]),
            (feature::FEATURE_SET, 1, vec![2], vec![0x80, 0x70]),
        ]);
        let (mut mouse, _) = fake.open();
        assert_eq!(mouse.feature_list().unwrap(), [0x2201, 0x8070]);
    }

    #[test]
    fn busy_devices_are_asked_again() {
        let mut fake = fake_mouse();
        fake.busy = 3;
        let (mouse, _) = fake.open();
        assert_eq!(mouse.name, "FAKE MOUSE");
    }

    #[test]
    fn dpi_ranges_expand() {
        assert_eq!(
            parse_dpi_steps(&[0, 100, 0xE0, 50, 0, 250, 0, 0]),
            [100, 150, 200, 250]
        );
        assert_eq!(parse_dpi_steps(&[1, 0x90, 3, 0x20, 0, 0]), [400, 800]);
        assert_eq!(parse_dpi_steps(&[0, 100, 0xE0, 0, 0, 250]), [100]); // zero step must not hang
    }

    #[test]
    fn voltage_curve() {
        assert_eq!(voltage_to_percent(4041), 87); // what Solaar shows for the same reading
        assert_eq!(
            (voltage_to_percent(5000), voltage_to_percent(3000)),
            (100, 0)
        );
    }

    #[test]
    fn a_risky_equalizer_is_left_alone() {
        let equalizer_with = |build: [u8; 4]| {
            let mut fake = full_headset();
            let id = feature::FIRMWARE;
            fake.features.push(id);
            fake.replies.push((id, 0, vec![], vec![1]));
            let [major, minor, hi, lo] = build;
            let version = vec![0, 0, 0, 0, major, minor, hi, lo];
            fake.replies.push((id, 1, vec![], version));
            fake.open().0.equalizer_info().is_ok()
        };
        assert!(equalizer_with([0x12, 0x02, 0x02, 0x12]));
        assert!(!equalizer_with([0x12, 0x01, 0x02, 0x03]));
    }

    #[test]
    fn firmware_matches_solaar() {
        let g502 = [
            0, 0x55, 0x31, 0, 0x74, 0, 0, 5, 1, 0xC0, 0x8B, 0, 0, 0, 0, 0,
        ];
        assert_eq!(firmware_version(&g502), "74.00.B0005");
    }

    #[test]
    fn effects_fall_back_to_what_the_device_has() {
        let (mut mouse, remote) = full_mouse().open();
        assert!(!mouse.has_patterns());
        mouse
            .set_lighting(Effect::Ripple, [1, 2, 3], &KeyColors::new())
            .unwrap();
        let calls = remote.calls.lock().unwrap();
        let (_, _, params) = calls.last().unwrap();
        // Light 0, its effect in slot 0, which is a solid color.
        assert_eq!(params[..5], [0, 0, 1, 2, 3]);
    }

    #[test]
    fn the_older_lighting_wins_when_there_are_two() {
        let mut fake = full_mouse();
        fake.features.push(feature::RGB_EFFECTS);
        let (mut mouse, remote) = fake.open();
        mouse
            .set_lighting(Effect::Static, [1, 2, 3], &KeyColors::new())
            .unwrap();
        mouse.release_lighting(&[]).unwrap();
        assert_eq!(remote.count(feature::COLOR_LED, 3), 1);
        let calls = remote.calls.lock().unwrap();
        assert!(calls.iter().all(|(id, ..)| *id != feature::RGB_EFFECTS));
    }

    #[test]
    fn effect_payloads() {
        let first = |effect: Effect| effect.options([1, 2, 3])[0];
        let expected = [
            (Effect::Static, 0x01, [1, 2, 3, 0, 0, 0, 0, 0, 0, 0]),
            (
                Effect::Breathe,
                0x0A,
                [1, 2, 3, 0x13, 0x88, 0, 100, 0, 0, 0],
            ),
            (Effect::Cycle, 0x03, [0, 0, 0, 0, 0, 0x13, 0x88, 100, 0, 0]),
            (Effect::Wave, 0x16, [0, 255, 0, 0, 0, 0, 0x13, 0x88, 100, 1]),
            (Effect::Ripple, 0x17, [1, 2, 3, 255, 0, 0, 0, 20, 0, 0]),
        ];
        for (effect, id, params) in expected {
            assert_eq!(first(effect), (id, params));
        }
        let older_wave = (0x04, [0, 0, 0, 0, 0, 0, 0x88, 1, 100, 0x13]);
        assert_eq!(Effect::Wave.options([1, 2, 3])[1], older_wave);
    }

    #[test]
    fn single_keys_get_their_colors() {
        const KEYS: u16 = feature::KEY_LIGHTS;
        let mut fake = super::fake::full_keyboard();
        fake.features.push(feature::KEYBOARD_LAYOUT);
        fake.replies
            .push((feature::KEYBOARD_LAYOUT, 0, vec![], vec![3]));
        let (mut keyboard, remote) = fake.open();
        assert!(keyboard.iso);
        let lights: Vec<u8> = (1..16).chain([112 + 98]).collect();
        assert_eq!(keyboard.key_lights, lights);

        let (blue, red) = ([0, 0, 255], [255, 0, 0]);
        let none = KeyColors::new();
        keyboard.set_lighting(Effect::Static, blue, &none).unwrap();
        assert_eq!(remote.count(KEYS, 6), 0); // nothing special about it
        // 200 isn't on this keyboard, as in a profile from someone else.
        let keys = [(4, red), (200, red)].into();
        keyboard.set_lighting(Effect::Static, blue, &keys).unwrap();
        let last_frame = |sent: usize| -> Vec<Vec<u8>> {
            let calls = remote.calls.lock().unwrap();
            let paints = calls.iter().filter(|c| (c.0, c.1) == (KEYS, 6));
            let paints: Vec<_> = paints.map(|c| c.2.clone()).collect();
            paints[paints.len() - sent..].to_vec()
        };
        let sent = last_frame(3);
        assert_eq!(sent[0][..5], [0, 0, 255, 1, 2]);
        assert_eq!(sent[1][..6], [0, 0, 255, 15, 210, 0]);
        assert_eq!(sent[2][..5], [255, 0, 0, 4, 0]);
        // Afterwards the old colours have to be painted over.
        keyboard.set_lighting(Effect::Static, blue, &none).unwrap();
        assert!(last_frame(2).iter().all(|m| m[..3] == blue));
    }

    #[test]
    fn sleeping_lights_are_woken() {
        const RGB: u16 = feature::RGB_EFFECTS;
        for (power, wakes) in [(ASLEEP, 1), (AWAKE, 0)] {
            let mut fake = super::fake::full_keyboard();
            fake.features.retain(|id| *id != feature::COLOR_LED);
            fake.features.push(RGB);
            fake.replies.extend([
                (RGB, 0, vec![0xFF, 0xFF], vec![0, 0, 0]),
                (RGB, 5, vec![], vec![]),
                (RGB, 8, vec![0], vec![0, power]),
                (RGB, 8, vec![1, AWAKE], vec![1, AWAKE]),
            ]);
            let (mut keyboard, remote) = fake.open();
            keyboard
                .set_lighting(Effect::Wave, [0; 3], &KeyColors::new())
                .unwrap();
            let calls = remote.calls.lock().unwrap();
            let woken = calls.iter().filter(|c| (c.0, c.1, c.2[0]) == (RGB, 8, 1));
            assert_eq!(woken.count(), wakes);
        }
    }

    #[test]
    fn other_apps_changing_the_lights_are_noticed() {
        // As a real G915 answered OpenRGB 1.1.
        let hear = |index: u8, call: u8, params: [u8; 3]| {
            let mut msg = vec![LONG, 0xFF, index, call];
            msg.extend(params);
            msg.resize(LONG_LEN, 0);
            news(&msg, &[14], [None, Some(10), Some(11)])
        };
        let ours = software_id();
        assert_eq!(hear(14, 0x00, [0; 3]), Some(Heard::Button));
        for (index, call, params) in [
            (10, 0x57, [1, 3, 5]), // takes control
            (11, 0x77, [0; 3]),    // shows painted keys
            (10, 0x1E, [0; 3]),    // sets an effect, with the older code
        ] {
            assert_eq!(hear(index, call, params), Some(Heard::OtherLighting));
            assert_eq!(hear(index, call & 0xF0 | ours, params), None);
            assert_eq!(hear(index, call & 0xF0, params), None); // an event
        }
        assert_eq!(hear(10, 0x57, [1, 0, 0]), None); // hands control back
        assert_eq!(hear(10, 0x57, [0, 3, 5]), None); // only asks
        assert_eq!(hear(10, 0x17, [0; 3]), None); // could be us
        assert_eq!(hear(5, 0x07, [0; 3]), None); // nothing to do with lights
        assert_eq!(news(&[LONG, 0xFF], &[14], [None; 3]), None);
    }
}
