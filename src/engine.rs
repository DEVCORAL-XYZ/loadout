//! Background thread that owns the devices and applies the active profile.

use crate::battery;
use crate::commands;
use crate::config::{Config, Lighting, Target};
use crate::games::{self, Game, Process};
use crate::hidpp::{self, Battery, Device, Effect, EqualizerInfo, Heard, KeyColors, Kind, Setting};
use crate::lang::{fill, tr};
use crate::mic::{self, OpenMic};
use crate::originals::{self, Original, Originals};
use crate::report;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const TICK: Duration = Duration::from_secs(2);
const BATTERY_EVERY: Duration = Duration::from_secs(30);
/// How long another app has to leave the lights alone before we put ours back.
const QUIET: Duration = Duration::from_millis(300);
/// If ours don't last this long, the other app is putting its own back too.
const PEACE: Duration = Duration::from_secs(10);
const MAX_COMEBACKS: u32 = 3;
const RETRY_EVERY: Duration = Duration::from_secs(10);
const RESTORE_ATTEMPTS: usize = 4;
const FADE: Duration = Duration::from_millis(400);
/// Leaves devices some time for everything else.
const FADE_STEP: Duration = Duration::from_millis(20);

/// Sent to the engine.
pub enum Msg {
    Config(Config),
    /// A button on this device changed something.
    Changed(PathBuf),
    /// Another app, such as OpenRGB, changed the lights of this device.
    Repainted(PathBuf),
    /// Try devices that could not be opened again, right now.
    Retry,
    /// Whether the mic is muted, or why we can't tell.
    Muted(anyhow::Result<bool>),
    /// Describe every device, for a bug report.
    Describe(Box<dyn FnOnce(String) + Send>),
    Quit,
}

/// One device, as shown in the window.
#[derive(Clone, Debug, PartialEq)]
pub struct GearInfo {
    pub full_name: String,
    pub name: String,
    pub kind: Kind,
    pub online: bool,
    pub battery: Option<Battery>,
    pub firmware: Option<String>,
    pub polling_hz: Option<u16>,
    pub has_lighting: bool,
    pub has_patterns: bool,
    pub has_key_lights: bool,
    pub iso: bool,
    pub dpi_max: Option<u16>,
    pub brightness_max: u16,
    /// What the device is set to now.
    pub values: BTreeMap<Setting, u16>,
    pub equalizer: Option<(EqualizerInfo, Vec<i8>)>,
}

impl GearInfo {
    pub fn value(&self, setting: Setting) -> Option<u16> {
        self.values.get(&setting).copied()
    }
}

/// Everything the window needs to show.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub gear: Vec<GearInfo>,
    pub active: usize,
    pub game: Option<String>,
    pub notice: Option<String>,
    /// Why the keyboard isn't in the profile's colour.
    pub signal: Option<String>,
    /// There is a device here that we are not allowed to use.
    pub locked: bool,
}

/// Something we changed, and what to put back afterwards.
struct Override<T> {
    original: T,
    /// `None` when it has to be sent again.
    sent: Option<T>,
}

impl<T> Override<T> {
    fn new(original: T) -> Self {
        Override {
            original,
            sent: None,
        }
    }
}

/// A connected device and what we have done to it.
struct Slot {
    dev: Device,
    online: bool,
    battery: Option<Battery>,
    polling_hz: Option<u16>,
    values: BTreeMap<Setting, u16>,
    equalizer: Option<(EqualizerInfo, Vec<i8>)>,
    changed: BTreeMap<Setting, Override<u16>>,
    changed_equalizer: Option<Override<Vec<i8>>>,
    lighting: Option<Lighting>,
    keys: KeyColors,
    lighting_lost: bool,
    /// When another app last changed the lights, if ours aren't back yet.
    repainted: Option<Instant>,
    /// When we last put ours back, and how often in a row.
    comebacks: (Option<Instant>, u32),
    /// What to go back to, while we have changed it.
    original_lighting: Option<Vec<Vec<u8>>>,
    mic: Option<OpenMic>,
}

impl Slot {
    /// `original` is what an earlier run changed and never got to put back.
    fn new(dev: Device, original: Original) -> Self {
        let mut slot = Slot {
            dev,
            online: false,
            battery: None,
            polling_hz: None,
            values: BTreeMap::new(),
            equalizer: None,
            changed: original
                .values
                .into_iter()
                .map(|(setting, value)| (setting, Override::new(value)))
                .collect(),
            changed_equalizer: original.equalizer.map(Override::new),
            lighting: None,
            keys: KeyColors::new(),
            lighting_lost: false,
            repainted: None,
            comebacks: (None, 0),
            original_lighting: original.lighting,
            mic: None,
        };
        slot.refresh();
        slot
    }

    /// Checks whether the device is awake and reads its current state.
    fn refresh(&mut self) {
        let was_online = self.online;
        self.battery = self.dev.battery();
        // A headset's dongle answers even when the headset is off.
        self.online =
            self.battery.is_some() || (self.dev.kind != Kind::Headset && self.dev.responds());
        if !self.online {
            return;
        }
        if !was_online {
            // It may have lost power, so send everything again.
            self.changed.values_mut().for_each(|c| c.sent = None);
            self.changed_equalizer
                .iter_mut()
                .for_each(|c| c.sent = None);
            self.lighting_lost = self.original_lighting.is_some();
        }
        self.polling_hz = self.dev.report_rate();
        self.read_values(&Setting::ALL);
        self.equalizer = self.read_equalizer().ok();
    }

    fn read_equalizer(&mut self) -> anyhow::Result<(EqualizerInfo, Vec<i8>)> {
        let info = match self.equalizer.take() {
            Some((info, _)) => info, // never changes, so read it once
            None => self.dev.equalizer_info()?,
        };
        let levels = self.dev.equalizer(info.bands_hz.len())?;
        Ok((info, levels))
    }

    /// Keeps the mic open while the profile wants your voice played back.
    fn keep_mic_open(&mut self, target: &Target) -> anyhow::Result<()> {
        let level = target.values.get(&Setting::Sidetone).copied().unwrap_or(0);
        if !self.online || level == 0 || !self.dev.supports(Setting::Sidetone) {
            self.mic = None;
        } else if !self.mic.as_mut().is_some_and(OpenMic::is_running) {
            self.mic = None;
            self.mic = Some(OpenMic::start(self.dev.product_id().unwrap_or_default())?);
        }
        Ok(())
    }

    fn read_values(&mut self, settings: &[Setting]) {
        for &setting in settings {
            if self.dev.supports(setting)
                && let Ok(value) = self.dev.get(setting)
            {
                self.values.insert(setting, value);
            }
        }
    }

    /// Sends whatever differs from the target, and puts back what it no longer asks
    /// for. One refused setting doesn't stop the others.
    fn apply(&mut self, target: &Target) -> anyhow::Result<()> {
        let mut result = Ok(());
        for setting in Setting::ALL {
            if self.dev.supports(setting) {
                let want = target.values.get(&setting).copied();
                result = result.and(self.apply_value(setting, want));
                if result.is_err() && !self.dev.answering {
                    return result; // the rest would only time out too
                }
            }
        }
        result = result.and(self.apply_equalizer(target.equalizer.as_deref()));
        result.and(self.apply_lighting(target.lighting, &target.keys))
    }

    /// Puts everything back before quitting. Sleeping wireless devices often miss
    /// the first request, so this asks more than once.
    fn restore(&mut self) {
        for _ in 0..RESTORE_ATTEMPTS {
            match self.apply(&Target::default()) {
                Ok(()) => return,
                Err(e) => eprintln!("Restoring {}: {e:#}", short_name(&self.dev.name)),
            }
        }
    }

    fn apply_value(&mut self, setting: Setting, want: Option<u16>) -> anyhow::Result<()> {
        let Some(want) = want else {
            if let Some(change) = self.changed.get(&setting) {
                let restored = self.dev.set(setting, change.original)?;
                self.values.insert(setting, restored);
                self.changed.remove(&setting);
            }
            return Ok(());
        };
        let change = match self.changed.entry(setting) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(Override::new(self.dev.get(setting)?)),
        };
        if change.sent != Some(want) {
            let used = self.dev.set(setting, want)?;
            self.values.insert(setting, used);
            change.sent = Some(want);
        }
        Ok(())
    }

    fn apply_equalizer(&mut self, want: Option<&[i8]>) -> anyhow::Result<()> {
        let Some((info, levels)) = &mut self.equalizer else {
            return Ok(());
        };
        if let Some(want) = want.filter(|w| w.len() == info.bands_hz.len()) {
            // A shared profile can hold anything, and too much is painfully loud.
            let want: Vec<i8> = want
                .iter()
                .map(|&level| level.max(info.min).min(info.max))
                .collect();
            let change = self
                .changed_equalizer
                .get_or_insert_with(|| Override::new(levels.clone()));
            if change.sent.as_ref() != Some(&want) {
                self.dev.set_equalizer(&want)?;
                levels.clone_from(&want);
                change.sent = Some(want);
            }
        } else if let Some(change) = &self.changed_equalizer {
            self.dev.set_equalizer(&change.original)?;
            levels.clone_from(&change.original);
            self.changed_equalizer = None;
        }
        Ok(())
    }

    fn apply_lighting(&mut self, want: Option<Lighting>, keys: &KeyColors) -> anyhow::Result<()> {
        let up_to_date = self.lighting == want && self.keys == *keys && !self.lighting_lost;
        if self.dev.zones.is_empty() || up_to_date {
            return Ok(());
        }
        match want {
            Some((effect, color)) => {
                if self.original_lighting.is_none() {
                    self.original_lighting = Some(self.dev.others_lighting());
                }
                self.dev.set_lighting(effect, color, keys)?;
            }
            None => {
                let original = self.original_lighting.as_deref().unwrap_or_default();
                self.dev.release_lighting(original)?;
                self.original_lighting = None;
            }
        }
        self.lighting = want;
        self.keys.clone_from(keys);
        self.lighting_lost = false;
        Ok(())
    }

    /// Has our lighting sent again once another app has finished changing it. Gives up on
    /// apps that keep at it, or the lights would flicker for good.
    fn win_back_lighting(&mut self, now: Instant) {
        if self.repainted.is_none_or(|at| now < at + QUIET) {
            return;
        }
        self.repainted = None;
        let (last, times) = self.comebacks;
        let in_a_row = last.is_some_and(|at| now < at + PEACE);
        let times = if in_a_row { times + 1 } else { 1 };
        if self.lighting.is_none() || times > MAX_COMEBACKS {
            return;
        }
        self.comebacks = (Some(now), times);
        self.lighting_lost = true;
        if self.original_lighting.is_some() {
            // The other app's new colours are the ones to go back to.
            self.original_lighting = Some(self.dev.others_lighting());
        }
    }

    fn original(&self) -> Original {
        Original {
            values: self
                .changed
                .iter()
                .map(|(setting, change)| (*setting, change.original))
                .collect(),
            equalizer: self.changed_equalizer.as_ref().map(|c| c.original.clone()),
            lighting: self.original_lighting.clone(),
        }
    }

    fn info(&self) -> GearInfo {
        GearInfo {
            full_name: self.dev.name.clone(),
            name: short_name(&self.dev.name),
            kind: self.dev.kind,
            online: self.online,
            battery: self.battery,
            firmware: self.dev.firmware.clone(),
            polling_hz: self.polling_hz,
            has_lighting: !self.dev.zones.is_empty(),
            has_patterns: self.dev.has_patterns(),
            has_key_lights: !self.dev.key_lights.is_empty(),
            iso: self.dev.iso,
            dpi_max: self.dev.dpi_steps.last().copied(),
            brightness_max: self.dev.brightness_max,
            values: self.values.clone(),
            equalizer: self.equalizer.clone(),
        }
    }
}

/// Starts the engine. `publish` runs on its thread whenever there is something new to show.
pub fn start(
    config: Config,
    warning: Option<String>,
    publish: impl Fn(Snapshot) + Send + 'static,
) -> (Sender<Msg>, JoinHandle<()>) {
    let (tx, inbox) = channel();
    let events = tx.clone();
    let mic_watch = mic::watch_mute(move |muted| drop(events.send(Msg::Muted(muted))));
    let _ = mic_watch.send(config.mic_light);
    let engine = Engine {
        config,
        save_error: warning,
        inbox,
        events: tx.clone(),
        slots: Vec::new(),
        closed: HashMap::new(),
        processes: Vec::new(),
        next_tick: Instant::now(),
        next_battery: Instant::now() + BATTERY_EVERY,
        time_asleep: time_asleep(),
        battery_watch: battery::Watch::default(),
        originals: originals::load(),
        active: 0,
        playing: None,
        mic_watch,
        mic_muted: false,
        mic_error: None,
    };
    (tx, std::thread::spawn(move || engine.run(publish)))
}

struct Closed {
    retry_at: Instant,
    problem: String,
    permission_denied: bool,
}

struct Engine {
    config: Config,
    save_error: Option<String>,
    inbox: Receiver<Msg>,
    /// Handed to device watchers, so they can report button presses.
    events: Sender<Msg>,
    slots: Vec<Slot>,
    /// Devices that could not be opened.
    closed: HashMap<PathBuf, Closed>,
    processes: Vec<Process>,
    next_tick: Instant,
    next_battery: Instant,
    time_asleep: Duration,
    battery_watch: battery::Watch,
    originals: Originals,
    /// The profile used last time.
    active: usize,
    /// The game that was running last time.
    playing: Option<Game>,
    /// Told whether to watch the mic.
    mic_watch: Sender<bool>,
    mic_muted: bool,
    mic_error: Option<String>,
}

/// How long the computer has been asleep since it was turned on.
fn time_asleep() -> Duration {
    let read = |clock| {
        let mut time = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: time is valid for writing, and both clocks always exist on Linux.
        unsafe { libc::clock_gettime(clock, &raw mut time) };
        Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
    };
    // Only one of them keeps going during sleep.
    let awake = read(libc::CLOCK_MONOTONIC);
    read(libc::CLOCK_BOOTTIME).saturating_sub(awake)
}

impl Engine {
    fn run(mut self, publish: impl Fn(Snapshot)) {
        let mut last: Option<Snapshot> = None;
        while self.handle_messages() {
            if Instant::now() >= self.next_tick {
                self.next_tick = Instant::now() + TICK;
                self.processes = games::running();
                self.find_devices();
                self.refresh_devices();
            }
            for slot in &mut self.slots {
                slot.win_back_lighting(Instant::now());
            }
            let snapshot = self.apply_profile();
            if last.as_ref() != Some(&snapshot) {
                let old_notice = last.and_then(|l| l.notice);
                if let Some(notice) = &snapshot.notice
                    && snapshot.notice != old_notice
                {
                    eprintln!("{notice}");
                }
                last = Some(snapshot.clone());
                publish(snapshot);
            }
        }
        self.run_commands(None);
        for slot in &mut self.slots {
            slot.restore();
        }
        self.save_originals();
    }

    /// Waits for messages until the next tick. Returns false when it is time to quit.
    fn handle_messages(&mut self) -> bool {
        let repainted = self.slots.iter().filter_map(|s| s.repainted);
        let next = repainted.map(|at| at + QUIET).min();
        let next = next.map_or(self.next_tick, |at| at.min(self.next_tick));
        let wait = next.saturating_duration_since(Instant::now());
        let mut message = self.inbox.recv_timeout(wait);
        // Dragging a slider sends many configs; only the newest matters.
        let mut newest = None;
        let mut changed = HashSet::new();
        let mut curious = Vec::new();
        let keep_going = loop {
            match message {
                Ok(Msg::Config(config)) => newest = Some(config),
                Ok(Msg::Changed(path)) => {
                    changed.insert(path);
                }
                Ok(Msg::Repainted(path)) => {
                    let mut slots = self.slots.iter_mut();
                    if self.config.keep_lighting
                        && let Some(slot) = slots.find(|s| s.dev.path == path)
                    {
                        slot.repainted = Some(Instant::now());
                    }
                }
                Ok(Msg::Retry) => {
                    self.closed.clear();
                    self.next_tick = Instant::now();
                }
                Ok(Msg::Muted(muted)) => {
                    let problem = muted.as_ref().err();
                    self.mic_error = problem
                        .map(|e| fill("Can't tell if your mic is muted: {}", &[&format!("{e:#}")]));
                    self.mic_muted = muted.unwrap_or(false);
                }
                Ok(Msg::Describe(answer)) => curious.push(answer),
                Ok(Msg::Quit) | Err(RecvTimeoutError::Disconnected) => break false,
                Err(RecvTimeoutError::Timeout) => break true,
            }
            message = self.inbox.recv_timeout(Duration::ZERO);
        };
        if let Some(config) = newest {
            let result = config.save();
            self.save_error = result
                .err()
                .map(|e| fill("Could not save your profiles: {}", &[&format!("{e:#}")]));
            let _ = self.mic_watch.send(config.mic_light);
            self.config = config;
        }
        for slot in &mut self.slots {
            if changed.contains(&slot.dev.path) {
                slot.read_values(&[Setting::Dpi, Setting::Brightness]);
            }
        }
        for answer in curious {
            answer(self.describe());
        }
        keep_going
    }

    fn describe(&mut self) -> String {
        let mut parts = vec![report::heading()];
        for slot in &mut self.slots {
            parts.push(if slot.online {
                report::describe(&mut slot.dev)
            } else {
                format!("{}: off or asleep", slot.dev.name)
            });
        }
        for (path, closed) in &self.closed {
            parts.push(format!("{}: skipped, {}", path.display(), closed.problem));
        }
        parts.join("\n")
    }

    /// Opens newly connected devices and forgets unplugged ones.
    fn find_devices(&mut self) {
        let now = Instant::now();
        let paths = hidpp::candidates();
        self.slots
            .retain(|s| paths.contains(&s.dev.path) && !s.dev.is_gone());
        self.closed.retain(|path, _| paths.contains(path));
        for path in paths {
            let known = self.slots.iter().any(|s| s.dev.path == path);
            let too_soon = self.closed.get(&path).is_some_and(|c| now < c.retry_at);
            if known || too_soon {
                continue;
            }
            match Device::open(&path) {
                Ok(dev) => {
                    self.closed.remove(&path);
                    let watch = dev.watcher();
                    let events = self.events.clone();
                    std::thread::spawn(move || {
                        let tell = |heard| match heard {
                            Heard::Button => Msg::Changed(path.clone()),
                            Heard::OtherLighting => Msg::Repainted(path.clone()),
                        };
                        watch(&|heard| events.send(tell(heard)).is_ok());
                    });
                    let original = self.originals.get(&dev.name).cloned();
                    self.slots
                        .push(Slot::new(dev, original.unwrap_or_default()));
                }
                Err(e) => {
                    let closed = Closed {
                        retry_at: now + RETRY_EVERY,
                        problem: format!("{e:#}"),
                        permission_denied: is_permission_denied(&e),
                    };
                    self.closed.insert(path, closed);
                }
            }
        }
        self.slots.sort_by_key(|s| s.dev.kind as u8);
    }

    fn refresh_devices(&mut self) {
        let time_asleep = time_asleep();
        if time_asleep > self.time_asleep + Duration::from_secs(1) {
            self.time_asleep = time_asleep;
            // USB devices lose power too, so treat them all as new arrivals.
            for slot in &mut self.slots {
                slot.online = false;
            }
        }
        let battery_due = Instant::now() >= self.next_battery;
        if battery_due {
            self.next_battery = Instant::now() + BATTERY_EVERY;
        }
        for slot in &mut self.slots {
            if battery_due || !slot.online {
                slot.refresh();
            } else {
                // In case a mouse doesn't announce changes.
                slot.read_values(&[Setting::Dpi]);
            }
            if let Some(battery) = slot.battery
                && self.battery_watch.is_news(&slot.dev.name, battery)
                && self.config.battery_notices
            {
                battery::notify(&short_name(&slot.dev.name), battery);
            }
        }
    }

    /// Unplugged devices stay on the list until they're back.
    fn save_originals(&mut self) {
        let mut originals = self.originals.clone();
        for slot in &self.slots {
            let original = slot.original();
            if original == Original::default() {
                originals.remove(&slot.dev.name);
            } else {
                originals.insert(slot.dev.name.clone(), original);
            }
        }
        if originals != self.originals {
            if let Err(e) = originals::save(&originals) {
                eprintln!("Could not remember your device settings: {e:#}");
            }
            self.originals = originals;
        }
    }

    /// What the keyboard has to tell you right now, and how it looks.
    fn signal(&self) -> Option<(Lighting, String)> {
        const RED: [u8; 3] = [255, 0, 0];
        const ORANGE: [u8; 3] = [255, 90, 0];
        let keyboard = |s: &Slot| s.dev.kind == Kind::Keyboard && !s.dev.zones.is_empty();
        if !self.slots.iter().any(keyboard) {
            return None;
        }
        if self.config.mic_light && self.mic_muted {
            let reason = tr("The keyboard is red because your mic is muted");
            return Some(((Effect::Static, RED), reason.into()));
        }
        let mut slots = self.slots.iter();
        // Once it's off it can't tell us it was charged.
        let low = slots.find(|s| s.online && self.battery_watch.is_low(&s.dev.name))?;
        let name = short_name(&low.dev.name);
        self.config.battery_light.then(|| {
            let reason = fill(
                "The keyboard is orange because the {} battery is low",
                &[&name],
            );
            ((Effect::Breathe, ORANGE), reason)
        })
    }

    /// Runs what the last game's profile wants at the end, and this one's at the start.
    fn run_commands(&mut self, game: Option<Game>) {
        if self.playing == game {
            return;
        }
        let last = std::mem::replace(&mut self.playing, game);
        let profile_of = |game: &Option<Game>| {
            let game = game.as_ref()?;
            let mut profiles = self.config.profiles.iter();
            profiles.position(|p| p.games.contains(game))
        };
        let (from, to) = (profile_of(&last), profile_of(&self.playing));
        if from != to {
            let commands = |i: usize| &self.config.profiles[i].commands;
            let end = from.map_or("", |i| &commands(i).end);
            commands::run(end, to.map_or("", |i| &commands(i).start));
        }
    }

    /// Brings every device in line with the active profile and reports the result.
    fn apply_profile(&mut self) -> Snapshot {
        let (active, game) = self.config.active(&self.processes);
        let game = game.cloned();
        self.run_commands(game.clone());
        let signal = self.signal();
        let target = |config: &Config, dev: &Device| {
            let mut target = config.target(active, &dev.name);
            if dev.kind == Kind::Keyboard
                && let Some((lighting, _)) = &signal
            {
                target.lighting = Some(*lighting);
                target.keys.clear();
            }
            target
        };
        if std::mem::replace(&mut self.active, active) != active && self.config.fade {
            fade(&mut self.slots, |dev| target(&self.config, dev));
        }
        let mut notice = self.save_error.clone().or(self.mic_error.clone());
        for slot in &mut self.slots {
            let target = target(&self.config, &slot.dev);
            if slot.online
                && let Err(e) = slot.apply(&target)
            {
                notice = Some(format!("{}: {e:#}", short_name(&slot.dev.name)));
                // If it went to sleep, it's checked and set up again on the next tick.
                slot.online = slot.dev.answering;
            }
            if let Err(e) = slot.keep_mic_open(&target) {
                let name = short_name(&slot.dev.name);
                notice = Some(fill(
                    "{0} can't play your voice back: {1}",
                    &[&name, &format!("{e:#}")],
                ));
            }
        }
        self.save_originals();
        Snapshot {
            gear: self.slots.iter().map(Slot::info).collect(),
            active,
            game: game.map(|g| g.name),
            notice,
            signal: signal.map(|(_, reason)| reason),
            locked: self.closed.values().any(|c| c.permission_denied),
        }
    }
}

/// Blends lights that go from one plain colour to another. Speed and sound change
/// first, as those matter as soon as a game starts. Anything that goes wrong is left
/// for `Slot::apply` to deal with.
fn fade(slots: &mut [Slot], target: impl Fn(&Device) -> Target) {
    let mut fading = Vec::new();
    for slot in slots.iter_mut().filter(|s| s.online && !s.lighting_lost) {
        let mut target = target(&slot.dev);
        let to = std::mem::replace(&mut target.lighting, slot.lighting);
        target.keys.clone_from(&slot.keys); // single keys change at the end
        if let (Some((Effect::Static, from)), Some((Effect::Static, to))) = (slot.lighting, to)
            && from != to
            && slot.apply(&target).is_ok()
        {
            fading.push((slot, from, to));
        }
    }
    let start = Instant::now();
    while !fading.is_empty() && start.elapsed() < FADE {
        let share = start.elapsed().as_secs_f32() / FADE.as_secs_f32();
        fading.retain_mut(|(slot, from, to)| {
            let color = blend(*from, *to, share);
            slot.dev
                .set_lighting(Effect::Static, color, &slot.keys)
                .is_ok()
        });
        std::thread::sleep(FADE_STEP);
    }
}

/// `share` goes from 0 for `from` to 1 for `to`.
fn blend(from: [u8; 3], to: [u8; 3], share: f32) -> [u8; 3] {
    std::array::from_fn(|i| {
        let (from, to) = (f32::from(from[i]), f32::from(to[i]));
        (from + (to - from) * share).round() as u8
    })
}

fn is_permission_denied(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<std::io::Error>()
        .is_some_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied)
}

/// "G915 TKL LIGHTSPEED Wireless RGB Mechanical Gaming Keyboard" -> "G915 TKL"
fn short_name(name: &str) -> String {
    const FILLER: [&str; 12] = [
        "Logitech",
        "LIGHTSPEED",
        "Wireless",
        "RGB",
        "Mechanical",
        "Gaming",
        "Keyboard",
        "Mouse",
        "Headset",
        "Tunable",
        "FPS",
        "w/",
    ];
    let is_filler = |word: &str| FILLER.iter().any(|f| f.eq_ignore_ascii_case(word));
    let short: Vec<&str> = name
        .split_whitespace()
        .filter(|word| !is_filler(word))
        .collect();
    if short.is_empty() {
        name.into()
    } else {
        short.join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hidpp::Effect;
    use crate::hidpp::fake::{full_headset, full_mouse};
    use std::sync::atomic::Ordering::Relaxed;

    const RED: Lighting = (Effect::Static, [255, 0, 0]);

    fn wants(values: &[(Setting, u16)]) -> Target {
        Target {
            values: values.iter().copied().collect(),
            ..Target::default()
        }
    }

    #[test]
    fn changes_are_sent_once_and_put_back() {
        let (dev, remote) = full_mouse().open();
        let mut slot = Slot::new(dev, Original::default());
        assert!(slot.online);
        let mut target = wants(&[(Setting::Dpi, 800)]);
        target.lighting = Some(RED);
        for _ in 0..3 {
            slot.apply(&target).unwrap();
        }
        assert_eq!(slot.dev.get(Setting::Dpi).unwrap(), 800);
        assert_eq!(remote.count(0x2201, 3), 1);
        assert_eq!(remote.count(0x8070, 3), 1);

        slot.restore();
        assert_eq!(slot.dev.get(Setting::Dpi).unwrap(), 400);
        assert_eq!(slot.lighting, None);
        let writes = remote.count(0x2201, 3);
        slot.restore(); // nothing left to do
        assert_eq!(remote.count(0x2201, 3), writes);
    }

    #[test]
    fn plain_colors_fade_into_each_other() {
        let (dev, remote) = full_mouse().open();
        let mut slots = [Slot::new(dev, Original::default())];
        let mut target = Target {
            lighting: Some(RED),
            ..wants(&[(Setting::Dpi, 800)])
        };
        fade(&mut slots, |_| target.clone()); // from nothing, so there's no fade
        assert_eq!(remote.count(0x8070, 3), 0);

        slots[0].apply(&target).unwrap();
        target.lighting = Some((Effect::Static, [0, 0, 255]));
        target.values.insert(Setting::Dpi, 400);
        fade(&mut slots, |_| target.clone());
        slots[0].apply(&target).unwrap();
        let calls = remote.calls.lock().unwrap();
        let sent = |feature: u16| calls.iter().filter(move |c| (c.0, c.1) == (feature, 3));
        let reds: Vec<u8> = sent(0x8070).map(|c| c.2[2]).collect();
        assert!(
            reds.len() > 5 && reds.is_sorted_by(|a, b| a >= b),
            "{reds:?}"
        );
        assert_eq!(sent(0x8070).next_back().unwrap().2[2..5], [0, 0, 255]);
        // The new speed doesn't wait for the lights.
        let speed = calls.iter().rposition(|c| (c.0, c.1) == (0x2201, 3));
        let first_blend = calls.iter().rposition(|c| c.0 == 0x8070 && c.2[2] > 200);
        assert!(speed < first_blend);
    }

    #[test]
    fn everything_is_sent_again_after_sleeping() {
        let (dev, remote) = full_mouse().open();
        let mut slot = Slot::new(dev, Original::default());
        let mut target = wants(&[(Setting::Dpi, 800)]);
        target.lighting = Some(RED);
        slot.apply(&target).unwrap();
        remote.awake.store(false, Relaxed);
        slot.refresh();
        assert!(!slot.online);
        remote.awake.store(true, Relaxed);
        slot.refresh();
        assert!(slot.online);
        slot.apply(&target).unwrap();
        assert_eq!(remote.count(0x2201, 3), 2);
        assert_eq!(remote.count(0x8070, 3), 2);
        slot.restore();
        assert_eq!(slot.dev.get(Setting::Dpi).unwrap(), 400);
    }

    #[test]
    fn time_asleep_only_grows_during_sleep() {
        let before = time_asleep();
        std::thread::sleep(Duration::from_millis(20));
        assert!(time_asleep().abs_diff(before) < Duration::from_millis(15));
    }

    #[test]
    fn a_sleeping_device_is_put_back_when_it_wakes() {
        let (dev, remote) = full_mouse().open();
        let mut slot = Slot::new(dev, Original::default());
        slot.apply(&wants(&[(Setting::Dpi, 800)])).unwrap();
        remote.awake.store(false, Relaxed);
        assert!(slot.apply(&Target::default()).is_err());
        assert!(!slot.dev.answering);
        let waking = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            remote.awake.store(true, Relaxed);
        });
        slot.restore();
        waking.join().unwrap();
        assert_eq!(slot.dev.get(Setting::Dpi).unwrap(), 400);
    }

    #[test]
    fn changes_from_a_crashed_run_are_put_back() {
        let (dev, _) = full_headset().open();
        let original = Original {
            values: [(Setting::Sidetone, 45)].into(),
            equalizer: Some(vec![1; 5]),
            ..Original::default()
        };
        let mut slot = Slot::new(dev, original.clone());
        // The profile wanting something else must not lose the original.
        slot.apply(&wants(&[(Setting::Sidetone, 90)])).unwrap();
        assert_eq!(slot.original().values, original.values);
        assert_eq!(slot.dev.equalizer(5).unwrap(), [1; 5]);
        slot.restore();
        assert_eq!(slot.dev.get(Setting::Sidetone).unwrap(), 45);
        assert_eq!(slot.original(), Original::default());
    }

    #[test]
    fn lighting_from_another_app_comes_back() {
        const PURPLE: [u8; 12] = [0, 1, 0x8B, 0x2C, 0xF6, 2, 0, 0, 0, 0, 0, 0];
        let other_app = || {
            let mut fake = full_mouse();
            fake.replies.push((0x8070, 7, vec![], vec![1]));
            fake.replies.push((0x8070, 14, vec![0], PURPLE.to_vec()));
            fake.open()
        };
        let lit = Target {
            lighting: Some(RED),
            ..Target::default()
        };
        let (dev, _) = other_app();
        let mut slot = Slot::new(dev, Original::default());
        slot.apply(&lit).unwrap();
        let original = slot.original();
        assert_eq!(original.lighting, Some(vec![PURPLE.to_vec()]));

        // Even when the run that changed it never got to put it back.
        let (dev, remote) = other_app();
        let mut slot = Slot::new(dev, original);
        slot.restore();
        assert_eq!(slot.original(), Original::default());
        let calls = remote.calls.lock().unwrap();
        assert_eq!(calls.last().unwrap().2[..12], PURPLE);
    }

    /// Without any devices, and not looking for real ones.
    fn engine(events: Sender<Msg>, inbox: Receiver<Msg>) -> Engine {
        Engine {
            config: Config::default(),
            save_error: None,
            inbox,
            events,
            slots: vec![],
            closed: HashMap::new(),
            processes: vec![],
            next_tick: Instant::now() + TICK, // so it finds no real devices
            next_battery: Instant::now() + BATTERY_EVERY,
            time_asleep: time_asleep(),
            battery_watch: battery::Watch::default(),
            originals: Originals::new(),
            active: 0,
            playing: None,
            mic_watch: channel().0,
            mic_muted: false,
            mic_error: None,
        }
    }

    #[test]
    fn lighting_is_put_back_after_another_app_changes_it() {
        let (dev, remote) = full_mouse().open();
        let mut slot = Slot::new(dev, Original::default());
        let blue = Some((Effect::Static, [0, 0, 255]));
        let sent = || remote.count(0x8070, 3); // sets a light
        let apply = |slot: &mut Slot| slot.apply_lighting(blue, &KeyColors::new()).unwrap();
        apply(&mut slot);
        let each = sent();
        assert!(each > 0);

        let start = Instant::now();
        slot.repainted = Some(start);
        slot.win_back_lighting(start + QUIET / 2); // it may not be done yet
        apply(&mut slot);
        assert_eq!(sent(), each);
        slot.win_back_lighting(start + QUIET);
        apply(&mut slot);
        assert_eq!(sent(), each * 2);

        // An app that never gives in gets its way, until it's been quiet for a while.
        let mut now = start + QUIET;
        for _ in 0..10 {
            slot.repainted = Some(now);
            now += QUIET;
            slot.win_back_lighting(now);
            apply(&mut slot);
        }
        assert_eq!(sent(), each * (1 + MAX_COMEBACKS as usize));
        slot.repainted = Some(now + PEACE);
        slot.win_back_lighting(now + PEACE + QUIET);
        apply(&mut slot);
        assert_eq!(sent(), each * (2 + MAX_COMEBACKS as usize));
    }

    #[test]
    fn the_keyboard_can_show_a_muted_mic_or_a_low_battery() {
        let (events, inbox) = channel();
        let mut engine = engine(events, inbox);
        let (mut keyboard, _) = full_mouse().open();
        keyboard.kind = Kind::Keyboard;
        let (mouse, _) = full_mouse().open();
        for dev in [keyboard, mouse] {
            engine.slots.push(Slot::new(dev, Original::default()));
        }
        let low = Battery {
            percent: 5,
            charging: false,
        };
        engine.battery_watch.is_news("FAKE MOUSE", low);
        engine.mic_muted = true;
        assert_eq!(engine.apply_profile().signal, None); // nobody asked for it

        engine.config.battery_light = true;
        engine.config.mic_light = true;
        assert!(engine.apply_profile().signal.unwrap().contains("mic"));
        assert_eq!(engine.slots[0].lighting, Some(RED));
        assert_eq!(engine.slots[1].lighting, None); // only keyboards
        engine.mic_muted = false;
        assert!(engine.apply_profile().signal.unwrap().contains("battery"));
        assert_eq!(engine.slots[0].lighting.unwrap().0, Effect::Breathe);
        engine.config.battery_light = false;
        assert_eq!(engine.apply_profile().signal, None);
        assert_eq!(engine.slots[0].lighting, None);
    }

    #[test]
    fn the_first_look_is_always_reported() {
        // Without this the window keeps saying it's looking when there's nothing.
        let (events, inbox) = channel();
        let engine = engine(events.clone(), inbox);
        let (reports, seen) = channel();
        events.send(Msg::Changed("/fake".into())).unwrap(); // wakes it up
        let running = std::thread::spawn(move || engine.run(move |s| drop(reports.send(s))));
        assert!(seen.recv_timeout(Duration::from_secs(5)).is_ok());
        events.send(Msg::Quit).unwrap();
        running.join().unwrap();
    }

    #[test]
    fn long_names_are_shortened() {
        for (name, short) in [
            ("G502 HERO Gaming Mouse", "G502 HERO"),
            ("G915 WIRELESS RGB MECHANICAL GAMING KEYBOARD", "G915"),
            ("Tunable RGB Gaming Mouse G502", "G502"),
            ("G903 LIGHTSPEED Wireless Gaming Mouse w/ HERO", "G903 HERO"),
            ("G Pro Wireless Gaming Mouse", "G Pro"),
            ("G502 X PLUS", "G502 X PLUS"),
            ("Wireless Mouse", "Wireless Mouse"),
        ] {
            assert_eq!(short_name(name), short);
        }
    }

    #[test]
    fn junk_replies_do_not_crash() {
        let try_seed = |seed| {
            let mut fake = full_mouse();
            fake.junk = Some(seed);
            let Ok(dev) = fake.try_open().0 else {
                return;
            };
            let mut slot = Slot::new(dev, Original::default());
            let mut target = wants(&Setting::ALL.map(|s| (s, 1000)));
            target.lighting = Some(RED);
            target.equalizer = Some(vec![5; 10]);
            let _ = slot.apply(&target);
            slot.info();
            slot.restore();
        };
        std::thread::scope(|scope| {
            // A few at a time, or they'd slow the other tests down until they fail.
            for first in 0..4 {
                scope.spawn(move || (first..100).step_by(4).for_each(try_seed));
            }
        });
    }

    #[test]
    fn a_refused_setting_does_not_stop_the_rest() {
        let mut fake = full_mouse();
        fake.memory.clear();
        let (dev, remote) = fake.open();
        let mut slot = Slot::new(dev, Original::default());
        let mut target = wants(&[(Setting::Dpi, 800)]);
        target.lighting = Some(RED);
        assert!(slot.apply(&target).is_err());
        assert!(slot.dev.answering);
        assert_eq!(remote.count(0x8070, 3), 1);
    }

    #[test]
    fn headset_sound_is_put_back() {
        let (dev, _) = full_headset().open();
        let mut slot = Slot::new(dev, Original::default());
        let mut target = wants(&[(Setting::Sidetone, 80), (Setting::AutoOff, 30)]);
        target.equalizer = Some(vec![127, 2, 0, -1, -128]);
        slot.apply(&target).unwrap();
        assert_eq!(slot.dev.get(Setting::Sidetone).unwrap(), 80);
        assert_eq!(slot.dev.equalizer(5).unwrap(), [12, 2, 0, -1, -12]);
        slot.restore();
        assert_eq!(slot.dev.get(Setting::Sidetone).unwrap(), 20);
        assert_eq!(slot.dev.get(Setting::AutoOff).unwrap(), 10);
        assert_eq!(slot.dev.equalizer(5).unwrap(), [0; 5]);
    }
}
