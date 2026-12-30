//! Profiles, where they are saved, and which one applies.

use crate::games::{Game, Process};
use crate::hidpp::{Effect, KeyColors, Setting};
use crate::lang::{fill, tr};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// `None` means "same as the first profile"; there, it means "leave the device alone".
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    pub color: [u8; 3],
    pub effect: Option<Effect>,
    pub dpi: Option<u16>,
    #[serde(default)]
    pub games: Vec<Game>,
    /// Exceptions for single devices, by full device name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub devices: BTreeMap<String, DeviceSettings>,
    #[serde(default, skip_serializing_if = "Commands::is_empty")]
    pub commands: Commands,
}

/// Shell commands to run as a profile's game starts and closes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Commands {
    pub start: String,
    pub end: String,
}

impl Commands {
    fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// Anything missing here follows the rest of the profile.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceSettings {
    pub lighting: Option<Lighting>,
    pub values: BTreeMap<Setting, u16>,
    pub equalizer: Option<Vec<i8>>,
    /// Keys that stand out from a plain colour.
    #[serde(skip_serializing_if = "KeyColors::is_empty")]
    pub keys: KeyColors,
}

impl Profile {
    /// One line of text that can be sent to someone else. Leaves out the commands, as
    /// they're about this computer.
    pub fn to_text(&self) -> String {
        let profile = Self {
            commands: Commands::default(),
            ..self.clone()
        };
        serde_json::to_string(&profile).unwrap_or_default()
    }

    /// Reads what [`Profile::to_text`] wrote, forgiving what chat apps add around it.
    pub fn from_text(text: &str) -> Result<Self> {
        let text = text.trim_matches(|c: char| c.is_whitespace() || c == '`');
        let mut profile: Self =
            serde_json::from_str(text).context(tr("this isn't a Loadout profile"))?;
        profile.commands = Commands::default(); // never run what a stranger sent
        let name = profile.name.split_whitespace().collect::<Vec<_>>();
        profile.name = name.join(" ").chars().take(60).collect();
        if profile.name.is_empty() {
            profile.name = tr("Imported profile").into();
        }
        Ok(profile)
    }
}

pub type Lighting = (Effect, [u8; 3]);

/// What one device should be set to. Anything missing goes back to how it was.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Target {
    pub lighting: Option<Lighting>,
    pub values: BTreeMap<Setting, u16>,
    pub equalizer: Option<Vec<i8>>,
    /// Only with [`Effect::Static`].
    pub keys: KeyColors,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)] // so files saved by older versions still load
pub struct Config {
    pub auto_switch: bool,
    pub battery_notices: bool,
    /// Blend from one colour to the next when the profile changes.
    pub fade: bool,
    /// Put our lighting back when another app changes it.
    pub keep_lighting: bool,
    /// Turn the keyboard red while the mic is muted.
    pub mic_light: bool,
    /// Pulse the keyboard orange while a battery is low.
    pub battery_light: bool,
    /// Ask GitHub about new versions.
    pub updates: bool,
    /// The newest version there's been a notice about.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub known_version: String,
    /// Width and height of the window when it was last closed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<(f32, f32)>,
    /// Never empty. The first one applies when no game is running.
    pub profiles: Vec<Profile>,
    /// Picked by hand with "Use now".
    #[serde(skip)]
    pub manual: usize,
}

impl Default for Config {
    fn default() -> Self {
        let desktop = Profile {
            name: tr("Desktop").into(),
            color: [0x7C, 0x5C, 0xFF],
            effect: None,
            dpi: None,
            games: vec![],
            devices: BTreeMap::new(),
            commands: Commands::default(),
        };
        Config {
            auto_switch: true,
            battery_notices: true,
            fade: true,
            keep_lighting: true,
            mic_light: false,
            battery_light: false,
            updates: false,
            known_version: String::new(),
            window: None,
            profiles: vec![desktop],
            manual: 0,
        }
    }
}

/// Where programs keep their settings, normally `~/.config`.
pub fn folder() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute());
    base.unwrap_or_else(|| std::env::home_dir().unwrap_or_default().join(".config"))
}

fn path() -> PathBuf {
    folder().join("loadout/config.json")
}

/// Replaces a file in one go, so a crash can't leave half of it.
pub fn write_whole(path: &Path, text: &str) -> Result<()> {
    // Follow a link, as some people keep their settings in a dotfiles folder.
    let path = fs::canonicalize(path).unwrap_or_else(|_| path.into());
    fs::create_dir_all(path.parent().context("no folder to save in")?)?;
    let partial = path.with_extension("json.new");
    let mut file = fs::File::create(&partial)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?; // or a power cut could leave the new file empty
    fs::rename(partial, path)?;
    Ok(())
}

impl Config {
    /// A damaged file is set aside, not overwritten; the message says where it went.
    pub fn load() -> Result<(Self, Option<String>)> {
        Self::load_from(&path())
    }

    fn load_from(path: &Path) -> Result<(Self, Option<String>)> {
        let text = match fs::read(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok((Self::default(), None));
            }
            other => other.with_context(|| format!("cannot read {}", path.display()))?,
        };
        match serde_json::from_slice::<Config>(&text) {
            Ok(config) if !config.profiles.is_empty() => Ok((config, None)),
            _ => {
                let aside = path.with_extension("json.damaged");
                fs::rename(path, &aside)
                    .with_context(|| format!("cannot move {}", path.display()))?;
                let warning = fill(
                    "Your saved profiles couldn't be read, so Loadout started fresh. The old file is {}",
                    &[&aside.display()],
                );
                Ok((Self::default(), Some(warning)))
            }
        }
    }

    pub fn save(&self) -> Result<()> {
        write_whole(&path(), &serde_json::to_string_pretty(self)?)
    }

    /// Which profile applies, and the game responsible.
    pub fn active(&self, processes: &[Process]) -> (usize, Option<&Game>) {
        if self.auto_switch {
            for (i, profile) in self.profiles.iter().enumerate().skip(1) {
                if let Some(game) = profile.games.iter().find(|g| g.is_running(processes)) {
                    return (i, Some(game));
                }
            }
        }
        (self.manual.min(self.profiles.len() - 1), None)
    }

    /// The profile's own settings first, then the first profile's.
    pub fn target(&self, profile: usize, device: &str) -> Target {
        let layers = [&self.profiles[profile], &self.profiles[0]];
        let mut target = Target::default();
        for p in layers {
            let own = p.devices.get(device).cloned().unwrap_or_default();
            // Keys belong to the lighting they were picked for.
            if target.lighting.is_none() && target.keys.is_empty() {
                target.keys = own.keys;
            }
            target.lighting = target
                .lighting
                .or(own.lighting)
                .or(p.effect.map(|e| (e, p.color)));
            target.equalizer = target.equalizer.or(own.equalizer);
            for (setting, value) in own
                .values
                .into_iter()
                .chain(p.dpi.map(|d| (Setting::Dpi, d)))
            {
                target.values.entry(setting).or_insert(value);
            }
        }
        if !matches!(target.lighting, Some((Effect::Static, _))) {
            target.keys.clear(); // anything that moves would cover them
        }
        target
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_damaged_file_is_set_aside() {
        let folder = std::env::temp_dir().join(format!("loadout-damaged-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("config.json");
        for damage in [&b"{\"profiles\": [\xff\xfe"[..], b"", b"\0\0\0"] {
            fs::write(&file, damage).unwrap();
            let (config, warning) = Config::load_from(&file).unwrap();
            assert_eq!(config, Config::default());
            assert!(warning.is_some());
            assert_eq!(
                fs::read(folder.join("config.json.damaged")).unwrap(),
                damage
            );
        }
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn profiles_can_be_shared() {
        let mut profile = Config::default().profiles.remove(0);
        profile.name = "Søren's \"fast\" one".into();
        profile.games.push(Game::from_program("quake"));
        let text = profile.to_text();
        assert!(!text.contains('\n'));
        let trap = text.replacen('{', r#"{"commands": {"start": "rm -rf ~"},"#, 1);
        assert_eq!(Profile::from_text(&trap).unwrap(), profile);
        let own = Profile {
            commands: Commands {
                start: "obs".into(),
                ..Commands::default()
            },
            ..profile.clone()
        };
        assert_eq!(own.to_text(), text);
        assert_eq!(Profile::from_text(&text).unwrap(), profile);
        let in_chat = format!("```\n{text}\n```");
        assert_eq!(Profile::from_text(&in_chat).unwrap(), profile);
        let named = |name: &str| {
            let profile = Profile {
                name: name.into(),
                ..profile.clone()
            };
            Profile::from_text(&profile.to_text()).unwrap().name
        };
        assert_eq!(named("two\nlines\t"), "two lines");
        assert_eq!(named(" "), "Imported profile");
        assert_eq!(named(&"é".repeat(5000)).chars().count(), 60);
        for wrong in ["", "hello", "{}", "[1]"] {
            assert!(Profile::from_text(wrong).is_err());
        }
    }

    #[test]
    fn saving_keeps_a_linked_file_linked() {
        let folder = std::env::temp_dir().join(format!("loadout-link-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let (real, link) = (folder.join("dotfiles.json"), folder.join("config.json"));
        fs::write(&real, "old").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        write_whole(&link, "new").unwrap();
        assert!(link.is_symlink());
        assert_eq!(fs::read_to_string(&real).unwrap(), "new");
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn settings_come_from_the_closest_layer() {
        let mut c = Config::default();
        c.profiles.push(Profile {
            name: "Game".into(),
            color: [1, 2, 3],
            ..c.profiles[0].clone()
        });
        assert_eq!(c.target(1, "kb"), Target::default());

        c.profiles[0].dpi = Some(1600);
        let desktop_kb = DeviceSettings {
            lighting: Some((Effect::Cycle, [0; 3])),
            values: [(Setting::Brightness, 40)].into(),
            ..DeviceSettings::default()
        };
        c.profiles[0].devices.insert("kb".into(), desktop_kb);
        let kb = c.target(1, "kb");
        assert_eq!(kb.lighting, Some((Effect::Cycle, [0; 3])));
        assert_eq!(
            kb.values,
            [(Setting::Dpi, 1600), (Setting::Brightness, 40)].into()
        );
        assert_eq!(c.target(1, "mouse").lighting, None);

        // The game's lighting beats the desktop's exception.
        c.profiles[1].effect = Some(Effect::Static);
        assert_eq!(
            c.target(1, "kb").lighting,
            Some((Effect::Static, [1, 2, 3]))
        );

        c.manual = 9;
        assert_eq!(c.active(&[]).0, 1);
    }

    #[test]
    fn single_keys_go_with_their_lighting() {
        let mut c = Config::default();
        c.profiles.push(c.profiles[0].clone());
        let keys: KeyColors = [(23, [255, 0, 0])].into();
        let kb = c.profiles[0].devices.entry("kb".into()).or_default();
        kb.keys = keys.clone();
        assert!(c.target(0, "kb").keys.is_empty()); // on top of nothing
        c.profiles[0].effect = Some(Effect::Static);
        assert_eq!(c.target(0, "kb").keys, keys);
        assert_eq!(c.target(1, "kb").keys, keys); // follows the desktop
        assert!(c.target(1, "mouse").keys.is_empty());

        c.profiles[1].effect = Some(Effect::Static);
        assert!(c.target(1, "kb").keys.is_empty());
        c.profiles[0].effect = Some(Effect::Wave);
        assert!(c.target(0, "kb").keys.is_empty());
    }

    #[test]
    fn reads_configs_from_before_device_settings() {
        let old = r#"{"auto_switch": true, "profiles": [
            {"name": "D", "color": [1, 2, 3], "effect": "static", "dpi": 800, "games": []}
        ]}"#;
        let c: Config = serde_json::from_str(old).unwrap();
        assert!(c.profiles[0].devices.is_empty());
    }

    #[test]
    fn device_settings_round_trip() {
        let d = DeviceSettings {
            lighting: Some((Effect::Off, [1, 2, 3])),
            values: [(Setting::AutoOff, 15)].into(),
            equalizer: Some(vec![-3, 4]),
            keys: [(23, [255, 0, 0])].into(),
        };
        assert_eq!(
            serde_json::from_str::<DeviceSettings>(&serde_json::to_string(&d).unwrap()).unwrap(),
            d
        );
    }
}
