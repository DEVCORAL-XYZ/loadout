//! Loadout: automatic per-game profiles for Logitech G gear.

mod access;
mod autostart;
mod battery;
mod config;
mod engine;
mod games;
mod hidpp;
mod mic;
mod originals;
mod tray;
mod ui;

use anyhow::Result;
use config::Config;
use engine::Msg;
use hidpp::{Device, Setting};
use slint::ComponentHandle;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use ui::App;

const USAGE: &str = "\
Usage: loadout [OPTION]

  --hidden   start in the system tray
  devices    list connected devices
  --version  print the version";

fn main() -> Result<()> {
    match std::env::args().nth(1).as_deref() {
        None => run(false),
        Some("--hidden") => run(true),
        Some("devices") => {
            list_devices();
            Ok(())
        }
        Some("--version") => {
            println!("loadout {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some(_) => {
            println!("{USAGE}");
            Ok(())
        }
    }
}

fn run(hidden: bool) -> Result<()> {
    quit_cleanly_on_signals();

    // One copy at a time: a second launch just brings up the first one's window.
    let socket = std::env::var_os("XDG_RUNTIME_DIR")
        .map_or_else(std::env::temp_dir, PathBuf::from)
        .join("loadout.sock");
    if UnixStream::connect(&socket).is_ok() {
        return Ok(());
    }
    let _ = std::fs::remove_file(&socket); // left over from a crash
    let listener = UnixListener::bind(&socket)?;

    let (config, warning) = Config::load()?;
    let app = App::new()?;
    slint::set_xdg_app_id("loadout")?; // finds our name and icon in loadout.desktop
    let state = ui::State::attach(&app, config.clone());
    let (engine, engine_thread) = engine::start(config, warning, ui::publisher(&app));
    state.connect_engine(engine.clone());

    let window = app.as_weak();
    std::thread::spawn(move || {
        for _ in listener.incoming() {
            ui::show_window(&window);
        }
    });

    let tray = tray::start(&app, hidden);
    app.window().on_close_requested(move || {
        // Without a tray there'd be nothing left to click, so closing quits instead.
        if !tray.as_ref().is_some_and(tray::is_visible) {
            let _ = slint::quit_event_loop();
        }
        slint::CloseRequestResponse::HideWindow
    });
    if !hidden {
        app.show()?;
    }
    // Fails if the desktop goes away first, for example when logging out.
    let result = slint::run_event_loop_until_quit();

    let _ = engine.send(Msg::Quit);
    let _ = engine_thread.join(); // puts devices back how it found them
    let _ = std::fs::remove_file(socket);
    Ok(result?)
}

/// Logging out or Ctrl+C should put the devices back too, just like Quit.
fn quit_cleanly_on_signals() {
    // SAFETY: plain libc calls on a signal set that lives on this stack. Blocking
    // happens before any other thread starts, so they all inherit it.
    let signals = unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&raw mut set);
        for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::sigaddset(&raw mut set, signal);
        }
        libc::pthread_sigmask(libc::SIG_BLOCK, &raw const set, std::ptr::null_mut());
        set
    };
    std::thread::spawn(move || {
        let mut received = 0;
        // SAFETY: both pointers are valid for the whole call.
        while unsafe { libc::sigwait(&raw const signals, &raw mut received) } == 0 {
            if slint::quit_event_loop().is_err() {
                std::process::exit(0); // not up yet, so nothing has been changed
            }
        }
    });
}

fn list_devices() {
    for path in hidpp::candidates() {
        match Device::open(&path) {
            Ok(device) => print_device(device),
            Err(e) => println!("{}: skipped, {e:#}", path.display()),
        }
    }
}

fn print_device(mut device: Device) {
    println!(
        "{} ({:?}, {})",
        device.name,
        device.kind,
        device.path.display()
    );
    if let Some(battery) = device.battery() {
        println!("  battery   {battery}");
    }
    if let Ok(dpi) = device.get(Setting::Dpi)
        && let [lowest, .., highest] = device.dpi_steps[..]
    {
        println!("  speed     {dpi} DPI (supports {lowest} to {highest})");
    }
    if let Some(version) = &device.firmware {
        println!("  firmware  {version}");
    }
    if let Some(hz) = device.report_rate() {
        println!("  polling   {hz} Hz");
    }
    for zone in &device.zones {
        println!("  lighting  {}, {} effects", zone.name, zone.effects.len());
    }
}
