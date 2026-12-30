//! Connects the window in `ui/app.slint` to the profiles and the engine.

use crate::access;
use crate::autostart;
use crate::battery;
use crate::commands;
use crate::config::{Commands, Config, DeviceSettings, Lighting, Profile, Target};
use crate::engine::{GearInfo, Msg, Snapshot};
use crate::games::{self, Game};
use crate::hidpp::{Effect, KeyColors, Kind, Setting};
use crate::keys;
use crate::lang::{self, fill, tr};
use crate::notification;
use crate::remote;
use crate::tray::{self, Tray};
use ksni::blocking::Handle;
use slint::{Color, ComponentHandle, Model, ModelRc, SharedString, VecModel, Weak};
use std::cell::{OnceCell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::mpsc::{Sender, channel};

slint::include_modules!();

/// In the order of the `Effects` global in `ui/widgets.slint`.
const EFFECTS: [Option<Effect>; 7] = [
    None,
    Some(Effect::Static),
    Some(Effect::Breathe),
    Some(Effect::Cycle),
    Some(Effect::Off),
    Some(Effect::Wave),
    Some(Effect::Ripple),
];

/// Minutes, in the order of the buttons in the window.
const AUTO_OFF: [u16; 6] = [0, 5, 10, 15, 30, 60];

/// Gain in dB for ten bands, low to high, in the order of the buttons in the window.
const EQUALIZER_PRESETS: [[i8; 10]; 4] = [
    [0; 10],                           // Flat
    [5, 4, 3, 1, 0, 0, 0, 0, 0, 0],    // Bass
    [-4, -3, -2, 0, 1, 3, 4, 4, 2, 0], // Footsteps
    [-3, -2, 0, 2, 3, 3, 2, 1, 0, -1], // Voice
];

/// Given to new profiles in turn.
const PROFILE_COLORS: [[u8; 3]; 6] = [
    [255, 45, 85],
    [26, 209, 255],
    [48, 224, 122],
    [255, 122, 26],
    [255, 214, 10],
    [47, 107, 255],
];

thread_local! {
    /// For updates that arrive from the engine; only set on the UI thread.
    static STATE: OnceCell<Rc<State>> = const { OnceCell::new() };
}

pub fn show_window(window: &Weak<App>) {
    let _ = window.upgrade_in_event_loop(|app| {
        let _ = open(&app);
    });
}

pub fn open(app: &App) -> Result<(), slint::PlatformError> {
    app.set_on_screen(true);
    app.show()
}

/// A callback for the engine that shows its snapshots in the window.
pub fn publisher(app: &App) -> impl Fn(Snapshot) + Send + 'static {
    let window = app.as_weak();
    move |snapshot| {
        let _ = window.upgrade_in_event_loop(move |app| {
            STATE.with(|state| {
                if let Some(state) = state.get() {
                    state.show(&app, snapshot);
                }
            });
        });
    }
}

/// A callback for `updates` that shows what it found.
pub fn update_teller(app: &App) -> impl Fn(anyhow::Result<Option<String>>) + Send + 'static {
    let window = app.as_weak();
    move |found| {
        let _ = window.upgrade_in_event_loop(move |app| {
            STATE.with(|state| {
                if let Some(state) = state.get() {
                    state.show_update(&app, found);
                }
            });
        });
    }
}

/// Like "Use now", for the profile at this place in the list.
pub fn use_profile(window: &Weak<App>, index: usize) {
    let _ = window.upgrade_in_event_loop(move |_| {
        STATE.with(|state| {
            if let Some(state) = state.get() {
                state.use_profile(index);
            }
        });
    });
}

/// Runs a command from another `loadout`, and waits for how it went.
pub fn handle_request(window: &Weak<App>, request: String) -> remote::Answer {
    let (tx, rx) = channel();
    let sent = window.upgrade_in_event_loop(move |app| {
        STATE.with(|state| {
            if let Some(state) = state.get() {
                let _ = tx.send(state.handle_request(&app, &request));
            }
        });
    });
    let gone = "Loadout is closing";
    sent.map_err(|_| gone)?;
    rx.recv().map_err(|_| gone)?
}

/// Asks for the password without holding up the window, then tries the devices again.
fn ask_for_access(app: &App, engine: Option<Sender<Msg>>) {
    let window = app.as_weak();
    app.set_asking(true);
    app.set_access_error("".into());
    std::thread::spawn(move || {
        let result = access::ask();
        if let (Ok(true), Some(engine)) = (&result, engine) {
            let _ = engine.send(Msg::Retry);
        }
        let error = result
            .err()
            .map(|e| fill("That didn't work: {}.", &[&format!("{e:#}")]));
        let _ = window.upgrade_in_event_loop(move |app| {
            app.set_asking(false);
            app.set_access_error(error.unwrap_or_default().into());
        });
    });
}

/// Looks for installed games without holding up the window.
fn load_library(app: &App) {
    let window = app.as_weak();
    std::thread::spawn(move || {
        let library = games::installed();
        let _ = window.upgrade_in_event_loop(move |app| {
            STATE.with(|state| {
                if let Some(state) = state.get() {
                    state.set_library(&app, library);
                }
            });
        });
    });
}

pub struct State {
    config: RefCell<Config>,
    profiles: Rc<VecModel<UiProfile>>,
    /// `None` until the first look for installed games is done.
    library: RefCell<Option<Vec<Game>>>,
    /// The last deleted profile and its place in the list.
    deleted: RefCell<Option<(usize, Profile)>>,
    /// What's typed in the game picker.
    search: RefCell<String>,
    engine: OnceCell<Sender<Msg>>,
    /// Told whether to look for new versions.
    updates: OnceCell<Sender<bool>>,
    tray: OnceCell<Handle<Tray>>,
    /// What the tray was last told.
    tray_status: RefCell<tray::Status>,
    /// The profile in use, and the game that's running.
    active: RefCell<(usize, Option<String>)>,
    gear: RefCell<Vec<GearInfo>>,
    /// The key colours and shape the keyboard is drawn with.
    drawn_keys: RefCell<Option<(KeyColors, bool)>>,
    /// Updated in place, so a band being dragged isn't replaced under the pointer.
    equalizer: Rc<VecModel<i32>>,
}

impl State {
    pub fn attach(app: &App, config: Config) -> Rc<Self> {
        let state = Rc::new(State {
            profiles: Rc::new(config.profiles.iter().map(UiProfile::from).collect()),
            config: RefCell::new(config),
            library: RefCell::default(),
            deleted: RefCell::default(),
            search: RefCell::default(),
            engine: OnceCell::new(),
            updates: OnceCell::new(),
            tray: OnceCell::new(),
            tray_status: RefCell::default(),
            active: RefCell::default(),
            gear: RefCell::default(),
            drawn_keys: RefCell::default(),
            equalizer: Rc::default(),
        });
        STATE.with(|shared| {
            let _ = shared.set(state.clone());
        });
        lang::apply_to_window();
        app.set_version(env!("CARGO_PKG_VERSION").into());
        app.set_eq_levels(state.equalizer.clone().into());
        app.set_auto_switch(state.config.borrow().auto_switch);
        app.set_battery_notices(state.config.borrow().battery_notices);
        app.set_fade(state.config.borrow().fade);
        app.set_keep_lighting(state.config.borrow().keep_lighting);
        app.set_updates(state.config.borrow().updates);
        app.set_mic_light(state.config.borrow().mic_light);
        app.set_battery_light(state.config.borrow().battery_light);
        app.set_start_on_login(autostart::is_on());
        app.set_profiles(state.profiles.clone().into());
        app.invoke_reset_name();
        connect_callbacks(app, &state);
        load_library(app);
        state.sync(app);
        state
    }

    pub fn connect_engine(&self, engine: Sender<Msg>) {
        let _ = self.engine.set(engine);
    }

    pub fn connect_updates(&self, updates: Sender<bool>) {
        let _ = updates.send(self.config.borrow().updates);
        let _ = self.updates.set(updates);
    }

    pub fn connect_tray(&self, tray: Handle<Tray>) {
        let _ = self.tray.set(tray);
    }

    fn update_tray(&self) {
        let battery = |g: &GearInfo| Some(format!("{}  {}", g.name, g.battery?));
        let (active, game) = self.active.borrow().clone();
        let status = tray::Status {
            profiles: self
                .config
                .borrow()
                .profiles
                .iter()
                .map(|p| p.name.clone())
                .collect(),
            active,
            game,
            batteries: self.gear.borrow().iter().filter_map(battery).collect(),
        };
        if let Some(tray) = self.tray.get()
            && *self.tray_status.borrow() != status
        {
            tray::show(tray, status.clone());
            self.tray_status.replace(status);
        }
    }

    /// Call before the window closes, so it opens at the same size next time.
    pub fn remember_size(&self, app: &App) {
        let window = app.window();
        if !window.is_maximized() && !window.is_fullscreen() {
            let size = window.size().to_logical(window.scale_factor());
            let size = Some((size.width, size.height));
            if self
                .config
                .replace_with(|c| Config {
                    window: size,
                    ..c.clone()
                })
                .window
                != size
            {
                self.send_config();
            }
        }
    }

    fn send_config(&self) {
        self.update_tray();
        if let Some(engine) = self.engine.get() {
            let _ = engine.send(Msg::Config(self.config.borrow().clone()));
        }
    }

    // ---- Profiles ----

    fn edit_profile(&self, app: &App, change: impl FnOnce(&mut Profile)) {
        let selected = app.get_selected() as usize;
        if let Some(profile) = self.config.borrow_mut().profiles.get_mut(selected) {
            change(profile);
            self.profiles.set_row_data(selected, (&*profile).into());
        }
        self.sync(app);
        self.send_config();
    }

    fn add_profile(&self, app: &App) {
        let count = self.config.borrow().profiles.len();
        let profile = Profile {
            name: tr("New profile").into(),
            color: PROFILE_COLORS[(count - 1) % PROFILE_COLORS.len()],
            effect: Some(Effect::Static),
            dpi: None,
            games: vec![],
            devices: BTreeMap::new(),
            commands: Commands::default(),
        };
        self.insert_profile(app, count, profile);
    }

    /// The first profile with a running game wins, so the order matters.
    fn move_profile(&self, app: &App, from: usize, to: usize) {
        let count = self.profiles.row_count();
        if from == to || !(1..count).contains(&from) || !(1..count).contains(&to) {
            return; // the desktop profile stays first
        }
        let row = self.profiles.remove(from);
        self.profiles.insert(to, row);
        {
            let mut config = self.config.borrow_mut();
            let profile = config.profiles.remove(from);
            config.profiles.insert(to, profile);
            config.manual = match config.manual {
                m if m == from => to,
                m if from < m && m <= to => m - 1,
                m if to <= m && m < from => m + 1,
                m => m,
            };
        }
        app.set_selected(to as i32);
        self.send_config();
    }

    fn duplicate_profile(&self, app: &App) {
        let selected = app.get_selected() as usize;
        let mut copy = self.config.borrow().profiles[selected].clone();
        copy.name.push_str(" copy");
        copy.games.clear(); // a game can only start one of them
        self.insert_profile(app, selected + 1, copy);
    }

    fn share_profile(&self, app: &App) {
        let config = self.config.borrow();
        let profile = &config.profiles[app.get_selected() as usize];
        app.set_shared(profile.to_text().into());
    }

    fn import_profile(&self, app: &App, text: &str) {
        match Profile::from_text(text) {
            Ok(profile) => {
                let end = self.config.borrow().profiles.len();
                let games = profile.games.clone();
                self.insert_profile(app, end, profile);
                for game in &games {
                    self.take_from_others(app, game);
                }
                self.send_config();
                app.set_importing(false);
            }
            Err(e) => app.set_import_error(fill("Sorry, {}.", &[&e]).into()),
        }
    }

    /// Adds a profile at this place in the list and picks it.
    fn insert_profile(&self, app: &App, index: usize, profile: Profile) {
        self.profiles.insert(index, (&profile).into());
        {
            let mut config = self.config.borrow_mut();
            config.profiles.insert(index, profile);
            if config.manual >= index {
                config.manual += 1;
            }
        }
        app.set_selected(index as i32);
        self.send_config();
    }

    fn undo_delete(&self, app: &App) {
        if let Some((index, profile)) = self.deleted.take() {
            let end = self.config.borrow().profiles.len();
            self.insert_profile(app, index.min(end), profile);
        }
        app.set_deleted("".into());
    }

    fn delete_profile(&self, app: &App) {
        let selected = app.get_selected() as usize;
        if selected == 0 {
            return; // the desktop profile always exists
        }
        app.set_selected(selected as i32 - 1);
        self.profiles.remove(selected);
        {
            let mut config = self.config.borrow_mut();
            let profile = config.profiles.remove(selected);
            let name = Some(profile.name.as_str()).filter(|n| !n.trim().is_empty());
            app.set_deleted(name.unwrap_or(tr("a profile without a name")).into());
            self.deleted.replace(Some((selected, profile)));
            if config.manual == selected {
                config.manual = 0;
            } else if config.manual > selected {
                config.manual -= 1;
            }
        }
        self.send_config();
    }

    fn handle_request(&self, app: &App, request: &str) -> remote::Answer {
        match request.split_once(' ').unwrap_or((request, "")) {
            ("show", _) => {
                open(app).map_err(|e| e.to_string())?;
                Ok("Loadout is open".into())
            }
            ("profiles", _) => {
                let active = app.get_active() as usize;
                let config = self.config.borrow();
                let lines = config.profiles.iter().enumerate().map(|(i, p)| {
                    let mark = if i == active { '*' } else { ' ' };
                    format!("{mark} {}", p.name)
                });
                Ok(lines.collect::<Vec<_>>().join("\n"))
            }
            ("use", name) => {
                let wanted = name.trim().to_lowercase();
                let names = self
                    .config
                    .borrow()
                    .profiles
                    .iter()
                    .map(|p| p.name.trim().to_lowercase())
                    .collect::<Vec<_>>();
                let index = names.iter().position(|n| *n == wanted);
                self.use_by_command(index.ok_or(format!("there is no profile called \"{name}\""))?)
            }
            ("next", _) => {
                let config = self.config.borrow();
                let index = (config.manual + 1) % config.profiles.len();
                drop(config);
                self.use_by_command(index)
            }
            _ => Err("this Loadout doesn't know that command. Try restarting it".into()),
        }
    }

    fn use_now(&self, app: &App) {
        self.use_profile(app.get_selected() as usize);
    }

    fn use_by_command(&self, index: usize) -> remote::Answer {
        self.use_profile(index);
        let name = &self.config.borrow().profiles[index].name;
        // A running game decides, so this only counts afterwards.
        Ok(match &self.active.borrow().1 {
            Some(game) => format!("Using {name} once {game} closes"),
            None => format!("Using {name}"),
        })
    }

    fn use_profile(&self, index: usize) {
        self.config.borrow_mut().manual = index;
        self.send_config();
    }

    fn set_auto(&self, on: bool) {
        self.config.borrow_mut().auto_switch = on;
        self.send_config();
    }

    fn set_keep_lighting(&self, on: bool) {
        self.config.borrow_mut().keep_lighting = on;
        self.send_config();
    }

    fn set_fade(&self, on: bool) {
        self.config.borrow_mut().fade = on;
        self.send_config();
    }

    fn set_mic_light(&self, on: bool) {
        self.config.borrow_mut().mic_light = on;
        self.send_config();
    }

    fn set_battery_light(&self, on: bool) {
        self.config.borrow_mut().battery_light = on;
        self.send_config();
    }

    fn set_updates(&self, app: &App, on: bool) {
        self.config.borrow_mut().updates = on;
        self.send_config();
        app.set_update_error("".into());
        app.set_new_version("".into());
        if let Some(updates) = self.updates.get() {
            let _ = updates.send(on);
        }
    }

    fn show_update(&self, app: &App, found: anyhow::Result<Option<String>>) {
        if !self.config.borrow().updates {
            return; // turned off in the meantime
        }
        let problem = found
            .as_ref()
            .err()
            .map(|e| fill("Couldn't look: {}.", &[&format!("{e:#}")]));
        app.set_update_error(problem.unwrap_or_default().into());
        let Ok(Some(version)) = found else {
            return;
        };
        app.set_new_version(version.as_str().into());
        if self.config.borrow().known_version != version {
            self.config.borrow_mut().known_version = version.clone();
            self.send_config();
            std::thread::spawn(move || {
                let title = fill("Loadout {} is out", &[&version]);
                notification::show(&title, tr("Open Settings in Loadout to get it."), "loadout");
            });
        }
    }

    fn copy_report(&self, app: &App) {
        let window = app.as_weak();
        let show = Box::new(move |text: String| {
            let _ = window.upgrade_in_event_loop(move |app| {
                app.set_report(text.into());
                app.invoke_copy_report_text();
            });
        });
        if let Some(engine) = self.engine.get() {
            let _ = engine.send(Msg::Describe(show));
        }
    }

    fn set_battery_notices(&self, on: bool) {
        self.config.borrow_mut().battery_notices = on;
        self.send_config();
    }

    // ---- Games ----

    fn open_library(&self, app: &App) {
        self.search_library(app, "");
        load_library(app); // something may have been installed since
    }

    fn search_library(&self, app: &App, text: &str) {
        let text = text.to_lowercase();
        let library = self.library.borrow();
        let matches = |game: &&Game| game.name.to_lowercase().contains(&text);
        let open = match text.chars().count() {
            0..3 => vec![], // would match all kinds of system programs
            _ => games::running_programs(&text),
        };
        let found = names(library.iter().flatten().filter(matches).chain(&open));
        app.set_library(found);
        app.set_library_loading(library.is_none());
        self.search.replace(text);
    }

    fn set_library(&self, app: &App, library: Vec<Game>) {
        if self.library.borrow().as_ref() != Some(&library) {
            self.library.replace(Some(library));
            let text = self.search.borrow().clone();
            self.search_library(app, &text);
        }
    }

    fn add_game(&self, app: &App, name: &str) {
        let library = self.library.borrow();
        let installed = library.iter().flatten().find(|g| g.name == name);
        let game = installed
            .cloned()
            .unwrap_or_else(|| Game::from_program(name.trim()));
        self.take_from_others(app, &game);
        self.edit_profile(app, |p| {
            if p.name == tr("New profile") && p.games.is_empty() {
                p.name = game.name.clone();
            }
            if !p.games.contains(&game) {
                p.games.push(game);
            }
        });
        app.invoke_reset_name();
    }

    /// A game can only start one profile, so adding it here takes it from the others.
    fn take_from_others(&self, app: &App, game: &Game) {
        let selected = app.get_selected() as usize;
        let mut config = self.config.borrow_mut();
        for (i, profile) in config.profiles.iter_mut().enumerate() {
            if i != selected && profile.games.contains(game) {
                profile.games.retain(|g| g != game);
                self.profiles.set_row_data(i, (&*profile).into());
                let news = fill("Moved {0} here from {1}", &[&game.name, &profile.name]);
                app.set_news(news.into());
            }
        }
    }

    // ---- Devices ----

    /// The device picked on the desk, or `None` for all gear.
    fn picked_device(&self, app: &App) -> Option<GearInfo> {
        let index = usize::try_from(app.get_device()).ok()?;
        self.gear.borrow().get(index).cloned()
    }

    fn edit_device(&self, app: &App, change: impl FnOnce(&mut DeviceSettings, &GearInfo)) {
        let Some(gear) = self.picked_device(app) else {
            return;
        };
        self.edit_profile(app, |p| {
            let settings = p.devices.entry(gear.full_name.clone()).or_default();
            change(settings, &gear);
            if *settings == DeviceSettings::default() {
                p.devices.remove(&gear.full_name);
            }
        });
    }

    /// Picks the first device of a kind, or goes back to all gear if it was picked already.
    fn toggle_kind(&self, app: &App, kind: GearKind) {
        let found = self
            .gear
            .borrow()
            .iter()
            .position(|g| GearKind::from(g.kind) == kind);
        let index = to_index(found);
        let already_picked = index == app.get_device();
        app.set_device(if already_picked { -1 } else { index });
    }

    fn set_color(&self, app: &App, color: Color) {
        let color = [color.red(), color.green(), color.blue()];
        if app.get_device() < 0 {
            self.edit_profile(app, |p| p.color = color);
        } else {
            self.edit_device(app, |d, _| {
                if let Some((_, own)) = &mut d.lighting {
                    *own = color;
                }
            });
        }
    }

    fn set_effect(&self, app: &App, index: i32) {
        let effect = EFFECTS[index as usize];
        if app.get_device() < 0 {
            self.edit_profile(app, |p| p.effect = effect);
        } else {
            let shared = self.config.borrow().profiles[app.get_selected() as usize].color;
            self.edit_device(app, |d, _| {
                // Keep the device's own colour if it had one.
                let color = d.lighting.map_or(shared, |(_, own)| own);
                d.lighting = effect.map(|e| (e, color));
            });
        }
    }

    /// Gives these keys the colour that's picked, or takes it away if they all have it.
    fn paint_keys(&self, app: &App, lights: &[u8]) {
        let brush = app.get_brush();
        let brush = [brush.red(), brush.green(), brush.blue()];
        self.edit_device(app, |d, _| {
            if lights.iter().all(|light| d.keys.get(light) == Some(&brush)) {
                d.keys.retain(|light, _| !lights.contains(light));
            } else {
                d.keys.extend(lights.iter().map(|light| (*light, brush)));
            }
        });
    }

    fn set_value(&self, app: &App, setting: DeviceSetting, value: i32) {
        let setting = Setting::from(setting);
        self.edit_device(app, |d, _| {
            d.values.insert(setting, value as u16);
        });
    }

    fn reset_value(&self, app: &App, setting: DeviceSetting) {
        self.edit_device(app, |d, _| {
            d.values.remove(&setting.into());
        });
    }

    fn set_band(&self, app: &App, band: i32, level: i32) {
        let mut levels: Vec<i8> = self.equalizer.iter().map(|l| l as i8).collect();
        levels[band as usize] = level as i8;
        self.edit_device(app, |d, _| d.equalizer = Some(levels));
    }

    fn set_preset(&self, app: &App, preset: i32) {
        self.edit_device(app, |d, gear| {
            if let Some((info, _)) = &gear.equalizer {
                let preset = EQUALIZER_PRESETS[preset as usize];
                d.equalizer = Some(preset.map(|l| l.clamp(info.min, info.max)).to_vec());
            }
        });
    }

    // ---- Drawing ----

    fn show(&self, app: &App, snapshot: Snapshot) {
        let picked = self.picked_device(app).map(|g| g.full_name);
        let index = picked.and_then(|name| snapshot.gear.iter().position(|g| g.full_name == name));
        app.set_gear(model(snapshot.gear.iter().map(Gear::from)));
        *self.gear.borrow_mut() = snapshot.gear;
        app.set_device(to_index(index));
        app.set_active(snapshot.active as i32);
        app.set_playing(snapshot.game.as_deref().unwrap_or_default().into());
        self.active.replace((snapshot.active, snapshot.game));
        app.set_signal(snapshot.signal.unwrap_or_default().into());
        app.set_notice(snapshot.notice.unwrap_or_default().into());
        app.set_locked(snapshot.locked);
        app.set_looked(true);
        self.sync(app);
        self.update_tray();
    }

    /// Redraws everything that depends on the picked profile and device.
    fn sync(&self, app: &App) {
        let config = self.config.borrow();
        let gear = self.gear.borrow();
        let selected = (app.get_selected() as usize).min(config.profiles.len() - 1);

        let look = |kind: Kind| {
            let device = gear.iter().find(|g| g.kind == kind);
            let name = device.map_or("", |g| &g.full_name);
            config.target(selected, name).lighting.into()
        };
        app.set_all_look(config.target(selected, "").lighting.into());
        app.set_keyboard_look(look(Kind::Keyboard));
        app.set_mouse_look(look(Kind::Mouse));
        self.draw_keys(app, &gear, |name| config.target(selected, name).keys);

        let mouse = gear.iter().find(|g| g.dpi_max.is_some());
        if let Some(max) = mouse.and_then(|m| m.dpi_max) {
            app.set_dpi_max(max.into());
        }
        let live_dpi = mouse
            .filter(|m| m.online)
            .and_then(|m| m.value(Setting::Dpi));
        app.set_live_dpi(live_dpi.unwrap_or(0).into());

        let index = usize::try_from(app.get_device()).ok();
        if let Some(device) = index.and_then(|i| gear.get(i)) {
            let own = config.profiles[selected].devices.get(&device.full_name);
            let own = own.cloned().unwrap_or_default();
            let target = config.target(selected, &device.full_name);
            let is_active = selected as i32 == app.get_active();
            app.set_view(device_view(device, &own, &target, is_active));
            self.sync_equalizer(app, device, target.equalizer);
        }
    }

    fn draw_keys(&self, app: &App, gear: &[GearInfo], colors: impl Fn(&str) -> KeyColors) {
        let keyboard = gear.iter().find(|g| g.kind == Kind::Keyboard);
        let keys = keyboard.map_or_else(KeyColors::new, |k| colors(&k.full_name));
        let iso = keyboard.is_some_and(|k| k.iso);
        let new = Some((keys, iso));
        if *self.drawn_keys.borrow() == new {
            return;
        }
        if let Some((keys, iso)) = &new {
            let color = |light| keys.get(&light).map_or(Color::default(), |c| to_color(*c));
            app.set_key_colors(model((0..=u8::MAX).map(color)));
            if self.drawn_keys.borrow().as_ref().map(|d| d.1) != Some(*iso) {
                let row = |row: Vec<keys::Cap>| model(row.iter().map(KeyCap::from));
                app.set_key_rows(model(keys::rows(*iso).into_iter().map(row)));
            }
        }
        self.drawn_keys.replace(new);
    }

    fn sync_equalizer(&self, app: &App, device: &GearInfo, planned: Option<Vec<i8>>) {
        let Some((info, now)) = &device.equalizer else {
            self.equalizer.clear();
            app.set_eq_bands(ModelRc::default());
            return;
        };
        app.set_eq_min(info.min.into());
        app.set_eq_max(info.max.into());
        let planned = planned.filter(|levels| levels.len() == now.len());
        let levels = planned
            .as_ref()
            .unwrap_or(now)
            .iter()
            .map(|l| i32::from(*l));
        if self.equalizer.row_count() == now.len() {
            for (band, level) in levels.enumerate() {
                if self.equalizer.row_data(band) != Some(level) {
                    self.equalizer.set_row_data(band, level);
                }
            }
        } else {
            self.equalizer.set_vec(levels.collect::<Vec<_>>());
            app.set_eq_bands(model(info.bands_hz.iter().map(|hz| band_label(*hz))));
        }
    }
}

fn connect_callbacks(app: &App, state: &Rc<State>) {
    /// `on!(on_x, |app, state, args| ...)` with the window and state filled in.
    macro_rules! on {
        ($callback:ident, |$app:ident, $state:ident $(, $arg:ident)*| $body:expr) => {{
            let (window, $state) = (app.as_weak(), state.clone());
            app.$callback(move |$($arg),*| {
                if let Some($app) = window.upgrade() {
                    let $app = &$app;
                    $body;
                }
            });
        }};
    }

    on!(on_view_changed, |app, state| state.sync(app));

    on!(on_add_profile, |app, state| state.add_profile(app));
    on!(on_move_profile, |app, state, from, to| {
        state.move_profile(app, from as usize, to as usize);
    });
    on!(on_duplicate_profile, |app, state| state
        .duplicate_profile(app));
    on!(on_share_profile, |app, state| state.share_profile(app));
    on!(on_import_profile, |app, state, text| state
        .import_profile(app, &text));
    on!(on_undo_delete, |app, state| state.undo_delete(app));
    on!(on_delete_profile, |app, state| state.delete_profile(app));
    on!(on_use_now, |app, state| state.use_now(app));
    on!(on_set_auto, |_app, state, on| state.set_auto(on));
    on!(on_set_battery_notices, |_app, state, on| {
        state.set_battery_notices(on);
    });
    on!(on_set_keep_lighting, |_app, state, on| {
        state.set_keep_lighting(on);
    });
    on!(on_set_fade, |_app, state, on| state.set_fade(on));
    on!(on_set_mic_light, |_app, state, on| state.set_mic_light(on));
    on!(on_set_battery_light, |_app, state, on| state
        .set_battery_light(on));
    on!(on_set_updates, |app, state, on| state.set_updates(app, on));
    on!(on_make_report, |app, state| state.copy_report(app));
    on!(on_ask_for_access, |app, state| {
        ask_for_access(app, state.engine.get().cloned());
    });
    on!(on_set_start_on_login, |app, _state, on| {
        if let Err(e) = autostart::set(on) {
            app.set_news(
                fill(
                    "Couldn't change starting when you log in: {}",
                    &[&format!("{e:#}")],
                )
                .into(),
            );
        }
        app.set_start_on_login(autostart::is_on());
    });
    on!(on_rename, |app, state, name| {
        state.edit_profile(app, |p| p.name = name.into());
    });
    on!(on_set_dpi, |app, state, dpi| {
        state.edit_profile(app, |p| p.dpi = Some(dpi as u16));
    });
    on!(on_reset_dpi, |app, state| {
        state.edit_profile(app, |p| p.dpi = None);
    });

    on!(on_open_library, |app, state| state.open_library(app));
    on!(on_search_library, |app, state, text| {
        state.search_library(app, &text);
    });
    on!(on_add_game, |app, state, name| state.add_game(app, &name));
    on!(on_remove_game, |app, state, index| {
        state.edit_profile(app, |p| {
            p.games.remove(index as usize);
        });
    });

    on!(on_set_commands, |app, state, start, end| {
        state.edit_profile(app, |p| {
            p.commands = Commands {
                start: start.trim().into(),
                end: end.trim().into(),
            };
        });
    });
    app.on_try_command(|command| commands::run(&command, ""));

    on!(on_toggle_kind, |app, state, kind| {
        state.toggle_kind(app, kind);
    });
    let codes = app.global::<ColorCodes>();
    codes.on_write(|color| {
        let (r, g, b) = (color.red(), color.green(), color.blue());
        slint::format!("#{r:02X}{g:02X}{b:02X}")
    });
    codes.on_is_valid(|text| parse_color(&text).is_some());
    codes.on_read(|text| to_color(parse_color(&text).unwrap_or_default()));
    on!(on_set_color, |app, state, color| {
        state.set_color(app, color);
    });
    on!(on_set_effect, |app, state, effect| {
        state.set_effect(app, effect);
    });
    on!(on_paint_key, |app, state, light| {
        state.paint_keys(app, &[light as u8]);
    });
    on!(on_paint_group, |app, state, group| {
        state.paint_keys(app, keys::GROUPS[group as usize]);
    });
    on!(on_clear_keys, |app, state| {
        state.edit_device(app, |d, _| d.keys.clear());
    });
    on!(on_set_value, |app, state, setting, value| {
        state.set_value(app, setting, value);
    });
    on!(on_reset_value, |app, state, setting| {
        state.reset_value(app, setting);
    });
    on!(on_set_auto_off, |app, state, choice| {
        let minutes = AUTO_OFF[choice as usize].into();
        state.set_value(app, DeviceSetting::AutoOff, minutes);
    });
    on!(on_set_band, |app, state, band, level| {
        state.set_band(app, band, level);
    });
    on!(on_set_preset, |app, state, preset| {
        state.set_preset(app, preset);
    });
    on!(on_reset_equalizer, |app, state| {
        state.edit_device(app, |d, _| d.equalizer = None);
    });
}

fn device_view(
    device: &GearInfo,
    own: &DeviceSettings,
    target: &Target,
    is_active: bool,
) -> DeviceView {
    let has = |setting| device.values.contains_key(&setting);
    let is_set = |setting| own.values.contains_key(&setting);
    let shown = |setting| {
        let now = device.value(setting);
        let planned = target.values.get(&setting).copied();
        let value = match setting {
            // The keyboard's own brightness key can move it away from the profile.
            Setting::Brightness if is_active => now,
            _ => planned.or(now),
        };
        value.unwrap_or(0)
    };
    let auto_off = AUTO_OFF
        .iter()
        .position(|minutes| *minutes == shown(Setting::AutoOff));
    let polling = device.polling_hz.map(|hz| format!("{hz} Hz"));

    DeviceView {
        kind: device.kind.into(),
        online: device.online,
        has_lighting: device.has_lighting,
        has_patterns: device.has_patterns,
        has_key_lights: device.has_key_lights,
        plain: matches!(target.lighting, Some((Effect::Static, _))),
        own_keys: own.keys.len() as i32,
        look: own.lighting.into(),
        has_brightness: has(Setting::Brightness),
        brightness: shown(Setting::Brightness).into(),
        brightness_max: device.brightness_max.into(),
        brightness_set: is_set(Setting::Brightness),
        has_sidetone: has(Setting::Sidetone),
        sidetone: shown(Setting::Sidetone).into(),
        sidetone_set: is_set(Setting::Sidetone),
        has_auto_off: has(Setting::AutoOff),
        auto_off: to_index(auto_off),
        auto_off_set: is_set(Setting::AutoOff),
        equalizer_set: own.equalizer.is_some(),
        firmware: device.firmware.as_deref().unwrap_or_default().into(),
        battery: text(device.battery),
        polling: text(polling),
    }
}

// ---- Conversions ----

impl From<&Profile> for UiProfile {
    fn from(profile: &Profile) -> Self {
        UiProfile {
            name: profile.name.as_str().into(),
            color: to_color(profile.color),
            effect: to_effect_index(profile.effect),
            dpi: profile.dpi.unwrap_or(0).into(),
            games: names(profile.games.iter()),
            on_start: profile.commands.start.as_str().into(),
            on_end: profile.commands.end.as_str().into(),
        }
    }
}

impl From<&keys::Cap> for KeyCap {
    fn from(cap: &keys::Cap) -> Self {
        KeyCap {
            light: cap.light.into(),
            label: cap.label.into(),
            width: cap.width,
        }
    }
}

impl From<&GearInfo> for Gear {
    fn from(gear: &GearInfo) -> Self {
        let battery = gear.battery.map(|b| b.to_string());
        let dpi = gear.value(Setting::Dpi).map(|dpi| format!("{dpi} DPI"));
        let status = match (battery, dpi) {
            _ if !gear.online => tr("Off or asleep").into(),
            (Some(battery), Some(dpi)) => format!("{battery}, {dpi}"),
            (battery, dpi) => battery.or(dpi).unwrap_or_default(),
        };
        Gear {
            name: gear.name.as_str().into(),
            status: status.into(),
            low_battery: gear.battery.is_some_and(|b| b.percent <= battery::LOW),
            online: gear.online,
        }
    }
}

impl From<Option<Lighting>> for Look {
    fn from(lighting: Option<Lighting>) -> Self {
        Look {
            color: to_color(lighting.map_or([0; 3], |(_, color)| color)),
            effect: to_effect_index(lighting.map(|(effect, _)| effect)),
        }
    }
}

impl From<Kind> for GearKind {
    fn from(kind: Kind) -> Self {
        match kind {
            Kind::Keyboard => GearKind::Keyboard,
            Kind::Mouse => GearKind::Mouse,
            Kind::Headset => GearKind::Headset,
            Kind::Other => GearKind::Other,
        }
    }
}

impl From<DeviceSetting> for Setting {
    fn from(setting: DeviceSetting) -> Self {
        match setting {
            DeviceSetting::Brightness => Setting::Brightness,
            DeviceSetting::Sidetone => Setting::Sidetone,
            DeviceSetting::AutoOff => Setting::AutoOff,
        }
    }
}

fn to_color([r, g, b]: [u8; 3]) -> Color {
    Color::from_rgb_u8(r, g, b)
}

/// Reads "#FF7A1A", with or without the #, or the short form "#F71".
fn parse_color(text: &str) -> Option<[u8; 3]> {
    let text = text.trim();
    let digits = text.strip_prefix('#').unwrap_or(text);
    let digits: Vec<u8> = digits
        .chars()
        .map(|c| c.to_digit(16).map(|d| d as u8))
        .collect::<Option<_>>()?;
    match digits[..] {
        [r, g, b] => Some([r * 17, g * 17, b * 17]),
        [r1, r2, g1, g2, b1, b2] => Some([r1 * 16 + r2, g1 * 16 + g2, b1 * 16 + b2]),
        _ => None,
    }
}

fn to_effect_index(effect: Option<Effect>) -> i32 {
    to_index(EFFECTS.iter().position(|e| *e == effect))
}

/// Slint has no optional numbers, so -1 stands for "none".
fn to_index(index: Option<usize>) -> i32 {
    index.map_or(-1, |i| i as i32)
}

fn text(value: Option<impl ToString>) -> SharedString {
    value.map(|v| v.to_string()).unwrap_or_default().into()
}

fn band_label(hz: u16) -> SharedString {
    if hz >= 1000 {
        format!("{}k", f32::from(hz) / 1000.0).into()
    } else {
        hz.to_string().into()
    }
}

fn model<T: Clone + 'static>(items: impl Iterator<Item = T>) -> ModelRc<T> {
    ModelRc::new(items.collect::<VecModel<T>>())
}

fn names<'a>(games: impl Iterator<Item = &'a Game>) -> ModelRc<SharedString> {
    model(games.map(|g| g.name.as_str().into()))
}

/// Uses the window through its accessibility labels, without showing it.
#[cfg(test)]
mod tests;
