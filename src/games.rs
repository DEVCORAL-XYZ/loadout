//! Finds installed games and works out which one is running.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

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
    /// The ID Heroic gives a game from Epic, GOG, Amazon and so on.
    Heroic(String),
    /// The name of a game in Lutris.
    Lutris(String),
    /// Its ID, like "net.supertuxkart.SuperTuxKart".
    Flatpak(String),
    Process(String),
}

pub struct Process {
    steam: Option<u32>,
    heroic: Option<String>,
    lutris: Option<String>,
    flatpak: Option<String>,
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
            Rule::Heroic(id) => processes.iter().any(|p| p.heroic.as_ref() == Some(id)),
            Rule::Lutris(name) => processes.iter().any(|p| p.lutris.as_ref() == Some(name)),
            Rule::Flatpak(id) => processes.iter().any(|p| p.flatpak.as_ref() == Some(id)),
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
        let variable = |name: &str| {
            environ.split(|b| *b == 0).find_map(|v| {
                let value = v.strip_prefix(name.as_bytes())?.strip_prefix(b"=")?;
                std::str::from_utf8(value).ok()
            })
        };
        let steam = variable("SteamAppId")
            .and_then(|id| id.parse().ok())
            .filter(|id| *id != 0);
        let heroic = variable("HEROIC_APP_NAME").map(str::to_string);
        let flatpak = variable("FLATPAK_ID").map(str::to_string);
        // Lutris runs each game under a helper that carries the game's name.
        let lutris = cmdline
            .trim_end_matches('\0')
            .strip_prefix("lutris-wrapper: ")
            .map(|name| name.trim().to_string());
        let mut names = vec![program_name(cmdline.split('\0').next().unwrap_or_default())];
        if comm.len() < 15 {
            names.push(program_name(comm)); // the kernel cuts longer names short
        }
        // Java games all run as "java", so look for the game in the arguments.
        let java = names
            .iter()
            .any(|n| n == "java" || n == "javaw")
            .then(|| cmdline.to_lowercase());
        Process {
            steam,
            heroic,
            lutris,
            flatpak,
            names,
            java,
        }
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

/// Programs that are open and have this in their name.
pub fn running_programs(text: &str) -> Vec<Game> {
    let mut names: Vec<String> = running()
        .into_iter()
        .filter_map(|p| p.names.into_iter().next())
        .filter(|name| name.contains(text))
        .collect();
    names.sort();
    names.dedup();
    names.iter().map(|name| Game::from_program(name)).collect()
}

/// Steam, Heroic and Lutris libraries, plus anything the desktop lists as a game.
pub fn installed() -> Vec<Game> {
    let home = std::env::home_dir().unwrap_or_default();
    let mut games = vec![Game {
        name: "Minecraft (Java)".into(),
        rule: Rule::Process("minecraft".into()),
    }];
    for root in [
        ".local/share/Steam",
        ".steam/root", // where Debian's package points to its own folder
        ".var/app/com.valvesoftware.Steam/.local/share/Steam",
        "snap/steam/common/.local/share/Steam",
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
    for root in [
        ".config/heroic",
        ".var/app/com.heroicgameslauncher.hgl/config/heroic",
    ] {
        for library in HEROIC_LIBRARIES {
            let text = fs::read_to_string(home.join(root).join(library)).unwrap_or_default();
            games.extend(heroic_games(&text));
        }
    }
    for dir in [
        home.join(".local/share/applications"),
        "/usr/share/applications".into(),
        home.join(".local/share/flatpak/exports/share/applications"),
        "/var/lib/flatpak/exports/share/applications".into(),
    ] {
        games.extend(
            files(&dir, "desktop")
                .iter()
                .filter_map(|text| desktop_game(text)),
        );
    }
    games.extend(lutris_games(&lutris_list().unwrap_or_default()));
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

/// Epic, GOG, Amazon and games added by hand, inside Heroic's config folder.
const HEROIC_LIBRARIES: [&str; 4] = [
    "store_cache/legendary_library.json",
    "store_cache/gog_library.json",
    "store_cache/nile_library.json",
    "sideload_apps/library.json",
];

fn heroic_games(text: &str) -> Vec<Game> {
    let library: Value = serde_json::from_str(text).unwrap_or_default();
    // Which name the list has depends on the store.
    let games = library["library"]
        .as_array()
        .or(library["games"].as_array());
    games
        .into_iter()
        .flatten()
        .filter(|g| g["is_installed"] == true)
        .filter_map(|g| {
            Some(Game {
                name: g["title"].as_str()?.into(),
                rule: Rule::Heroic(g["app_name"].as_str()?.into()),
            })
        })
        .collect()
}

/// Asks Lutris itself, since its library is a database.
fn lutris_list() -> Option<String> {
    let output = Command::new("lutris")
        .args(["--list-games", "--installed", "--json"])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    String::from_utf8(output.stdout).ok()
}

fn lutris_games(text: &str) -> Vec<Game> {
    let list: Value = serde_json::from_str(text).unwrap_or_default();
    let names = list.as_array().into_iter().flatten();
    names
        .filter_map(|g| g["name"].as_str())
        .map(|name| Game {
            name: name.into(),
            rule: Rule::Lutris(name.into()),
        })
        .collect()
}

fn desktop_game(text: &str) -> Option<Game> {
    // There can be comments before this, and extra actions after it.
    let (_, main) = text.split_once("[Desktop Entry]")?;
    let main = main.split("\n[").next()?;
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
    if let Some(id) = get("X-Flatpak") {
        // These stay open around the game, which is found on its own.
        let launcher = [
            "com.valvesoftware.Steam",
            "net.lutris.Lutris",
            "com.heroicgameslauncher.hgl",
        ]
        .contains(&id);
        return (!launcher).then(|| Game {
            name,
            rule: Rule::Flatpak(id.into()),
        });
    }
    let path = match exec.strip_prefix('"') {
        Some(quoted) => quoted.split('"').next()?,
        None => exec.split_whitespace().next()?,
    };
    let program = program_name(path);
    // Launchers and wrappers would match far too much.
    if [
        "steam",
        "flatpak",
        "env",
        "sh",
        "bash",
        "wine",
        "lutris",
        "heroic",
        "java",
        "python",
        "python3",
        "xdg-open",
        "gamemoderun",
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
    fn reads_unusual_app_menu_entries() {
        let rule = |start: &str, exec: &str| {
            let entry = format!("{start}[Desktop Entry]\nName=A\nCategories=Game;\nExec={exec}\n");
            desktop_game(&entry).map(|g| g.rule)
        };
        let program = |name: &str| Some(Rule::Process(name.into()));
        assert_eq!(rule("#!/usr/bin/env xdg-open\n", "chess"), program("chess"));
        assert_eq!(rule("\n# Made by [us]\n", "chess"), program("chess"));
        assert_eq!(rule("", r#""/opt/My Game/run it" %U"#), program("run it"));
        // These would match every program that runs the same way.
        assert_eq!(rule("", "java -jar /opt/game.jar"), None);
        assert_eq!(rule("", "/usr/bin/python3 /opt/game.py"), None);
    }

    #[test]
    fn open_programs_can_be_found() {
        let ours = std::env::current_exe().unwrap();
        let ours = program_name(ours.to_str().unwrap());
        assert_eq!(running_programs(&ours), [Game::from_program(&ours)]);
        assert!(running_programs("no program has this name").is_empty());
    }

    #[test]
    fn flatpak_games_are_found_and_matched() {
        let entry = |id: &str| {
            format!(
                "[Desktop Entry]\nName=Kart\nCategories=Game;\n\
                 Exec=/usr/bin/flatpak run --command=kart {id}\nX-Flatpak={id}\n"
            )
        };
        assert!(desktop_game(&entry("net.lutris.Lutris")).is_none());
        let kart = desktop_game(&entry("net.example.Kart")).unwrap();
        assert_eq!(kart.rule, Rule::Flatpak("net.example.Kart".into()));
        let running = |env: &[u8]| kart.is_running(&[Process::new("kart\0", "kart", env)]);
        assert!(running(b"A=1\0FLATPAK_ID=net.example.Kart\0"));
        assert!(!running(b"FLATPAK_ID=net.example.Other\0"));
        assert!(!running(b""));
    }

    #[test]
    fn heroic_games_are_found_and_matched() {
        let epic = r#"{"library": [
            {"app_name": "Quail", "title": "Fake Epic Game", "is_installed": true},
            {"app_name": "Wren", "title": "Not installed", "is_installed": false},
            {"app_name": "Broken"}
        ]}"#;
        let expected = Game {
            name: "Fake Epic Game".into(),
            rule: Rule::Heroic("Quail".into()),
        };
        assert_eq!(heroic_games(epic), std::slice::from_ref(&expected));
        assert_eq!(heroic_games(&epic.replace("library", "games")), [expected]);
        assert!(heroic_games("not json").is_empty());

        let running = [Process::new(
            "/games/quail.exe",
            "quail.exe",
            b"SteamAppId=0\0HEROIC_APP_NAME=Quail\0",
        )];
        assert!(game(Rule::Heroic("Quail".into())).is_running(&running));
        assert!(!game(Rule::Heroic("Wren".into())).is_running(&running));
        assert!(!game(Rule::Steam(0)).is_running(&running));
    }

    #[test]
    fn lutris_games_are_found_and_matched() {
        let list = r#"[{"id": 1, "slug": "quake-ii", "name": "Quake II"}, {"id": 2}]"#;
        let quake = Game {
            name: "Quake II".into(),
            rule: Rule::Lutris("Quake II".into()),
        };
        assert_eq!(lutris_games(list), std::slice::from_ref(&quake));
        assert!(lutris_games("").is_empty());

        let running = Process::new("lutris-wrapper: Quake II\0\0\0", "lutris-wrapper:", b"");
        assert!(quake.is_running(&[running]));
        let lutris = Process::new("/usr/bin/lutris\0", "lutris", b"");
        assert!(!quake.is_running(&[lutris]));
    }

    #[test]
    fn saved_format_round_trips() {
        for rule in [
            Rule::Steam(620),
            Rule::Heroic("Quail".into()),
            Rule::Lutris("Quake II".into()),
            Rule::Process("foo".into()),
        ] {
            let json = serde_json::to_string(&game(rule.clone())).unwrap();
            assert_eq!(serde_json::from_str::<Game>(&json).unwrap(), game(rule));
        }
    }
}
