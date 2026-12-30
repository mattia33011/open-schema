//! The messages in every language. In its own process, and only one test changes the language: it is one for all.

use open_schema_cli::guide::analyze_prompt;
use open_schema_core::lang::{self, Lang};
use open_schema_core::tr;

#[test]
fn messages_follow_the_language() {
    assert_eq!(lang::current(), Lang::En, "English unless something chooses");
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_str().unwrap().to_string();
    let env = |asked: &str| {
        let (home, asked) = (home.clone(), asked.to_string());
        move |k: &str| match k {
            "HOME" | "XDG_CONFIG_HOME" | "APPDATA" => Some(home.clone()),
            "OPEN_SCHEMA_LANG" => Some(asked.clone()),
            // The language of the system does not count.
            "LANG" | "LC_ALL" => Some("it_IT.UTF-8".into()),
            _ => None,
        }
    };
    assert_eq!(lang::load(&env("")), Lang::En);
    assert_eq!(lang::load(&|_| None), Lang::En);
    lang::save(Lang::De, &|_| None).unwrap();
    assert_eq!(lang::load(&env("")), Lang::En, "without a home folder nothing is written");
    for l in Lang::ALL {
        lang::save(l, &env("")).unwrap();
        lang::save(l, &env("")).unwrap();
        assert_eq!(lang::load(&env("")), l, "the choice is kept");
        assert_eq!(lang::load(&env("xx")), l, "an unknown language does not count");
        assert_eq!(Lang::from_code(l.code()), Some(l));
    }
    assert_eq!(lang::load(&env("fr")), Lang::Fr, "the variable comes first");

    let n = 3;
    let unknown = || {
        let (mut out, mut err) = (vec![], vec![]);
        open_schema_cli::run(&["frobnicate".into()], std::path::Path::new("/"), &mut out, &mut err);
        String::from_utf8(err).unwrap()
    };
    for (l, rows, command, report) in [
        (Lang::En, " · 3 rows", "unknown command", "English"),
        (Lang::It, " · 3 righe", "comando sconosciuto", "Italian"),
        (Lang::Es, " · 3 filas", "comando desconocido", "Spanish"),
        (Lang::Fr, " · 3 lignes", "commande inconnue", "French"),
        (Lang::De, " · 3 Zeilen", "unbekannter Befehl", "German"),
        (Lang::Nl, " · 3 rijen", "onbekend commando", "Dutch"),
    ] {
        lang::set(l);
        assert_eq!(tr!(" · {r} righe", " · {r} rows", r = n), rows);
        assert!(unknown().contains(command), "{l:?}: {}", unknown());
        assert!(analyze_prompt(&[]).ends_with(&format!(" Write the report in {report}.")), "{l:?}");
    }
}

/// `tr!` checks its texts when it compiles; the ones of `pick` are checked here, and no text is left
/// in the dictionaries after its last use.
#[test]
fn every_text_has_its_translations() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut source = String::new();
    let mut dirs: Vec<_> = ["crates/core/src", "crates/db/src", "crates/pg/src", "crates/sqlite/src", "crates/drivers/src", "crates/cli/src", "app/src-tauri/src"].iter().map(|d| root.join(d)).collect();
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                dirs.push(p);
            } else if p.extension().is_some_and(|e| e == "rs") {
                source.push_str(&std::fs::read_to_string(p).unwrap());
            }
        }
    }
    let mut picked = vec![];
    for (at, _) in source.match_indices("pick(") {
        let texts: Vec<&str> = source[at + 5..].trim_start().splitn(5, '"').collect();
        if let ["", _, sep, en, _] = texts[..]
            && sep.trim() == ","
        {
            picked.push(en.to_string());
        }
    }
    picked.extend(open_schema_cli::setup::AGENTS.iter().map(|a| a.steps_en.to_string()));
    assert!(picked.len() > 150, "the texts are found: {}", picked.len());
    for l in ["es", "fr", "de", "nl"] {
        let json = std::fs::read_to_string(root.join(format!("crates/core/lang/{l}.json"))).unwrap();
        let texts: std::collections::BTreeMap<String, String> = serde_json::from_str(&json).unwrap();
        let missing: Vec<_> = picked.iter().filter(|t| !texts.contains_key(*t)).collect();
        assert!(missing.is_empty(), "{l}: not translated {missing:?}");
        let written = |t: &str| source.contains(&format!("\"{}\"", t.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n")));
        let unused: Vec<_> = texts.keys().filter(|t| !written(t)).collect();
        assert!(unused.is_empty(), "{l}: no longer used {unused:?}");
    }
}
