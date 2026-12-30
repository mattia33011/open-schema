//! Datasource configuration (SPEC §5.1): `datasources.yaml`, `targets.yaml`, local ignores,
//! filters, roles and the Applica guard.

use open_schema_core::datasource::*;
use open_schema_core::model::QName;
use open_schema_core::project::Config;

const FULL: &str = "\
datasources:
- id: shop-dev
  name: Shop sviluppo
  host: localhost
  port: 5433
  database: shop
  user: app
  ssl: verify-full
  ssl_root_cert: /etc/ca.pem
  keyring: true
  ssh:
    host: bastion
    user: me
    port: 2222
  read_only: true
  ai_access: true
  role_map:
    app_owner: app_owner_dev
  ignore_owner: true
  ignore_grants: true
  include:
  - store.*
  exclude:
  - '*.tmp_*'
- id: prod
  host: db.example
  database: shop
  user: app
";

#[test]
fn full_file_round_trips() {
    let d = Datasources::parse(FULL).unwrap();
    assert_eq!(d.datasources.len(), 2);
    let a = d.get("shop-dev").unwrap();
    assert_eq!((a.port, a.ssl, a.keyring, a.read_only, a.ai_access), (5433, SslMode::VerifyFull, true, true, true));
    assert_eq!(a.ssh.as_ref().unwrap().port, Some(2222));
    assert_eq!(a.label(), "Shop sviluppo");
    let b = d.get("prod").unwrap();
    assert_eq!((b.port, b.ssl, b.dialect.as_str(), b.label()), (5432, SslMode::Prefer, "postgres", "prod"));
    assert!(!b.ai_access && !b.read_only && !b.keyring);
    assert_eq!(Datasources::parse(&d.to_yaml()).unwrap(), d);
    assert!(d.get("nope").is_none());
    assert_eq!(Datasources::parse("  \n").unwrap(), Datasources::default());
}

#[test]
fn invalid_files_are_rejected() {
    let base = "datasources:\n- id: a\n  host: h\n  database: d\n  user: u\n";
    for (bad, why) in [
        (base.replace("id: a", "id: ../x"), "id with a path"),
        (base.replace("id: a", "id: A"), "uppercase id"),
        (base.replace("id: a", "id: ''"), "empty id"),
        (base.replace("host: h", "host: -oProxyCommand=x"), "option-like host"),
        (base.replace("user: u", "user: 'a b'"), "space in user"),
        (base.replace("database: d", "database: ' '"), "blank database"),
        (base.to_string() + "  port: 0\n", "port 0"),
        (base.to_string() + "  dialect: mysql\n", "other dialect"),
        (base.to_string() + "  password: x\n", "unknown field (no passwords in the file)"),
        (base.to_string() + "  ssl: maybe\n", "bad ssl"),
        (base.to_string() + "  ssh: {host: '-x'}\n", "option-like ssh host"),
        (base.to_string() + "  ssh: {host: b, user: '-l'}\n", "option-like ssh user"),
        (base.to_string() + "  ssh: {host: b, port: 0}\n", "ssh port 0"),
        (base.to_string() + "  role_map: {a: ''}\n", "empty role"),
        (base.to_string() + base.trim_start_matches("datasources:\n"), "duplicate id"),
        ("other: 1\n".to_string(), "unknown top-level"),
    ] {
        assert!(Datasources::parse(&bad).is_err(), "{why}: {bad}");
    }
    assert!(valid_id(&"a".repeat(63)) && !valid_id(&"a".repeat(64)) && valid_id("0_a-b"));
}

#[test]
fn load_and_save_are_private_and_atomic() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("cfg/open-schema/datasources.yaml");
    assert_eq!(Datasources::load(&p).unwrap(), Datasources::default());
    let d = Datasources::parse(FULL).unwrap();
    d.save(&p).unwrap();
    assert_eq!(Datasources::load(&p).unwrap(), d);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
    }
    std::fs::write(&p, "datasources: [{id: X}]").unwrap();
    assert!(Datasources::load(&p).unwrap_err().contains("datasources.yaml"));
    let mut bad = d.clone();
    bad.datasources[0].id = "Bad".into();
    assert!(bad.save(&p).is_err());
    assert!(Datasources::load(dir.path()).is_err(), "a folder is not a file");
}

#[test]
fn config_folder_per_platform() {
    let env = |k: &str| match k {
        "HOME" => Some("/home/u".to_string()),
        "XDG_CONFIG_HOME" => Some("/xdg".to_string()),
        "APPDATA" => Some("C:/AppData".to_string()),
        _ => None,
    };
    let want = if cfg!(windows) {
        "C:/AppData/open-schema/datasources.yaml"
    } else if cfg!(target_os = "macos") {
        "/home/u/Library/Application Support/open-schema/datasources.yaml"
    } else {
        "/xdg/open-schema/datasources.yaml"
    };
    assert_eq!(datasources_path(&env).unwrap(), std::path::PathBuf::from(want));
    if cfg!(all(unix, not(target_os = "macos"))) {
        let home_only = |k: &str| (k == "HOME").then(|| "/home/u".to_string());
        assert_eq!(config_dir(&home_only).unwrap(), std::path::PathBuf::from("/home/u/.config/open-schema"));
        let empty_xdg = |k: &str| if k == "XDG_CONFIG_HOME" { Some(String::new()) } else { home_only(k) };
        assert_eq!(config_dir(&empty_xdg).unwrap(), std::path::PathBuf::from("/home/u/.config/open-schema"));
    }
    assert_eq!(config_dir(&|_| None), None);
}

#[test]
fn globs() {
    for (p, t, want) in [
        ("store.*", "store.order", true),
        ("store.*", "public.order", false),
        ("*", "", true),
        ("*.tmp_*", "public.tmp_x", true),
        ("*.tmp_*", "public.tmpx", false),
        ("?.a", "s.a", true),
        ("?.a", "ss.a", false),
        ("a*b*c", "aXbYbZc", true),
        ("*a", "*ba", true),
        ("a", "ab", false),
        ("ab", "a", false),
        ("a**", "a", true),
    ] {
        assert_eq!(glob_match(p, t), want, "{p} {t}");
    }
}

#[test]
fn filters_roles_and_env_var() {
    let mut d = Datasources::parse(FULL).unwrap().datasources.remove(0);
    assert!(included(&d, &QName::new("store", "order")));
    assert!(!included(&d, &QName::new("public", "user")));
    assert!(!included(&d, &QName::new("store", "tmp_x")));
    d.include.clear();
    assert!(included(&d, &QName::new("public", "user")));
    assert_eq!(role_to_db(&d, "app_owner"), "app_owner_dev");
    assert_eq!(role_to_db(&d, "other"), "other");
    assert_eq!(role_from_db(&d, "app_owner_dev"), "app_owner");
    assert_eq!(role_from_db(&d, "x"), "x");
    assert_eq!(password_env_var("shop-dev_2"), "OPEN_SCHEMA_PASSWORD_SHOP_DEV_2");
}

#[test]
fn apply_guard() {
    let mut d = Datasources::parse(FULL).unwrap().datasources.remove(0);
    assert!(check_apply(&d, false, "shop", None).unwrap_err().contains("read-only"));
    d.read_only = false;
    assert!(check_apply(&d, false, "shop", None).is_ok());
    assert!(check_apply(&d, true, "shop", None).unwrap_err().contains("shop"));
    assert!(check_apply(&d, true, "shop", Some("shop_")).is_err());
    assert!(check_apply(&d, true, "shop", Some("shop")).is_ok());
}

#[test]
fn targets_and_protection() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut t = Targets::load(root).unwrap();
    assert_eq!(t, Targets::default());
    t.set("dev", Some("a"));
    t.set("prod", Some("b"));
    t.set("test", Some("a")); // one environment per datasource
    t.save(root).unwrap();
    assert_eq!(std::fs::read_to_string(root.join(".open-schema/.gitignore")).unwrap(), "*\n");
    let t = Targets::load(root).unwrap();
    assert_eq!(t.env_of("a"), Some("test"));
    assert_eq!(t.env_of("c"), None);
    let cfg = Config::new("shop");
    assert!(!protected(&cfg, &t, "a"));
    assert!(protected(&cfg, &t, "b"), "prod is protected by default");
    assert!(protected(&cfg, &t, "c"), "no environment = protected");
    let mut t2 = t.clone();
    t2.set("test", Some("c"));
    t2.0.insert("gone".into(), "c".into());
    assert!(protected(&cfg, &Targets(t2.0.into_iter().filter(|(k, _)| k == "gone").collect()), "c"), "unknown environment = protected");
    let mut t3 = t.clone();
    t3.set("test", None);
    assert_eq!(t3.env_of("a"), None);
    assert!(Targets::parse("dev: ../x\n").is_err());
    assert!(Targets::parse("[1]").is_err());
    assert_eq!(Targets::parse("").unwrap(), Targets::default());
    std::fs::write(root.join(TARGETS_FILE), "dev: [").unwrap();
    assert!(Targets::load(root).is_err());
}

const TARGETS_FILE: &str = ".open-schema/targets.yaml";

#[test]
fn local_ignores() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    assert!(load_ignore(root, "a").unwrap().is_empty());
    add_ignore(root, "a", &["public.x".into(), "store.*".into()]).unwrap();
    add_ignore(root, "a", &["public.x".into()]).unwrap();
    assert_eq!(load_ignore(root, "a").unwrap(), ["public.x", "store.*"]);
    assert!(load_ignore(root, "../a").is_err());
    assert!(add_ignore(root, "../a", &[]).is_err());
    std::fs::write(root.join(".open-schema/ignore/b.yaml"), "").unwrap();
    assert!(load_ignore(root, "b").unwrap().is_empty());
    std::fs::write(root.join(".open-schema/ignore/b.yaml"), "{x: 1}").unwrap();
    assert!(load_ignore(root, "b").is_err());
}

#[test]
fn ambiguous_links_and_password_variables_are_rejected() {
    assert!(Targets::parse("dev: a\nprod: a\n").unwrap_err().contains("more than one environment"));
    let two = "datasources:\n- {id: shop-dev, host: h, database: d, user: u}\n- {id: shop_dev, host: h, database: d, user: u}\n";
    assert!(Datasources::parse(two).unwrap_err().contains("OPEN_SCHEMA_PASSWORD_SHOP_DEV"));
}

#[test]
fn unreadable_local_files_are_errors() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".open-schema/targets.yaml")).unwrap();
    std::fs::create_dir_all(dir.path().join(".open-schema/ignore/a.yaml")).unwrap();
    assert!(Targets::load(dir.path()).is_err());
    assert!(load_ignore(dir.path(), "a").is_err());
}

#[test]
fn pgpass_comments_targets_and_blank_ignores() {
    assert_eq!(pgpass::lookup("#*:*:*:*:commented\n*:*:*:*:real", "h", 1, "d", "u").as_deref(), Some("real"));
    let mut t = Targets::default();
    t.set("dev", Some("a"));
    t.set("prod", Some("b"));
    assert_eq!(t.env_of("a"), Some("dev"), "linking prod keeps dev");
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".open-schema/ignore")).unwrap();
    std::fs::write(dir.path().join(".open-schema/ignore/a.yaml"), "\n  \n").unwrap();
    assert!(load_ignore(dir.path(), "a").unwrap().is_empty());
}

#[test]
fn a_commented_line_never_matches() {
    assert_eq!(pgpass::lookup("#h:1:d:u:x\n", "#h", 1, "d", "u"), None);
}

const FILE: &str = "\
datasources:
- id: shop-local
  name: Shop
  dialect: sqlite
  path: ~/data/shop.db
  read_only: true
  ai_access: true
  include:
  - main.a*
  exclude:
  - main.ab
";

#[test]
fn a_file_has_a_path_and_nothing_of_a_server() {
    let all = Datasources::parse(FILE).unwrap();
    assert_eq!(all.to_yaml(), FILE);
    let ds = &all.datasources[0];
    assert_eq!(ds.file().unwrap(), std::env::home_dir().unwrap().join("data/shop.db"));

    let with = |line: &str| Datasources::parse(&FILE.replace("  read_only", &format!("  {line}\n  read_only"))).unwrap_err();
    for line in ["host: h", "port: 5432", "port: 1", "database: d", "user: u", "ssl: prefer", "ssl_root_cert: /ca", "keyring: false", "ssh: {host: b}", "role_map: {}", "ignore_owner: true", "ignore_grants: false"] {
        let field = line.split(':').next().unwrap();
        assert_eq!(with(line), format!("Datasource shop-local: {field} is not a field of SQLite databases"));
    }
    // The app sends every field.
    assert!(Datasource { port: 5432, ssl: SslMode::Prefer, ..ds.clone() }.validate().is_ok());
    assert!(Datasource { port: 1, ..ds.clone() }.validate().unwrap_err().contains("port"));
    assert!(Datasource { ignore_owner: true, ..ds.clone() }.validate().unwrap_err().contains("ignore_owner"));

    for (path, why) in [("shop.db", "must be absolute"), ("./shop.db", "must be absolute"), ("~shop.db", "must be absolute"), ("' '", "path is missing"), ("\"/a\\tb\"", "invalid path")] {
        let e = Datasources::parse(&FILE.replace("~/data/shop.db", path)).unwrap_err();
        assert!(e.contains(why), "{path}: {e}");
    }
    assert!(Datasource { path: None, ..ds.clone() }.file().unwrap_err().contains("path is missing"));
}

#[test]
fn a_server_has_no_path() {
    let e = Datasources::parse("datasources:\n- id: a\n  host: h\n  database: d\n  user: u\n  path: /a.db\n").unwrap_err();
    assert_eq!(e, "Datasource a: path is not a field of PostgreSQL databases");
    let server = Datasources::parse(FULL).unwrap();
    assert_eq!(server.datasources[0].file().unwrap_err(), "Datasource shop-dev: path is not a field of PostgreSQL databases");
    // What is missing is said by name.
    for field in ["host", "database", "user"] {
        let text = "datasources:\n- id: a\n  host: h\n  database: d\n  user: u\n".lines().filter(|l| !l.contains(&format!("{field}:"))).collect::<Vec<_>>().join("\n");
        assert_eq!(Datasources::parse(&text).unwrap_err(), format!("Datasource a: {field} is missing"));
    }
    // Written as before files existed.
    let text = "datasources:\n- id: a\n  dialect: postgres\n  host: h\n  port: 5432\n  database: '5'\n  user: u\n  ssl: prefer\n";
    assert_eq!(Datasources::parse(text).unwrap().to_yaml(), text);
}

#[test]
fn a_protected_file_is_confirmed_by_its_name() {
    let ds = Datasources::parse(&FILE.replace("  read_only: true\n", "")).unwrap().datasources.remove(0);
    assert!(check_apply(&ds, false, "shop.db", None).is_ok() && check_apply(&ds, true, "shop.db", Some("shop.db")).is_ok());
    for confirm in [None, Some("shop"), Some("Shop.db"), Some("~/data/shop.db")] {
        let e = check_apply(&ds, true, "shop.db", confirm).unwrap_err();
        assert!(e.contains("type the file name (shop.db)") && e.contains(&ds.file().unwrap().display().to_string()), "{e}");
    }
    assert!(check_apply(&Datasource { read_only: true, ..ds }, true, "shop.db", Some("shop.db")).unwrap_err().contains("read-only"));
}

#[test]
fn the_baseline_of_a_file_is_of_its_path() {
    use open_schema_core::compare::baseline::{Meta, Source};
    let ds = Datasources::parse(FILE).unwrap().datasources.remove(0);
    let meta = Meta { source: Some(Source::of(&ds)), ..Meta::default() };
    assert!(meta.is_of(&Datasource { name: "other".into(), ..ds.clone() }));
    assert!(!meta.is_of(&Datasource { path: Some("~/data/Shop.db".into()), ..ds }));
}

/// What the app sends for a file (`app/e2e/datasource.spec.ts`).
#[test]
fn a_file_from_the_app_is_valid() {
    let sent = r#"{"id":"books","name":"","dialect":"sqlite","read_only":false,"ai_access":false,"include":[],"exclude":[],"path":"~/new.db","host":"","port":5432,"database":"","user":"","ssl":"prefer","ssh":null}"#;
    let ds: Datasource = serde_json::from_str(sent).unwrap();
    ds.validate().unwrap();
    assert!(ds.file().unwrap().is_absolute());
}

#[test]
fn a_new_file_never_takes_the_place_of_another() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shop.db");
    create_file(&path).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"");
    std::fs::write(&path, "data").unwrap();
    assert!(create_file(&path).unwrap_err().contains("already exists"));
    assert_eq!(std::fs::read(&path).unwrap(), b"data");
    assert!(create_file(&dir.path().join("no/shop.db")).unwrap_err().contains("shop.db"));
}

#[test]
fn environments_are_edited_with_their_links() {
    use open_schema_core::datasource::{edit_environments, EnvEdit};
    use open_schema_core::project::Environment;
    let env = |name: &str, protected| Environment { name: name.into(), color: None, protected };
    let edit = |name: &str, protected, ds: Option<&str>| EnvEdit { name: name.into(), color: None, protected, datasource: ds.map(String::from) };
    let now = [env("dev", false), env("prod", true)];
    let links = Targets::parse("dev: d1\nprod: p1\nold: o1\n").unwrap();
    // One renamed, one gone, one new; the datasource of the one that is gone goes to the new one.
    let (envs, targets) = edit_environments(&now, &links, vec![edit(" local ", false, Some("d1")), edit("live", true, Some("p1")), edit("empty", false, None)]).unwrap();
    assert_eq!(envs, [env("local", false), env("live", true), env("empty", false)]);
    assert_eq!(targets, Targets::parse("local: d1\nlive: p1\nold: o1\n").unwrap());
    // Two that exchange their datasources.
    let (_, targets) = edit_environments(&now, &links, vec![edit("dev", false, Some("p1")), edit("prod", true, Some("d1"))]).unwrap();
    assert_eq!(targets, Targets::parse("dev: p1\nprod: d1\nold: o1\n").unwrap());
    for (edits, why) in [
        (vec![], "at least one"),
        (vec![edit("  ", false, None)], "needs a name"),
        (vec![edit("dev", false, None), edit("dev ", false, None)], "named dev"),
        (vec![edit("dev", false, Some("d1")), edit("prod", false, Some("d1"))], "more than one"),
        (vec![edit("dev", false, Some("../x"))], "Invalid datasource id"),
    ] {
        let e = edit_environments(&now, &links, edits).unwrap_err();
        assert!(e.contains(why), "{e}");
    }
}

#[test]
fn environments_are_saved_in_the_project_file_and_nowhere_else() {
    use open_schema_core::project::{Environment, Project};
    use open_schema_core::session::Session;
    let dir = tempfile::tempdir().unwrap();
    Project::create(dir.path(), "shop").unwrap();
    let file = dir.path().join("open-schema.yaml");
    std::fs::write(&file, "name: shop # ours\n").unwrap();
    let mut s = Session::new(Project::open(dir.path()).unwrap());
    // The default ones are not written when nothing changes.
    let mut envs = s.project.config.environments();
    s.set_environments(envs.clone()).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "name: shop # ours\n");
    envs[0].protected = true;
    s.set_environments(envs.clone()).unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.starts_with("name: shop # ours\nenvironments:\n- name: dev\n"), "{text}");
    assert_eq!(Project::open(dir.path()).unwrap().config.environments(), envs);
    // Changed outside meanwhile: the file and the environments stay.
    std::fs::write(&file, "name: other\n").unwrap();
    let e = s.set_environments(vec![Environment { name: "x".into(), color: None, protected: false }]).unwrap_err();
    assert!(e.contains("open-schema.yaml"), "{e}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "name: other\n");
    assert_eq!(s.project.config.environments(), envs);
}
