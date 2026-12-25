//! The language of the messages for people: Italian and English, written side by side where they
//! are used. One setting for the whole process: the app follows its interface, the command line
//! follows the locale.

use std::sync::atomic::{AtomicBool, Ordering};

static ENGLISH: AtomicBool = AtomicBool::new(false);

pub fn set_english(on: bool) {
    ENGLISH.store(on, Ordering::Relaxed);
}

/// Follows the locale, like other command line tools: Italian for `it…`, English for the rest.
pub fn from_env(var: impl Fn(&str) -> Option<String>) {
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|k| var(k).filter(|v| !v.is_empty()));
    set_english(!locale.is_some_and(|l| l.to_ascii_lowercase().starts_with("it")));
}

/// The text in the current language.
pub fn pick(it: &'static str, en: &'static str) -> &'static str {
    if ENGLISH.load(Ordering::Relaxed) { en } else { it }
}

pub fn english() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}

/// `format!` in the current language: `tr!("{n} righe", "{n} rows")`.
#[macro_export]
macro_rules! tr {
    ($it:literal, $en:literal $($args:tt)*) => {
        if $crate::lang::english() { format!($en $($args)*) } else { format!($it $($args)*) }
    };
}
