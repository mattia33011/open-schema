//! The messages in both languages. One test in its own process: the language is one for all.

use open_schema_core::{lang, tr};

#[test]
fn messages_follow_the_language() {
    assert!(!lang::english(), "Italian unless something chooses");
    let env = |pairs: &'static [(&'static str, &'static str)]| move |k: &str| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string());
    lang::from_env(env(&[("LANG", "en_US.UTF-8")]));
    assert!(lang::english());
    lang::from_env(env(&[("LC_ALL", ""), ("LANG", "it_IT.UTF-8")]));
    assert!(!lang::english(), "an empty variable does not count");
    lang::from_env(env(&[("LC_ALL", "C"), ("LANG", "it_IT.UTF-8")]));
    assert!(lang::english(), "LC_ALL comes first");
    lang::from_env(|_| None);
    assert!(lang::english());

    let n = 3;
    let run = |args: &[&str]| {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let (mut out, mut err) = (vec![], vec![]);
        open_schema_cli::run(&args, std::path::Path::new("/"), &mut out, &mut err);
        String::from_utf8(err).unwrap()
    };
    assert_eq!(tr!("{n} righe di {}", "{n} rows of {}", "a"), "3 rows of a");
    assert!(run(&["frobnicate"]).contains("unknown command"));
    lang::set_english(false);
    assert_eq!(tr!("{n} righe di {}", "{n} rows of {}", "a"), "3 righe di a");
    assert!(run(&["frobnicate"]).contains("comando sconosciuto"));
}
