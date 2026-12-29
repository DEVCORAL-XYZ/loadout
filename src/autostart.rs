//! Starting with the desktop, through the standard autostart folder.

use anyhow::{Context, Result};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

fn file() -> PathBuf {
    crate::config::folder().join("autostart/loadout.desktop")
}

pub fn is_on() -> bool {
    // Desktops can switch an entry off by marking it hidden.
    fs::read_to_string(file()).is_ok_and(|text| !text.lines().any(|l| l == "Hidden=true"))
}

pub fn set(on: bool) -> Result<()> {
    let file = file();
    if on {
        let folder = file.parent().context("no autostart folder")?;
        fs::create_dir_all(folder)?;
        fs::write(&file, entry(&program()?))?;
    } else if let Err(e) = fs::remove_file(&file)
        && e.kind() != ErrorKind::NotFound
    {
        return Err(e.into());
    }
    Ok(())
}

fn program() -> Result<PathBuf> {
    // An AppImage runs from a temporary folder, but says where it really is.
    match std::env::var_os("APPIMAGE") {
        Some(path) => Ok(path.into()),
        None => Ok(std::env::current_exe()?),
    }
}

fn entry(program: &Path) -> String {
    // Quoted for the command, then again for the file, as the format asks for.
    let mut path = String::new();
    for c in program.to_string_lossy().chars() {
        match c {
            '\\' => path.push_str(r"\\\\"),
            '"' | '`' | '$' => path.extend([r"\\", &c.to_string()]),
            '%' => path.push_str("%%"),
            _ => path.push(c),
        }
    }
    format!(
        "[Desktop Entry]\nType=Application\nName=Loadout\nIcon=loadout\nExec=\"{path}\" --hidden\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_awkward_paths() {
        let exec = |path: &str| {
            let text = entry(Path::new(path));
            text.lines().last().unwrap().to_string()
        };
        assert_eq!(
            exec("/usr/bin/loadout"),
            r#"Exec="/usr/bin/loadout" --hidden"#
        );
        assert_eq!(exec("/a b/100%/$x"), r#"Exec="/a b/100%%/\\$x" --hidden"#);
    }
}
