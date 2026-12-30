//! Presses the window's controls without showing it, and checks what happens.

use super::*;
use crate::hidpp::{Battery, EqualizerInfo};
use i_slint_backend_testing::{ElementHandle, init_no_event_loop, mock_elapsed_time};
use slint::platform::{Key, WindowEvent};
use std::time::Duration;

const KEYBOARD: &str = "Fake Keyboard";
const HEADSET: &str = "Fake Headset";

struct Window {
    app: App,
    state: Rc<State>,
}

impl Window {
    /// Desktop and one more profile, which is picked.
    fn open() -> Self {
        init_no_event_loop();
        let app = App::new().unwrap();
        let state = State::attach(&app, Config::default());
        state.show(
            &app,
            Snapshot {
                gear: vec![gear(KEYBOARD, Kind::Keyboard), gear(HEADSET, Kind::Headset)],
                ..Snapshot::default()
            },
        );
        let window = Window { app, state };
        window.press("New profile");
        window
    }

    fn find(&self, label: &str) -> Option<ElementHandle> {
        ElementHandle::find_by_accessible_label(&self.app, label).next()
    }

    fn press(&self, label: &str) {
        let element = self.find(label).unwrap_or_else(|| panic!("no {label}"));
        element.invoke_accessible_default_action();
        mock_elapsed_time(Duration::from_millis(1)); // lets the window react
    }

    fn key(&self, key: Key) {
        let text = SharedString::from(key);
        let window = self.app.window();
        window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        window.dispatch_event(WindowEvent::KeyReleased { text });
        mock_elapsed_time(Duration::from_millis(1));
    }

    fn write(&self, label: &str, text: &str) {
        let element = self.find(label).unwrap_or_else(|| panic!("no {label}"));
        element.set_accessible_value(text);
    }

    fn profile(&self) -> Profile {
        let selected = self.app.get_selected() as usize;
        self.state.config.borrow().profiles[selected].clone()
    }

    fn names(&self) -> Vec<String> {
        let config = self.state.config.borrow();
        config.profiles.iter().map(|p| p.name.clone()).collect()
    }
}

fn gear(name: &str, kind: Kind) -> GearInfo {
    let headset = kind == Kind::Headset;
    let equalizer = EqualizerInfo {
        min: -12,
        max: 12,
        bands_hz: vec![32, 64, 125, 250, 500, 1000, 2000, 4000, 8000, 16000],
    };
    let values = if headset {
        vec![(Setting::Sidetone, 0), (Setting::AutoOff, 10)]
    } else {
        vec![(Setting::Brightness, 50)]
    };
    GearInfo {
        full_name: name.into(),
        name: name.into(),
        kind,
        online: true,
        battery: Some(Battery {
            percent: 80,
            charging: false,
        }),
        firmware: None,
        polling_hz: None,
        has_lighting: !headset,
        has_patterns: !headset,
        has_key_lights: !headset,
        iso: true,
        dpi_max: None,
        brightness_max: 100,
        values: values.into_iter().collect(),
        equalizer: headset.then(|| (equalizer, vec![0; 10])),
    }
}

#[test]
fn every_effect_can_be_picked() {
    let window = Window::open();
    for (label, effect) in [
        ("Breathe", Some(Effect::Breathe)),
        ("Cycle", Some(Effect::Cycle)),
        ("Off", Some(Effect::Off)),
        ("Wave", Some(Effect::Wave)),
        ("Ripple", Some(Effect::Ripple)),
        ("Default", None),
        ("Solid", Some(Effect::Static)),
    ] {
        window.press(label);
        assert_eq!(window.profile().effect, effect, "{label}");
    }
}

#[test]
fn colors_can_be_picked() {
    let window = Window::open();
    window.press("Green");
    assert_eq!(window.profile().color, [0x30, 0xE0, 0x7A]);
    window.press("White");
    assert_eq!(window.profile().color, [255; 3]);
    window.press("Red");
    window
        .find("Hue")
        .unwrap()
        .invoke_accessible_increment_action();
    let [r, g, b] = window.profile().color;
    assert!((r, g) == (255, 0) && b < 80, "{:?}", (r, g, b));
}

#[test]
fn profiles_can_be_moved() {
    let window = Window::open();
    for _ in 0..2 {
        window.app.invoke_add_profile();
    }
    let names = ["A", "B", "C", "D"];
    let order = || -> String {
        let config = window.state.config.borrow();
        config.profiles.iter().map(|p| p.name.as_str()).collect()
    };
    for (profile, name) in window
        .state
        .config
        .borrow_mut()
        .profiles
        .iter_mut()
        .zip(names)
    {
        profile.name = name.into();
    }
    window.state.config.borrow_mut().manual = 2; // C
    let steps = [
        (1, 3, "ACDB"),
        (3, 2, "ACBD"),
        (0, 2, "ACBD"),
        (1, 0, "ACBD"),
        (1, 9, "ACBD"),
    ];
    for (from, to, expected) in steps {
        window.app.invoke_move_profile(from, to);
        assert_eq!(order(), expected);
        assert_eq!(window.state.config.borrow().manual, 1);
    }
}

#[test]
fn color_codes_are_understood() {
    assert_eq!(parse_color("#ff7A1a"), Some([0xFF, 0x7A, 0x1A]));
    assert_eq!(parse_color(" 0f8 "), Some([0, 0xFF, 0x88]));
    for wrong in [
        "", "#", "#ff", "#ff7a1", "#ff7a1a0", "orange", "##fff", "ééé",
    ] {
        assert_eq!(parse_color(wrong), None, "{wrong}");
    }
}

#[test]
fn the_wheel_moves_a_slider_one_step_per_notch() {
    let window = Window::open();
    window.press("800");
    let slider = window.find("Mouse DPI").unwrap();
    let (place, size) = (slider.absolute_position(), slider.size());
    let position = slint::LogicalPosition::new(place.x + 40.0, place.y + size.height / 2.0);
    let scroll = |delta_y| {
        window
            .app
            .window()
            .dispatch_event(WindowEvent::PointerScrolled {
                position,
                delta_x: 0.0,
                delta_y,
            });
        mock_elapsed_time(Duration::from_millis(1));
    };
    scroll(60.0);
    assert_eq!(window.profile().dpi, Some(850));
    (0..6).for_each(|_| scroll(-20.0)); // as a touchpad does it
    assert_eq!(window.profile().dpi, Some(750));
}

#[test]
fn mouse_speed_can_be_set_and_reset() {
    let window = Window::open();
    window.press("800");
    assert_eq!(window.profile().dpi, Some(800));
    window.press("Use speed from Desktop");
    assert_eq!(window.profile().dpi, None);
}

#[test]
fn one_device_can_differ() {
    let window = Window::open();
    window.press(KEYBOARD);
    window.press("Breathe");
    let own = &window.profile().devices[KEYBOARD];
    assert_eq!(own.lighting.map(|l| l.0), Some(Effect::Breathe));
    window.press("Shared");
    assert!(window.profile().devices.is_empty());

    window.press(HEADSET);
    assert!(window.find("Breathe").is_none());
    window.press("Bass");
    assert!(window.profile().devices[HEADSET].equalizer.is_some());
}

#[test]
fn profiles_can_be_copied_deleted_and_brought_back() {
    let window = Window::open();
    window.press("800");
    window.press("Duplicate");
    assert_eq!(
        window.names(),
        ["Desktop", "New profile", "New profile copy"]
    );
    assert_eq!(window.profile().dpi, Some(800));
    window.press("Delete");
    assert_eq!(window.names(), ["Desktop", "New profile"]);
    window.press("Undo");
    assert_eq!(window.profile().name, "New profile copy");
    assert!(window.find("Undo").is_none());

    window.press("Desktop");
    assert!(window.find("Delete").is_none());
}

#[test]
fn profiles_can_be_shared_and_imported() {
    let window = Window::open();
    window.press("800");
    window.press("Share");
    let text = window.app.get_shared();
    window.press("Done");
    window.press("Import");
    window.write("Paste a shared profile here", "nonsense");
    window.app.invoke_import_profile("nonsense".into());
    assert!(window.app.get_importing());
    assert!(!window.app.get_import_error().is_empty());
    window.app.invoke_import_profile(text);
    assert!(!window.app.get_importing());
    assert_eq!(window.names().len(), 3);
    assert_eq!(window.profile().dpi, Some(800));
}

#[test]
fn games_can_be_added_and_removed() {
    let window = Window::open();
    window
        .state
        .set_library(&window.app, vec![Game::from_program("quake")]);
    window.press("Add game");
    window.press("quake");
    assert_eq!(window.profile().games, [Game::from_program("quake")]);
    assert_eq!(window.profile().name, "quake");
    window.app.invoke_duplicate_profile();
    window.app.invoke_add_game("quake".into());
    assert_eq!(window.app.get_news(), "Moved quake here from quake");
    let config = window.state.config.borrow().clone();
    assert_eq!([1, 2].map(|i| config.profiles[i].games.len()), [0, 1]);
    window.press("Remove");
    assert!(window.profile().games.is_empty());

    // A name someone chose stays.
    window
        .state
        .edit_profile(&window.app, |p| p.name = "Mine".into());
    window.app.invoke_add_game("quake".into());
    assert_eq!(window.profile().name, "Mine");
}

#[test]
fn imported_games_leave_their_old_profile() {
    let window = Window::open();
    window.app.invoke_add_game("quake".into());
    let text = window.profile().to_text();
    window.app.invoke_import_profile(text.into());
    let games = |i: usize| window.state.config.borrow().profiles[i].games.len();
    assert_eq!([games(1), games(2)], [0, 1]);
}

#[test]
fn commands_switch_profiles() {
    let window = Window::open();
    let ask = |request| window.state.handle_request(&window.app, request);
    assert_eq!(ask("profiles").unwrap(), "* Desktop\n  New profile");
    assert_eq!(ask("use new PROFILE").unwrap(), "Using New profile");
    assert_eq!(window.state.config.borrow().manual, 1);
    assert_eq!(ask("next").unwrap(), "Using Desktop"); // round to the start
    assert_eq!(ask("next").unwrap(), "Using New profile");
    assert!(ask("use nothing").is_err());
    assert!(ask("dance").is_err());
    assert_eq!(window.state.config.borrow().manual, 1);
}

#[test]
fn a_running_game_goes_before_a_command() {
    let window = Window::open();
    let playing = Snapshot {
        game: Some("Quake".into()),
        active: 1,
        ..Snapshot::default()
    };
    window.state.show(&window.app, playing);
    let answer = window.state.handle_request(&window.app, "use desktop");
    assert_eq!(answer.unwrap(), "Using Desktop once Quake closes");
}

#[test]
fn settings_can_be_switched() {
    let window = Window::open();
    window.press("Settings");
    window.press("Switch profiles when a game starts");
    window.press("Tell me when a battery is low");
    window.press("Fade from one colour to the next");
    window.press("Put my lighting back when another app changes it");
    window.press("Turn the keyboard red while my mic is muted");
    window.press("Pulse the keyboard orange when a battery is low");
    window.press("Ask GitHub about new versions once a day");
    let config = window.state.config.borrow();
    assert!(!config.auto_switch);
    assert!(!config.battery_notices);
    assert!(!config.fade && !config.keep_lighting);
    assert!(config.mic_light && config.battery_light);
    assert!(config.updates);
}

#[test]
fn tab_stays_inside_an_open_dialog() {
    let window = Window::open();
    window.press("Settings");
    for _ in 0..12 {
        window.key(Key::Tab); // ten controls, round the end, and back to the first
    }
    window.key(Key::Return);
    assert_eq!(window.app.get_selected(), 1);
    assert!(!window.app.get_auto_switch());
}

#[test]
fn silly_shared_profiles_do_no_harm() {
    let window = Window::open();
    let long = "x".repeat(50_000);
    let settings = r#"{"lighting": ["ripple", [255, 255, 255]], "equalizer": [127, -128, 0],
        "values": {"dpi": 65535, "brightness": 65535, "sidetone": 65535, "auto_off": 65535}}"#;
    let text = format!(
        r#"{{"name": "\u0000 {long}", "color": [0, 0, 0], "effect": "wave", "dpi": 0,
            "games": [{{"name": "", "process": ""}}, {{"name": "{long}", "steam": 4294967295}}],
            "devices": {{"{KEYBOARD}": {settings}, "{HEADSET}": {settings}, "": {settings}}}}}"#
    );
    window.app.invoke_import_profile(text.into());
    assert_eq!(window.app.get_import_error(), "");
    assert_eq!(window.profile().dpi, Some(0));
    for device in [-1, 0, 1] {
        window.app.set_device(device);
        mock_elapsed_time(Duration::from_millis(1));
    }
    window.press("Flat"); // the headset's page still works
    let own = window.profile().devices[HEADSET].clone();
    assert_eq!(own.equalizer, Some(vec![0; 10]));
}

#[test]
fn screen_readers_hear_what_is_picked() {
    let window = Window::open();
    let picked = |label: &str| window.find(label).unwrap().accessible_checked();
    assert_eq!(picked("Desktop"), Some(false));
    assert_eq!(picked("All gear"), Some(true));
    window.press("Breathe");
    assert_eq!(picked("Breathe"), Some(true));
    assert_eq!(picked("Solid"), Some(false));
    window.press("Green");
    assert_eq!(picked("Green"), Some(true));
    let desktop = window.find("Desktop").unwrap();
    assert_eq!(desktop.accessible_description().unwrap(), "Active now");
}

#[test]
fn a_device_report_can_be_copied() {
    let window = Window::open();
    let (tx, engine) = channel();
    window.state.connect_engine(tx);
    window.press("Settings");
    assert!(window.find("Open the form").is_none());
    window.press("Copy device report");
    let asked = engine.try_iter().any(|m| matches!(m, Msg::Describe(_)));
    assert!(asked);
    window.app.set_report("FAKE MOUSE".into());
    window.app.invoke_copy_report_text();
    mock_elapsed_time(Duration::from_millis(1));
    assert!(window.find("Open the form").is_some());
}

#[test]
fn a_profile_can_run_commands() {
    let window = Window::open();
    window.press("Commands");
    window.write("When the game starts", " obs ");
    window.write("When it closes", "pkill obs");
    window.press("Save");
    assert_eq!(window.profile().commands.start, "obs");
    assert_eq!(window.profile().commands.end, "pkill obs");
    window.press("Commands: on");
    window.write("When the game starts", "nope");
    window.press("Cancel");
    assert_eq!(window.profile().commands.start, "obs");
}

#[test]
fn new_versions_are_only_mentioned_when_asked() {
    let window = Window::open();
    // Known already, so the test shows no real notification.
    window.state.config.borrow_mut().known_version = "9.0.0".into();
    let find = || {
        let newer = Ok(Some("9.0.0".to_string()));
        window.state.show_update(&window.app, newer);
        mock_elapsed_time(Duration::from_millis(1));
    };
    window.press("Settings");
    find();
    assert!(window.find("Get it").is_none());
    window.press("Ask GitHub about new versions once a day");
    find();
    assert!(window.find("Get it").is_some());
    let offline = Err(anyhow::anyhow!("no network"));
    window.state.show_update(&window.app, offline);
    assert_eq!(window.app.get_update_error(), "Couldn't look: no network.");
}

#[test]
fn single_keys_can_be_colored() {
    let window = Window::open();
    window.press(KEYBOARD);
    window.press("Colour single keys");
    let keys = || match window.profile().devices.get(KEYBOARD) {
        Some(own) => own.keys.clone(),
        None => KeyColors::new(),
    };
    window.press("Q");
    let red = [0xFF, 0x2D, 0x55];
    assert_eq!(keys(), [(17, red)].into());
    window.press("Green");
    window.press("WASD");
    assert_eq!(keys().len(), 5);
    assert_eq!(keys()[&23], [0x30, 0xE0, 0x7A]);
    window.press("W"); // the same colour again takes it off
    assert_eq!(keys().len(), 4);
    window.press("Q");
    assert_eq!(keys()[&17], [0x30, 0xE0, 0x7A]);
    window.press("#"); // only European keyboards have it
    window.press("Clear all");
    assert!(keys().is_empty());
    assert_eq!(window.profile().color, PROFILE_COLORS[0]);
    window.press("Done");

    window.press("Wave");
    window.press("Colour single keys");
    assert!(window.find("Q").is_none());
}
