//! What the app shows of an Apply, taken from a real file: the end-to-end tests of the app read the same
//! (`app/src/e2e/sqlite_apply.json`, written again with `UPDATE=1`).

use open_schema_core::compare::sync::SyncChoice;
use open_schema_core::datasource::Datasources;
use open_schema_core::dialect::Dialect;
use open_schema_core::lang::{set, Lang};
use open_schema_core::plan::{script, PlanOptions};
use open_schema_core::project::Project;
use open_schema_db::flow::{build_plan, finish_sync, read_table, run_apply, run_compare, Target};
use open_schema_db::secret::{Keyring, Secrets};
use open_schema_sqlite::Sqlite;
use rusqlite::Connection;

struct None_;

impl Keyring for None_ {
    fn get(&self, _: &str) -> Result<Option<String>, String> {
        Ok(None)
    }
    fn set(&self, _: &str, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn delete(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
}

const BEFORE: &str = r#"
CREATE TABLE customer (
  id INTEGER PRIMARY KEY, -- the number on the card
  email TEXT,
  phone TEXT, -- only for couriers
  points TEXT
);
CREATE TABLE "order" (id INTEGER PRIMARY KEY, customer_id INTEGER);
"#;

const AFTER: &str = r#"
CREATE TABLE customer (
  id INTEGER PRIMARY KEY,
  email TEXT NOT NULL,
  points INTEGER
);
CREATE TABLE "order" (id INTEGER PRIMARY KEY, customer_id INTEGER, note TEXT);
CREATE TABLE coupon (code TEXT PRIMARY KEY);
"#;

/// One test alone in this file: the language is one for the whole process.
#[tokio::test]
async fn the_app_is_tested_on_a_real_plan() {
    set(Lang::It);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shop.db");
    let rows = "INSERT INTO customer VALUES (1, 'a@x.example', '555', '10'), (2, NULL, NULL, '20'), (3, NULL, '556', NULL);";
    Connection::open(&path).unwrap().execute_batch(&format!("{BEFORE}{rows}")).unwrap();
    let root = dir.path().join("project");
    Project::create_for(Dialect::Sqlite, &root, "shop").unwrap();
    let write = |sql: &str| {
        std::fs::create_dir_all(root.join("schema/main")).unwrap();
        std::fs::write(root.join("schema/main/all.sql"), sql).unwrap();
        Project::open(&root).unwrap()
    };
    let ds = Datasources::parse(&format!("datasources:\n- id: shop\n  dialect: sqlite\n  path: '{}'\n", path.display())).unwrap().datasources.remove(0);
    let target = || Target { ds: ds.clone(), env: None, protected: false };
    let secrets = Secrets { keyring: &None_, pgpass: None, env: &|_| None };

    let same = write(BEFORE);
    let (_, first) = run_compare(&Sqlite, &same, target(), &secrets).await.unwrap();
    assert!(first.cmp.first && first.commented.len() == 1, "{:?}", first.commented);
    finish_sync(&same, &first, &SyncChoice::default()).unwrap();

    let project = write(AFTER);
    let (mut conn, c) = run_compare(&Sqlite, &project, target(), &secrets).await.unwrap();
    let all: Vec<String> = c.cmp.changes.iter().map(|x| x.id.clone()).collect();
    let without = |out: &[&str]| all.iter().filter(|i| !out.contains(&i.as_str())).cloned().collect::<Vec<_>>();
    let (email, phone, points) = ("column:main.customer.email", "column:main.customer.phone", "column:main.customer.points");
    let o = PlanOptions::default();
    let (mut plans, mut last) = (serde_json::Map::new(), None);
    for selected in [all.clone(), without(&[phone]), without(&[email]), without(&[email, phone])] {
        let p = build_plan(&mut conn, &project, &c, &selected, &o).await.unwrap();
        let [r] = p.rebuilds.as_slice() else { panic!("{:?}", p.rebuilds) };
        assert_eq!((r.rows, r.comments, p.backup), (Some(3), 2, true));
        assert_eq!(r.because, [points], "the others alone are changed in place");
        assert_eq!(r.loses, if selected.iter().any(|i| i == phone) { vec![phone] } else { vec![] });
        for k in &p.checks {
            assert!(selected.contains(&k.item), "{} {selected:?}", k.item);
            let read = read_table(&Sqlite, &ds, &secrets, &k.table, &k.filter, 100).await.unwrap();
            assert_eq!(Some(read.rows.len() as i64), k.rows, "the rows of the message are the ones that are opened: {}", k.filter);
        }
        assert_eq!(p.blocked().len(), usize::from(selected.iter().any(|i| i == email)));
        let text = script(&p, "shop → shop.db", &o);
        let mut key = selected;
        key.sort();
        plans.insert(key.join(" "), serde_json::json!({ "plan": p, "script": text }));
        last = Some(p);
    }

    let mut done = run_apply(&conn, &project, &c, &last.unwrap(), &o, None).await.unwrap();
    assert!(done.ok, "{done:?}");
    // What changes at every run.
    done.backup = Some("/data/shop.backup-2026-12-30-101500.db".into());
    done.ms = 1900;
    done.steps.iter_mut().for_each(|s| s.ms = 1);
    done.verifications.iter_mut().for_each(|v| v.ms = 1);
    let found = serde_json::json!({ "changes": c.cmp.changes, "plans": plans, "outcome": done });
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../../app/src/e2e/sqlite_apply.json");
    if std::env::var_os("UPDATE").is_some() {
        std::fs::write(file, serde_json::to_string_pretty(&found).unwrap() + "\n").unwrap();
    }
    // Not the texts: the order of the keys depends on what else is compiled.
    let kept: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    assert!(kept == found, "app/src/e2e/sqlite_apply.json is out of date: UPDATE=1 cargo test -p open-schema-sqlite --test app");
}
