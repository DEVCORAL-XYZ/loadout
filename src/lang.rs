//! The words on screen, in the language of the desktop.
//!
//! The window looks its own words up in the same files, see `build.rs`. What Loadout says
//! in a terminal stays in English.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::LazyLock;

macro_rules! language {
    ($name:literal) => {
        (
            $name,
            include_str!(concat!("../lang/", $name, "/LC_MESSAGES/loadout.po")),
        )
    };
}

/// Folder names and files. A new one only has to be added here.
const LANGUAGES: [(&str, &str); 4] = [
    language!("de"),
    language!("es"),
    language!("fr"),
    language!("pt_BR"),
];

type Words = HashMap<String, String>;

/// `None` when it's English.
static CHOSEN: LazyLock<Option<(&str, Words)>> = LazyLock::new(|| {
    if cfg!(test) {
        return None; // the tests look for the English words
    }
    // The first one that's set counts, as for every other program.
    let mut settings = ["LC_ALL", "LC_MESSAGES", "LANG"].into_iter();
    let locale = settings.find_map(|name| std::env::var(name).ok().filter(|v| !v.is_empty()))?;
    let (name, file) = pick(&locale)?;
    Some((name, read(file)))
});

/// The language for a locale such as "de_AT.UTF-8", in whichever variety there is.
fn pick(locale: &str) -> Option<(&'static str, &'static str)> {
    let code = |name: &str| name.split(['_', '.', '@']).next().map(str::to_lowercase);
    LANGUAGES
        .into_iter()
        .find(|(name, _)| code(name) == code(locale))
}

/// Reads a .po file with every text on a single line, as ours are.
fn read(file: &str) -> Words {
    let text = |line: &str, start| {
        let quoted = line.strip_prefix(start)?.trim();
        serde_json::from_str::<String>(quoted).ok() // quoted and escaped the same way
    };
    let mut words = Words::new();
    let mut original = None;
    for line in file.lines() {
        if let Some(id) = text(line, "msgid") {
            original = Some(id);
        } else if let Some(translation) = text(line, "msgstr")
            && let Some(id) = original.take()
            && !id.is_empty()
            && !translation.is_empty()
        {
            words.insert(id, translation);
        }
    }
    words
}

/// Has the window use the same language. Only works once it exists.
pub fn apply_to_window() {
    let name = CHOSEN.as_ref().map_or("", |(name, _)| name);
    let _ = slint::select_bundled_translation(name); // English if that fails
}

pub fn tr(text: &'static str) -> &'static str {
    let chosen = CHOSEN.as_ref();
    chosen
        .and_then(|(_, words)| words.get(text))
        .map_or(text, |t| t)
}

/// Translates it, then puts the values where it says `{}`, or `{0}` and `{1}`.
pub fn fill(text: &'static str, values: &[&dyn Display]) -> String {
    put_in(tr(text), values)
}

fn put_in(text: &str, values: &[&dyn Display]) -> String {
    let mut parts = text.split('{');
    let mut result = parts.next().unwrap_or_default().to_string();
    for (i, part) in parts.enumerate() {
        let (number, rest) = part.split_once('}').unwrap_or(("", part));
        if let Some(value) = values.get(number.parse().unwrap_or(i)) {
            result += &value.to_string();
        }
        result += rest;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::path::Path;

    /// Every text that's handed to one of these in the files of a folder.
    fn used(folder: &str, calls: &[&str]) -> BTreeSet<String> {
        let mut found = BTreeSet::new();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(folder);
        for file in std::fs::read_dir(root).unwrap() {
            let path = file.unwrap().path();
            if path.is_dir() || path.ends_with("lang.rs") {
                continue;
            }
            let source = std::fs::read_to_string(path).unwrap_or_default();
            for call in calls {
                for after in source.split(call).skip(1) {
                    let after = after.trim_start();
                    let mut texts = serde_json::Deserializer::from_str(after).into_iter::<String>();
                    found.extend(texts.next().and_then(Result::ok));
                }
            }
        }
        found
    }

    #[test]
    fn every_text_is_translated() {
        let mut texts = used("ui", &["@tr("]);
        texts.extend(used("src", &[" tr(", "(tr(", "fill("]));
        assert!(texts.len() > 100);
        for (name, file) in LANGUAGES {
            let words = read(file);
            let known: BTreeSet<_> = words.keys().cloned().collect();
            let missing: Vec<_> = texts.difference(&known).collect();
            let unused: Vec<_> = known.difference(&texts).collect();
            assert!(missing.is_empty(), "{name} lacks {missing:?}");
            assert!(unused.is_empty(), "{name} has leftovers: {unused:?}");
            for (text, translation) in &words {
                let gaps = |t: &str| {
                    let mut gaps: Vec<_> = t
                        .split('{')
                        .skip(1)
                        .map(|p| p.split('}').next().map(str::to_string))
                        .collect();
                    gaps.sort();
                    gaps
                };
                let same = text.contains("{}") || gaps(text) == gaps(translation);
                let as_many = gaps(text).len() == gaps(translation).len();
                assert!(same && as_many, "{name}: {translation}");
            }
        }
    }

    #[test]
    fn the_language_follows_the_locale() {
        let name = |locale| pick(locale).map(|(name, _)| name);
        assert_eq!(name("de_AT.UTF-8"), Some("de"));
        assert_eq!(name("es"), Some("es"));
        assert_eq!(name("fr_CA@euro"), Some("fr"));
        assert_eq!(name("pt_PT.UTF-8"), Some("pt_BR"));
        for english in ["en_GB.UTF-8", "C.UTF-8", "POSIX", "nl_NL.UTF-8"] {
            assert_eq!(name(english), None);
        }
    }

    #[test]
    fn values_go_where_the_translation_wants_them() {
        assert_eq!(put_in("{} of {}", &[&1, &"{0}"]), "1 of {0}");
        assert_eq!(put_in("{1}: {0}!", &[&"a", &"b"]), "b: a!");
        assert_eq!(put_in("nothing", &[]), "nothing");
    }
}
