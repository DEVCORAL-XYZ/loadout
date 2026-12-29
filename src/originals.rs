//! Remembers how devices were set before we changed them, on disk. Headsets keep
//! their settings, so without this a crash would make our changes permanent.

use crate::hidpp::Setting;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Original {
    pub values: BTreeMap<Setting, u16>,
    pub equalizer: Option<Vec<i8>>,
    /// From `Device::others_lighting`.
    pub lighting: Option<Vec<Vec<u8>>>,
}

/// What still has to be put back, by device name.
pub type Originals = BTreeMap<String, Original>;

fn path() -> PathBuf {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute());
    base.unwrap_or_else(|| {
        std::env::home_dir()
            .unwrap_or_default()
            .join(".local/state")
    })
    .join("loadout/originals.json")
}

pub fn load() -> Originals {
    let text = fs::read_to_string(path()).unwrap_or_default();
    serde_json::from_str(&text).unwrap_or_default()
}

pub fn save(originals: &Originals) -> Result<()> {
    let path = path();
    fs::create_dir_all(path.parent().context("no state folder")?)?;
    let partial = path.with_extension("json.new");
    fs::write(&partial, serde_json::to_string_pretty(originals)?)?;
    fs::rename(partial, path)?;
    Ok(())
}
