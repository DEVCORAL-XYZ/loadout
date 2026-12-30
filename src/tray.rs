//! System tray icon.

use crate::lang::{fill, tr};
use crate::ui::{self, App};
use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::{RadioGroup, RadioItem, StandardItem};
use slint::{ComponentHandle, Weak};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

pub struct Tray {
    window: Weak<App>,
    icon: Vec<ksni::Icon>,
    visible: AtomicBool,
    status: Status,
}

/// What the menu shows.
#[derive(Clone, Default, PartialEq)]
pub struct Status {
    pub profiles: Vec<String>,
    pub active: usize,
    /// The game that's running, which decides the profile.
    pub game: Option<String>,
    /// "G915 TKL  82%"
    pub batteries: Vec<String>,
}

/// Returns `None` on desktops without a tray, unless told to `wait` for one: when
/// logging in, we can be up before the panel is.
pub fn start(app: &App, wait: bool) -> Option<Handle<Tray>> {
    let tray = Tray {
        window: app.as_weak(),
        icon: tray_icon(&app.get_app_icon()).into_iter().collect(),
        visible: AtomicBool::new(true), // tray_unavailable says otherwise
        status: Status::default(),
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

pub fn show(tray: &Handle<Tray>, status: Status) {
    tray.update(|tray| tray.status = status);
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

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: "Loadout".into(),
            description: self.status.summary().join("\n"),
            ..Default::default()
        }
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        let mut items: Vec<ksni::MenuItem<Self>> = Vec::new();
        let status = &self.status;
        if !status.profiles.is_empty() {
            let name = |name: &String| RadioItem {
                label: plain(name),
                ..Default::default()
            };
            items.extend([
                RadioGroup {
                    selected: status.active,
                    select: Box::new(|tray: &mut Self, index, _| {
                        ui::use_profile(&tray.window, index);
                    }),
                    options: status.profiles.iter().map(name).collect(),
                }
                .into(),
                ksni::MenuItem::Separator,
            ]);
        }
        let summary = status.summary();
        if !summary.is_empty() {
            items.extend(summary.iter().map(|line| {
                let item = StandardItem {
                    label: plain(line),
                    enabled: false,
                    ..Default::default()
                };
                item.into()
            }));
            items.push(ksni::MenuItem::Separator);
        }
        let open = StandardItem {
            label: tr("Open Loadout").into(),
            activate: Box::new(|tray: &mut Self, _| ui::show_window(&tray.window)),
            ..Default::default()
        };
        let quit = StandardItem {
            label: tr("Quit").into(),
            activate: Box::new(|_, _| {
                let _ = slint::quit_event_loop();
            }),
            ..Default::default()
        };
        items.extend([open.into(), quit.into()]);
        items
    }
}

impl Status {
    /// The running game, then each battery.
    fn summary(&self) -> Vec<String> {
        let playing = self.game.iter().map(|game| fill("Playing {}", &[game]));
        playing.chain(self.batteries.iter().cloned()).collect()
    }
}

/// Menus read a single underscore as a shortcut key.
fn plain(label: &str) -> String {
    label.replace('_', "__")
}
