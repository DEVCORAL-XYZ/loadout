//! System tray icon.

use crate::ui::{self, App};
use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::StandardItem;
use slint::{ComponentHandle, Weak};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

pub struct Tray {
    window: Weak<App>,
    icon: Vec<ksni::Icon>,
    visible: AtomicBool,
}

/// Returns `None` on desktops without a tray, unless told to `wait` for one: when
/// logging in, we can be up before the panel is.
pub fn start(app: &App, wait: bool) -> Option<Handle<Tray>> {
    let tray = Tray {
        window: app.as_weak(),
        icon: tray_icon(&app.get_app_icon()).into_iter().collect(),
        visible: AtomicBool::new(!wait),
    };
    tray.assume_sni_available(wait)
        .spawn()
        .map_err(|e| eprintln!("No system tray: {e}"))
        .ok()
}

pub fn is_visible(tray: &Handle<Tray>) -> bool {
    tray.update(|tray| tray.visible.load(Relaxed))
        .unwrap_or(false)
}

/// Sent as pixels, so it shows even if the icon files were never installed.
fn tray_icon(image: &slint::Image) -> Option<ksni::Icon> {
    let pixels = image.to_rgba8()?;
    Some(ksni::Icon {
        width: pixels.width() as i32,
        height: pixels.height() as i32,
        data: pixels
            .as_slice()
            .iter()
            .flat_map(|p| [p.a, p.r, p.g, p.b])
            .collect(),
    })
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        "loadout".into()
    }

    fn title(&self) -> String {
        "Loadout".into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        self.icon.clone()
    }

    fn tray_available(&self) {
        self.visible.store(true, Relaxed);
    }

    fn tray_unavailable(&self, _reason: ksni::Error) -> bool {
        self.visible.store(false, Relaxed);
        true // keep waiting, in case the panel is only restarting
    }

    fn activate(&mut self, _x: i32, _y: i32, _token: Option<String>) {
        ui::show_window(&self.window);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        let open = StandardItem {
            label: "Open Loadout".into(),
            activate: Box::new(|tray: &mut Self, _| ui::show_window(&tray.window)),
            ..Default::default()
        };
        let quit = StandardItem {
            label: "Quit".into(),
            activate: Box::new(|_, _| {
                let _ = slint::quit_event_loop();
            }),
            ..Default::default()
        };
        vec![open.into(), quit.into()]
    }
}
