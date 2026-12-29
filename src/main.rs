//! Loadout: automatic per-game profiles for Logitech G gear.

mod access;
mod autostart;
mod battery;
mod config;
mod engine;
mod games;
mod hidpp;
mod mic;
mod notification;
mod originals;
mod remote;
mod tray;
mod ui;

use anyhow::{Result, anyhow, bail};
use config::Config;
use engine::Msg;
use hidpp::{Device, Setting};
use slint::ComponentHandle;
use std::io::ErrorKind;
use ui::App;

const USAGE: &str = "\
Usage: loadout [OPTION]

  --hidden     start in the system tray
  profiles     list your profiles
  use PROFILE  use a profile, like \"Use now\" does
  next         use the next one in the list
  devices      list connected devices
  --version    print the version";

fn main() -> Result<()> {
    match std::env::args().nth(1).as_deref() {
        None => run_or_explain(false),
        Some("--hidden") => run_or_explain(true),
        Some("devices") => {
            list_devices();
            Ok(())
        }
        Some("--version") => {
            println!("loadout {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some(command @ ("profiles" | "next")) => ask(command),
        Some("use") => {
            let name: Vec<String> = std::env::args().skip(2).collect();
            ask(&format!("use {}", name.join(" ")))
        }
        Some("--help" | "-h") => {
            println!("{USAGE}");
            Ok(())
        }
        Some(other) => bail!("there is no option \"{other}\"\n\n{USAGE}"),
    }
}

/// Passes a command on to the Loadout that's running.
fn ask(request: &str) -> Result<()> {
    match remote::send(request).map_err(|_| anyhow!("Loadout isn't running"))? {
        Ok(text) => {
            allow_closed_pipe();
            println!("{text}");
            Ok(())
        }
        Err(problem) => bail!(problem),
    }
}

/// Opened from a menu, nobody would see an error in the terminal.
fn run_or_explain(hidden: bool) -> Result<()> {
    let default_report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        default_report(panic);
        // Whatever is left would only look like it works.
        let _ = slint::quit_event_loop();
        let text = "Sorry, that's a bug. Open it again to carry on.";
        notification::show("Loadout had to stop", text, "dialog-error");
    }));
    run(hidden).inspect_err(|e| {
        notification::show("Loadout can't start", &format!("{e:#}"), "dialog-error");
    })
}

fn run(hidden: bool) -> Result<()> {
    quit_cleanly_on_signals();

    // One copy at a time: a second launch just brings up the first one's window.
    let request = if hidden { "profiles" } else { "show" };
    match remote::send(request) {
        // Nobody there, or only the leftovers of a crash.
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) => {}
        _ => return Ok(()),
    }
    let listener = remote::listen()?;

    let (config, warning) = Config::load()?;
    let size = config.window;
    let app = App::new()?;
    slint::set_xdg_app_id("loadout")?; // finds our name and icon in loadout.desktop
    let state = ui::State::attach(&app, config.clone());
    let (engine, engine_thread) = engine::start(config, warning, ui::publisher(&app));
    state.connect_engine(engine.clone());

    remote::serve(listener, app.as_weak());
    let tray = tray::start(&app, hidden);
    if let Some(tray) = &tray {
        state.connect_tray(tray.clone());
    }
    if let Some((width, height)) = size {
        app.window()
            .set_size(slint::LogicalSize::new(width, height));
    }
    app.set_on_screen(false);
    let weak = app.as_weak();
    app.window().on_close_requested(move || {
        if let Some(app) = weak.upgrade() {
            app.set_on_screen(false); // so nothing keeps animating
            state.remember_size(&app);
        }
        // Without a tray there'd be nothing left to click, so closing quits instead.
        if !tray.as_ref().is_some_and(tray::is_visible) {
            let _ = slint::quit_event_loop();
        }
        slint::CloseRequestResponse::HideWindow
    });
    if !hidden {
        ui::open(&app)?;
    }
    if let Err(e) = slint::run_event_loop_until_quit() {
        eprintln!("The desktop went away: {e}"); // for example when logging out
    }

    let _ = engine.send(Msg::Quit);
    let _ = engine_thread.join(); // puts devices back how it found them
    remote::stop_listening();
    Ok(())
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

/// Lets `loadout devices | head` end quietly, as other programs do. Rust would crash.
fn allow_closed_pipe() {
    // SAFETY: this only puts back what the system does by default.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
}

fn list_devices() {
    allow_closed_pipe();
    let paths = hidpp::candidates();
    if paths.is_empty() {
        println!("No Logitech G gear found");
    }
    for path in paths {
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
        let effects: Vec<String> = zone.effects.iter().map(|e| format!("{:x}", e.1)).collect();
        println!("  lighting  {}, effects {}", zone.name, effects.join(" "));
    }
    // For adding support for devices we don't have.
    if let Ok(features) = device.feature_list() {
        let ids: Vec<String> = features.iter().map(|id| format!("{id:04x}")).collect();
        println!("  features  {}", ids.join(" "));
    }
}
