//! The language of the messages for people. English unless the user chose another one. Italian and
//! English are written side by side where they are used, the others are in `lang/*.json`, keyed by the
//! English text. One setting for the whole process: the app follows its interface and writes the choice
//! in the configuration folder, where the command line reads it.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En,
    It,
    Es,
    Fr,
    De,
    Nl,
}

impl Lang {
    pub const ALL: [Lang; 6] = [Lang::En, Lang::It, Lang::Es, Lang::Fr, Lang::De, Lang::Nl];

    /// The two letters of ISO 639-1.
    pub fn code(self) -> &'static str {
        ["en", "it", "es", "fr", "de", "nl"][self as usize]
    }

    pub fn from_code(code: &str) -> Option<Lang> {
        Lang::ALL.into_iter().find(|l| l.code() == code.trim())
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(Lang::En as u8);

pub fn current() -> Lang {
    Lang::ALL[CURRENT.load(Ordering::Relaxed) as usize]
}

pub fn set(lang: Lang) {
    CURRENT.store(lang as u8, Ordering::Relaxed);
}

/// Where the choice made in the app is kept.
fn saved_path(env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    crate::datasource::config_dir(env).map(|d| d.join("language"))
}

/// Keeps the choice for the next runs, of the command line too.
pub fn save(lang: Lang, env: &dyn Fn(&str) -> Option<String>) -> std::io::Result<()> {
    let Some(path) = saved_path(env) else { return Ok(()) };
    if std::fs::read_to_string(&path).is_ok_and(|s| Lang::from_code(&s) == Some(lang)) {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, format!("{}\n", lang.code()))
}

/// The language of the command line: `OPEN_SCHEMA_LANG`, else the one chosen in the app, else English.
pub fn load(env: &dyn Fn(&str) -> Option<String>) -> Lang {
    let asked = env("OPEN_SCHEMA_LANG").and_then(|l| Lang::from_code(&l));
    let saved = || std::fs::read_to_string(saved_path(env)?).ok().and_then(|l| Lang::from_code(&l));
    asked.or_else(saved).unwrap_or(Lang::En)
}

type Texts = HashMap<String, String>;

/// The texts of a language that is not written in the code.
fn texts(lang: Lang) -> Option<&'static Texts> {
    static ES: OnceLock<Texts> = OnceLock::new();
    static FR: OnceLock<Texts> = OnceLock::new();
    static DE: OnceLock<Texts> = OnceLock::new();
    static NL: OnceLock<Texts> = OnceLock::new();
    let (cell, json) = match lang {
        Lang::En | Lang::It => return None,
        Lang::Es => (&ES, include_str!("../lang/es.json")),
        Lang::Fr => (&FR, include_str!("../lang/fr.json")),
        Lang::De => (&DE, include_str!("../lang/de.json")),
        Lang::Nl => (&NL, include_str!("../lang/nl.json")),
    };
    Some(cell.get_or_init(|| serde_json::from_str(json).expect("lang/*.json is an object of texts")))
}

/// The text in the current language. A test checks that no translation is missing.
pub fn pick(it: &'static str, en: &'static str) -> &'static str {
    match current() {
        Lang::En => en,
        Lang::It => it,
        other => texts(other).and_then(|t| t.get(en)).map_or(en, String::as_str),
    }
}
