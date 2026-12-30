//! A pretend device for tests, so they need no hardware.

use super::{Device, LONG, LONG_LEN, feature};
use std::fs::File;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixDatagram;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

/// Answers requests from a table. Anything else is refused, like real devices do.
pub struct FakeDevice {
    pub features: Vec<u16>,
    /// Feature, function, how the parameters start, and the reply.
    pub replies: Vec<(u16, u8, Vec<u8>, Vec<u8>)>,
    /// Feature, the function that sets a value, the one that reads it back, and how
    /// many parameters come before the value.
    pub memory: Vec<(u16, u8, u8, usize)>,
    /// Says it's busy this many times first.
    pub busy: usize,
    /// Fills every reply with junk, starting from this number.
    pub junk: Option<u32>,
}

/// Feature, function and parameters.
type Call = (u16, u8, Vec<u8>);

/// Watches and controls a pretend device from outside.
#[derive(Clone)]
pub struct Remote {
    /// Every request so far.
    pub calls: Arc<Mutex<Vec<Call>>>,
    pub awake: Arc<AtomicBool>,
}

impl Remote {
    /// How often a function was used.
    pub fn count(&self, feature: u16, function: u8) -> usize {
        let calls = self.calls.lock().unwrap();
        let matching = calls
            .iter()
            .filter(|(f, n, _)| (*f, *n) == (feature, function));
        matching.count()
    }
}

impl FakeDevice {
    pub fn open(self) -> (Device, Remote) {
        let (device, remote) = self.try_open();
        (device.unwrap(), remote)
    }

    pub fn try_open(mut self) -> (anyhow::Result<Device>, Remote) {
        if self.junk.is_some() {
            self.features = feature::ALL.into();
        }
        // Datagrams keep reports apart, as hidraw does.
        let (ours, theirs) = UnixDatagram::pair().unwrap();
        ours.set_nonblocking(true).unwrap();
        let remote = Remote {
            calls: Arc::default(),
            awake: Arc::new(true.into()),
        };
        let shared = remote.clone();
        std::thread::spawn(move || {
            let mut msg = [0; 64];
            while let Ok(LONG_LEN) = theirs.recv(&mut msg) {
                if shared.awake.load(Relaxed) {
                    let reply = self.answer(&msg[..LONG_LEN], &shared);
                    if theirs.send(&reply).is_err() {
                        return;
                    }
                }
            }
        });
        let file = File::from(OwnedFd::from(ours));
        (Device::from_file(Path::new("/fake"), file), remote)
    }

    fn answer(&mut self, msg: &[u8], remote: &Remote) -> [u8; LONG_LEN] {
        let (index, function, params) = (msg[2], msg[3] >> 4, &msg[4..]);
        let mut reply = [0; LONG_LEN];
        reply[..4].copy_from_slice(&msg[..4]);
        if index == 0 {
            let wanted = u16::from_be_bytes([params[0], params[1]]);
            let found = self.features.iter().position(|f| *f == wanted);
            reply[4] = found.map_or(0, |i| i as u8 + 1);
            return reply;
        }
        if self.busy > 0 {
            self.busy -= 1;
            reply[..6].copy_from_slice(&[LONG, 0xFF, 0xFF, index, msg[3], 8]);
            return reply;
        }
        if let Some(seed) = &mut self.junk {
            for byte in &mut reply[4..] {
                *seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                *byte = (*seed >> 16) as u8;
            }
            return reply;
        }
        let feature = self.features[index as usize - 1];
        remote
            .calls
            .lock()
            .unwrap()
            .push((feature, function, params.to_vec()));
        for (id, set, get, skip) in &self.memory {
            if (*id, *set) == (feature, function) {
                self.replies.retain(|(f, n, ..)| (*f, *n) != (*id, *get));
                let value = params[*skip..].to_vec();
                self.replies.push((feature, *get, vec![], value));
                return reply;
            }
        }
        let answer = self.replies.iter().find(|(f, n, starts_with, _)| {
            *f == feature && *n == function && params.starts_with(starts_with)
        });
        if let Some((_, _, _, data)) = answer {
            reply[4..4 + data.len()].copy_from_slice(data);
        } else {
            reply[..6].copy_from_slice(&[LONG, 0xFF, 0xFF, index, msg[3], 2]);
        }
        reply
    }
}

/// `kind` is the number HID++ uses for it.
fn named(name: &[u8], kind: u8) -> FakeDevice {
    let mut padded = name.to_vec();
    padded.resize(16, 0);
    FakeDevice {
        features: vec![feature::NAME],
        replies: vec![
            (feature::NAME, 0, vec![], vec![name.len() as u8]),
            (feature::NAME, 1, vec![], padded),
            (feature::NAME, 2, vec![], vec![kind]),
        ],
        memory: vec![],
        busy: 0,
        junk: None,
    }
}

pub fn fake_mouse() -> FakeDevice {
    named(b"FAKE MOUSE", 3)
}

/// 400 DPI, adjustable from 100 to 800, with one light that can be any color.
pub fn full_mouse() -> FakeDevice {
    let mut fake = fake_mouse();
    let (dpi, led) = (feature::ADJUSTABLE_DPI, feature::COLOR_LED);
    fake.features.extend([dpi, led]);
    let steps = vec![0, 0, 100, 0xE0, 50, 3, 0x20, 0, 0];
    fake.replies.extend([
        (dpi, 1, vec![], steps),
        (dpi, 2, vec![], vec![0, 1, 0x90]),
        (led, 0, vec![], vec![1]),
        (led, 1, vec![], vec![0, 0, 1, 1]),
        (led, 2, vec![], vec![0, 0, 0, 1]),
        (led, 3, vec![], vec![]),
        (led, 8, vec![], vec![]),
    ]);
    fake.memory.push((dpi, 3, 2, 0));
    fake
}

/// Sidetone at 20 and a five band equalizer, all flat.
pub fn full_headset() -> FakeDevice {
    let mut fake = named(b"FAKE HEADSET", 8);
    let (sidetone, eq, adc) = (feature::SIDETONE, feature::EQUALIZER, feature::ADC);
    fake.features.extend([sidetone, eq, adc]);
    let bands = vec![0, 0, 60, 0, 250, 3, 0xE8, 0x0F, 0xA0, 0x27, 0x10];
    fake.replies.extend([
        (sidetone, 0, vec![], vec![20]),
        (eq, 0, vec![], vec![5, 12]),
        (eq, 1, vec![], bands),
        (eq, 2, vec![], vec![0; 5]),
        (adc, 0, vec![], vec![0x0F, 0xA0, 1]),
        (adc, 1, vec![], vec![10]),
    ]);
    fake.memory
        .extend([(sidetone, 1, 0, 0), (eq, 3, 2, 1), (adc, 2, 1, 0)]);
    fake
}

/// Its keys 1 to 15 and its logo, 210, can each have a colour.
pub fn full_keyboard() -> FakeDevice {
    let mut fake = full_mouse();
    let (name, keys) = (feature::NAME, feature::KEY_LIGHTS);
    fake.replies.retain(|r| (r.0, r.1) != (name, 2));
    fake.features.push(keys);
    let mut second = vec![0, 1];
    second.resize(16, 0);
    second[2 + 98 / 8] = 1 << (98 % 8);
    fake.replies.extend([
        (name, 2, vec![], vec![0]),
        (keys, 0, vec![0, 0], vec![0, 0, 0xFF, 0xFF]),
        (keys, 0, vec![0, 1], second),
        (keys, 0, vec![0, 2], vec![0, 2]),
        (keys, 6, vec![], vec![]),
        (keys, 7, vec![], vec![]),
    ]);
    fake
}
