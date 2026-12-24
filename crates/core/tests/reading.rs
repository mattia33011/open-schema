use open_schema_core::model::QName;
use open_schema_core::reading::{current, note, now, FILE, HOLD_MS};
use std::collections::BTreeMap;
use std::fs;

fn names(m: &BTreeMap<String, u64>) -> Vec<&str> {
    m.keys().map(String::as_str).collect()
}

#[test]
fn tables_are_kept_for_a_while_and_then_forgotten() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (QName::new("public", "a"), QName::new("public", "b"));
    // The app never opened this Project: nothing is created.
    note(dir.path(), [&a], 1_000_000);
    assert!(!dir.path().join(".open-schema").exists());

    fs::create_dir(dir.path().join(".open-schema")).unwrap();
    note(dir.path(), [], 1_000_000);
    assert!(!dir.path().join(FILE).exists());
    note(dir.path(), [&a], 1_000_000);
    note(dir.path(), [&b], 1_003_000);
    let c = current(dir.path(), 1_003_000);
    assert_eq!(c, BTreeMap::from([("public.a".into(), HOLD_MS - 3000), ("public.b".into(), HOLD_MS)]));
    assert_eq!(names(&current(dir.path(), 1_000_000 + HOLD_MS)), ["public.b"]);
    note(dir.path(), [&a], 1_100_000); // the old ones leave the file too
    assert!(!fs::read_to_string(dir.path().join(FILE)).unwrap().contains("public.b"));
    assert_eq!(fs::read_dir(dir.path().join(".open-schema")).unwrap().count(), 1, "no temporary file left");
}

#[test]
fn a_damaged_file_or_a_wrong_clock_is_nothing() {
    let dir = tempfile::tempdir().unwrap();
    assert!(current(dir.path(), now()).is_empty());
    fs::create_dir(dir.path().join(".open-schema")).unwrap();
    for text in ["", "[1]", "{\"public.a\": \"x\"}", "{\"public.a\": 99999999999999}"] {
        fs::write(dir.path().join(FILE), text).unwrap();
        assert!(current(dir.path(), now()).is_empty(), "{text}");
    }
}

#[test]
fn several_reads_at_once_all_count() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join(".open-schema")).unwrap();
    std::thread::scope(|s| {
        for i in 0..8 {
            let root = dir.path();
            s.spawn(move || note(root, [&QName::new("public", format!("t{i}"))], 1_000_000));
        }
    });
    assert_eq!(current(dir.path(), 1_000_000).len(), 8);
}

#[cfg(unix)]
#[test]
fn a_link_in_the_folder_is_replaced_not_followed() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join(".open-schema")).unwrap();
    let other = dir.path().join("precious.txt");
    fs::write(&other, "keep").unwrap();
    std::os::unix::fs::symlink(&other, dir.path().join(FILE)).unwrap();
    note(dir.path(), [&QName::new("public", "a")], 1_000_000);
    assert_eq!(fs::read_to_string(other).unwrap(), "keep");
    assert_eq!(names(&current(dir.path(), 1_000_000)), ["public.a"]);
}
