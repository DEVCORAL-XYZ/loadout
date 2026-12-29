//! Finds installed games and works out which one is running.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Game {
    pub name: String,
    #[serde(flatten)]
    pub rule: Rule,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Rule {
    Steam(u32),
    Process(String),
}

pub struct Process {
    steam: Option<u32>,
    names: Vec<String>,
    java: Option<String>,
}

impl Game {
    pub fn from_program(name: &str) -> Self {
        Game {
            name: name.into(),
            rule: Rule::Process(name.into()),
        }
    }

    pub fn is_running(&self, processes: &[Process]) -> bool {
        match &self.rule {
            Rule::Steam(id) => processes.iter().any(|p| p.steam == Some(*id)),
            Rule::Process(program) => {
                let want = program_name(program);
                !want.is_empty()
                    && processes.iter().any(|p| {
                        p.names.contains(&want)
                            || p.java.as_ref().is_some_and(|line| line.contains(&want))
                    })
            }
        }
    }
}

/// "Z:\Games\Foo.exe", "/usr/bin/foo" and "Foo" all become "foo".
fn program_name(path: &str) -> String {
    let base = path
        .trim()
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_lowercase();
    base.strip_suffix(".exe").unwrap_or(&base).to_string()
}

impl Process {
    fn new(cmdline: &str, comm: &str, environ: &[u8]) -> Self {
        let steam = environ
            .split(|b| *b == 0)
            .filter_map(|v| {
                std::str::from_utf8(v)
                    .ok()?
                    .strip_prefix("SteamAppId=")?
                    .parse()
                    .ok()
            })
            .find(|id| *id != 0);
        let mut names = vec![program_name(cmdline.split('\0').next().unwrap_or_default())];
        if comm.len() < 15 {
            names.push(program_name(comm)); // the kernel cuts longer names short
        }
        // Java games all run as "java", so look for the game in the arguments.
        let java = names
            .iter()
            .any(|n| n == "java" || n == "javaw")
            .then(|| cmdline.to_lowercase());
        Process { steam, names, java }
    }
}

pub fn running() -> Vec<Process> {
    let Ok(proc) = fs::read_dir("/proc") else {
        return vec![];
    };
    proc.flatten()
        .filter(|e| e.file_name().as_encoded_bytes()[0].is_ascii_digit())
        .filter_map(|e| {
            // Only our own processes have a readable environment.
            let environ = fs::read(e.path().join("environ")).ok()?;
            let cmdline = fs::read(e.path().join("cmdline"))
                .ok()
                .filter(|c| !c.is_empty())?;
            let comm = fs::read_to_string(e.path().join("comm")).unwrap_or_default();
            Some(Process::new(
                &String::from_utf8_lossy(&cmdline),
                comm.trim(),
                &environ,
            ))
        })
        .collect()
}

/// Steam library plus anything the desktop lists as a game.
pub fn installed() -> Vec<Game> {
    let home = std::env::home_dir().unwrap_or_default();
    let mut games = vec![Game {
        name: "Minecraft (Java)".into(),
        rule: Rule::Process("minecraft".into()),
    }];
    for root in [
        ".local/share/Steam",
        ".var/app/com.valvesoftware.Steam/.local/share/Steam",
    ] {
        let root = home.join(root);
        let index =
            fs::read_to_string(root.join("steamapps/libraryfolders.vdf")).unwrap_or_default();
        let mut libraries: Vec<PathBuf> = index
            .lines()
            .filter_map(|l| vdf_value(l, "path"))
            .map(PathBuf::from)
            .collect();
        libraries.push(root);
        for library in libraries {
            games.extend(
                files(&library.join("steamapps"), "acf")
                    .iter()
                    .filter_map(|text| steam_game(text)),
            );
        }
    }
    for dir in [
        home.join(".local/share/applications"),
        "/usr/share/applications".into(),
    ] {
        games.extend(
            files(&dir, "desktop")
                .iter()
                .filter_map(|text| desktop_game(text)),
        );
    }
    games.sort_by_key(|g| g.name.to_lowercase());
    games.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name));
    games
}

fn files(dir: &Path, extension: &str) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return vec![];
    };
    entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == extension))
        .filter_map(|e| fs::read_to_string(e.path()).ok())
        .collect()
}

/// `"key"   "value"`
fn vdf_value(line: &str, key: &str) -> Option<String> {
    let mut parts = line.split('"').skip(1).step_by(2);
    (parts.next()? == key).then(|| parts.next().map(str::to_string))?
}

fn steam_game(text: &str) -> Option<Game> {
    let id = text
        .lines()
        .find_map(|l| vdf_value(l, "appid"))?
        .parse()
        .ok()?;
    let name = text.lines().find_map(|l| vdf_value(l, "name"))?;
    let tool = ["Proton", "Steam Linux Runtime", "Steamworks"]
        .iter()
        .any(|t| name.starts_with(t));
    (!tool).then_some(Game {
        name,
        rule: Rule::Steam(id),
    })
}

fn desktop_game(text: &str) -> Option<Game> {
    let main = text.split("\n[").next()?; // ignore the extra actions
    let get = |key: &str| {
        main.lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
    };
    if !get("Categories")?.split(';').any(|c| c == "Game") || get("NoDisplay") == Some("true") {
        return None;
    }
    let (name, exec) = (get("Name")?.to_string(), get("Exec")?);
    if let Some((_, id)) = exec.split_once("steam://rungameid/") {
        let id = id.trim_matches('"').parse().ok()?;
        return Some(Game {
            name,
            rule: Rule::Steam(id),
        });
    }
    let program = program_name(exec.split_whitespace().next()?.trim_matches('"'));
    // Launchers and wrappers would match far too much.
    if [
        "steam", "flatpak", "env", "sh", "bash", "wine", "lutris", "heroic",
    ]
    .contains(&program.as_str())
    {
        return None;
    }
    Some(Game {
        name,
        rule: Rule::Process(program),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(rule: Rule) -> Game {
        Game {
            name: "g".into(),
            rule,
        }
    }

    #[test]
    fn matches_the_right_process() {
        let wine = Process::new(
            "Z:\\Games\\Foo.exe\0-x",
            "Foo.exe",
            b"A=1\0SteamAppId=620\0",
        );
        let java = Process::new(
            "/usr/bin/java\0net.minecraft.client.main.Main",
            "java",
            b"SteamAppId=0\0",
        );
        let all = [wine, java];
        assert!(game(Rule::Steam(620)).is_running(&all));
        assert!(!game(Rule::Steam(0)).is_running(&all));
        assert!(game(Rule::Process("FOO".into())).is_running(&all));
        assert!(game(Rule::Process("net.minecraft".into())).is_running(&all));
        // Prism hides the main class, but the game's jar is still on the command line.
        let prism = Process::new(
            "/usr/bin/java\0-cp\0/l/com/mojang/minecraft/1.21/minecraft-1.21-client.jar\0org.prismlauncher.EntryPoint",
            "java",
            b"",
        );
        assert!(game(Rule::Process("minecraft".into())).is_running(&[prism]));
        assert!(!game(Rule::Process("fo".into())).is_running(&all));
        assert!(!game(Rule::Process("".into())).is_running(&all));
    }

    #[test]
    fn reads_steam_and_desktop_entries() {
        let acf = "\"AppState\"\n{\n\t\"appid\"\t\t\"620\"\n\t\"name\"\t\t\"Portal 2\"\n}";
        assert_eq!(
            steam_game(acf),
            Some(Game {
                name: "Portal 2".into(),
                rule: Rule::Steam(620)
            })
        );
        assert_eq!(steam_game(&acf.replace("Portal 2", "Proton 10.0")), None);
        let entry = "[Desktop Entry]\nName=Chess\nExec=/usr/bin/chess %U\nCategories=Game;\n[Desktop Action x]\nName=No";
        assert_eq!(
            desktop_game(entry),
            Some(Game {
                name: "Chess".into(),
                rule: Rule::Process("chess".into())
            })
        );
        assert_eq!(desktop_game(&entry.replace("Game;", "Office;")), None);
    }

    #[test]
    fn saved_format_round_trips() {
        for rule in [Rule::Steam(620), Rule::Process("foo".into())] {
            let json = serde_json::to_string(&game(rule.clone())).unwrap();
            assert_eq!(serde_json::from_str::<Game>(&json).unwrap(), game(rule));
        }
    }
}
