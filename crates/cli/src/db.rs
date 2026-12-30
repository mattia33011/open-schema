//! `sync`, `diff`, `plan`, `apply` against the datasource of a Project environment (SPEC §8.2).
//! Exit codes: 0 ok · 1 something found (drift, conflicts left) · 2 wrong usage or refused (read
//! only, confirmation missing, destructive steps without `--allow-destructive`) · 3 connection or
//! runtime error.

use open_schema_core::compare::sync::{sync_ops, SyncChoice};
use open_schema_core::compare::{Change, Comparison, Side};
use open_schema_core::datasource::{check_apply, datasources_path, Datasources};
use open_schema_core::plan::{script, Plan, PlanOptions};
use open_schema_core::project::Project;
use open_schema_core::session::{Op, Session};
use open_schema_db::apply::{log, Outcome};
use open_schema_db::flow::{build_plan, by_env, finish_sync, run_apply, run_compare, uncommitted, Compared};
use open_schema_db::secret::{pgpass_path, OsKeyring, Secrets};
use std::io::{BufRead, IsTerminal, Write};
use std::path::Path;

pub struct DbArgs<'a> {
    pub env: Option<&'a str>,
    pub json: bool,
    pub confirm: Option<&'a str>,
    pub allow_destructive: bool,
    pub options: PlanOptions,
}

type R = Result<i32, (i32, String)>;

fn io(e: std::io::Error) -> (i32, String) {
    (3, e.to_string())
}

/// Items Applica takes by default: Project-side and first-contact differences, not conflicts,
/// guesses from the database or blocked items; on first contact, never what only the database has
/// (applying it would drop it), nor what may be the same: see [`left_out`].
pub fn default_apply(cmp: &Comparison) -> Vec<String> {
    let only_db = |c: &Change| c.side == Side::TwoWay && c.project.is_none();
    cmp.changes.iter().filter(|c| matches!(c.side, Side::Project | Side::TwoWay) && !only_db(c) && c.blocked.is_none() && !c.maybe_same && !c.rename.as_ref().is_some_and(|r| r.proposed)).map(|c| c.id.clone()).collect()
}

/// What may be the same in the database, with the reason why Applica leaves them out.
pub fn left_out(cmp: &Comparison) -> Vec<(String, String)> {
    let why = open_schema_core::lang::pick("Può essere la stessa, scritta dal database a modo suo: confrontala nell'app", "It may be the same one, written by the database in its own way: compare it in the app");
    cmp.changes.iter().filter(|c| c.maybe_same).map(|c| (c.id.clone(), why.to_string())).collect()
}

/// Items Sync takes by default: database-side changes; on the first Sync, removals are left out.
pub fn default_sync(cmp: &Comparison) -> Vec<String> {
    let removal = |c: &Change| c.db.is_none();
    cmp.changes.iter().filter(|c| c.side == Side::Db || (c.side == Side::TwoWay && !removal(c))).map(|c| c.id.clone()).collect()
}

fn sign(c: &Change) -> &'static str {
    match (&c.project, &c.db) {
        (None, Some(_)) => "+db",
        (Some(_), None) => "-db",
        _ => "~",
    }
}

fn side(s: Side) -> &'static str {
    match s {
        Side::Project => open_schema_core::lang::pick("Progetto", "Project"),
        Side::Db => "database",
        Side::Conflict => open_schema_core::lang::pick("CONFLITTO", "CONFLICT"),
        Side::TwoWay => open_schema_core::lang::pick("da allineare", "to align"),
    }
}

fn print_changes(out: &mut dyn Write, c: &Compared) -> std::io::Result<()> {
    writeln!(out, "{}", open_schema_core::tr!("{} ({}, {} {}): {} differenze", "{} ({}, {} {}): {} differences", c.target.ds.label(), c.database, c.target.ds.dialect.label(), c.version, c.cmp.changes.len()))?;
    for w in &c.warnings {
        writeln!(out, "{}", open_schema_core::tr!("avviso: {w}", "warning: {w}"))?;
    }
    for ch in &c.cmp.changes {
        let rename = ch.rename.as_ref().map(|r| open_schema_core::tr!(" (rename da {}{})", " (renamed from {}{})", r.from, if r.proposed { "?" } else { "" })).unwrap_or_default();
        let same = if ch.maybe_same { open_schema_core::lang::pick(" (può essere la stessa)", " (may be the same)") } else { "" };
        writeln!(out, "{:<4} {:<12} {}{rename}{same}", sign(ch), side(ch.side), ch.id)?;
    }
    Ok(())
}

pub fn run(cmd: &str, root: &Path, a: &DbArgs, env: &(dyn Fn(&str) -> Option<String> + Sync), out: &mut dyn Write) -> R {
    let env_name = a.env.ok_or((2, open_schema_core::tr!("{cmd} vuole --env <ambiente>", "{cmd} needs --env <environment>")))?;
    let path = datasources_path(env).ok_or((3, open_schema_core::lang::pick("Cartella di configurazione dell'utente non trovata", "User configuration folder not found").to_string()))?;
    let all = Datasources::load(&path).map_err(|e| (3, e))?;
    let project = Project::open(root).map_err(|e| (3, e))?;
    let target = by_env(&project, &all, env_name).map_err(|e| (2, e))?;
    let driver = open_schema_drivers::driver(target.ds.dialect).map_err(|e| (3, e))?;
    let keyring = OsKeyring;
    let secrets = Secrets { keyring: &keyring, pgpass: pgpass_path(env), env };
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| (3, e.to_string()))?;
    rt.block_on(async {
        let (mut conn, mut c) = run_compare(driver, &project, target, &secrets).await.map_err(|e| (3, e))?;
        let dirty = uncommitted(root);
        if c.target.protected && !dirty.is_empty() && matches!(cmd, "plan" | "apply") {
            c.warnings.push(open_schema_core::tr!("Modifiche non committate nel Progetto: {}", "Uncommitted changes in the Project: {}", dirty.join(", ")));
        }
        match cmd {
            "diff" => {
                if a.json {
                    let v = serde_json::json!({ "database": c.database, "version": c.version, "warnings": c.warnings, "comparison": c.cmp });
                    writeln!(out, "{v}").map_err(io)?;
                } else {
                    print_changes(out, &c).map_err(io)?;
                }
                Ok(i32::from(!c.cmp.changes.is_empty()))
            }
            "sync" => sync(project, &c, a.json, out),
            "plan" => {
                let mut p = build_plan(&mut conn, &project, &c, &default_apply(&c.cmp), &a.options).await.map_err(|e| (3, e))?;
                p.excluded.extend(left_out(&c.cmp));
                print_plan(out, &c, &p, &a.options, a.json).map_err(io)?;
                Ok(0)
            }
            _ => {
                let p = build_plan(&mut conn, &project, &c, &default_apply(&c.cmp), &a.options).await.map_err(|e| (3, e))?;
                for (id, why) in left_out(&c.cmp).iter().filter(|_| !a.json) {
                    writeln!(out, "{}", open_schema_core::tr!("-- escluso {id}: {why}", "-- left out {id}: {why}")).map_err(io)?;
                }
                // The outcome, with what a person reads around it.
                let json = |o: &Outcome| {
                    let mut v = serde_json::to_value(o).map_err(|e| (3, e.to_string()))?;
                    v["warnings"] = serde_json::json!(c.warnings);
                    v["excluded"] = serde_json::json!(left_out(&c.cmp));
                    Ok::<_, (i32, String)>(v)
                };
                if p.steps.is_empty() && a.json {
                    writeln!(out, "{}", json(&Outcome { ok: true, ..Outcome::default() })?).map_err(io)?;
                    return Ok(0);
                }
                if p.steps.is_empty() {
                    writeln!(out, "{}", open_schema_core::tr!("Niente da applicare", "Nothing to apply")).map_err(io)?;
                    return Ok(0);
                }
                let blocked = p.blocked();
                if !blocked.is_empty() {
                    return Err((2, open_schema_core::tr!("Righe da correggere prima di applicare:\n{}", "Rows to correct before applying:\n{}", blocked.join("\n"))));
                }
                let destructive: Vec<&str> = p.steps.iter().filter(|s| s.destructive).map(|s| s.sql.as_str()).collect();
                if !destructive.is_empty() && !a.allow_destructive {
                    return Err((2, open_schema_core::tr!("Il piano contiene operazioni distruttive (usa --allow-destructive):\n{}", "The plan has destructive operations (use --allow-destructive):\n{}", destructive.join("\n"))));
                }
                let confirm = match (a.confirm, c.target.protected) {
                    (Some(x), _) => Some(x.to_string()),
                    (None, false) => None,
                    (None, true) if std::io::stdin().is_terminal() => {
                        eprint!("{}", open_schema_core::tr!("Ambiente protetto: scrivi il nome del database ({}) per confermare: ", "Protected environment: type the database name ({}) to confirm: ", c.database));
                        let mut line = String::new();
                        std::io::stdin().lock().read_line(&mut line).map_err(io)?;
                        Some(line.trim().to_string())
                    }
                    (None, true) => return Err((2, open_schema_core::tr!("Ambiente protetto: serve --confirm {}", "Protected environment: --confirm {} is needed", c.database))),
                };
                check_apply(&c.target.ds, c.target.protected, &c.database, confirm.as_deref()).map_err(|e| (2, e))?;
                for w in c.warnings.iter().filter(|_| !a.json) {
                    writeln!(out, "{}", open_schema_core::tr!("avviso: {w}", "warning: {w}")).map_err(io)?;
                }
                let o = run_apply(&conn, &project, &c, &p, &a.options, confirm.as_deref()).await.map_err(|e| (3, e))?;
                if a.json {
                    writeln!(out, "{}", json(&o)?).map_err(io)?;
                } else {
                    write!(out, "{}", log(&o, &format!("{} → {}", project.config.name, c.database))).map_err(io)?;
                }
                Ok(if o.ok { 0 } else { 3 })
            }
        }
    })
}

fn print_plan(out: &mut dyn Write, c: &Compared, p: &Plan, o: &PlanOptions, json: bool) -> std::io::Result<()> {
    if json {
        return writeln!(out, "{}", serde_json::json!({ "database": c.database, "warnings": c.warnings, "plan": p, "script": script(p, &c.database, o) }));
    }
    for w in &c.warnings {
        writeln!(out, "{}", open_schema_core::tr!("-- avviso: {w}", "-- warning: {w}"))?;
    }
    for (id, why) in &p.excluded {
        writeln!(out, "{}", open_schema_core::tr!("-- escluso {id}: {why}", "-- left out {id}: {why}"))?;
    }
    write!(out, "{}", script(p, &format!("→ {} ({} {})", c.database, c.target.ds.dialect.label(), c.version), o))
}

fn sync(project: Project, c: &Compared, json: bool, out: &mut dyn Write) -> R {
    let choice = SyncChoice { import: default_sync(&c.cmp), ..SyncChoice::default() };
    let conflicts: Vec<&str> = c.cmp.changes.iter().filter(|x| x.side == Side::Conflict).map(|x| x.id.as_str()).collect();
    let prepared = open_schema_core::compare::prepare_db(&c.db, &open_schema_db::flow::options(&project, &c.target).map_err(|e| (3, e))?);
    let ops = sync_ops(&project.schema, &prepared, &c.cmp, &choice).map_err(|e| (3, e))?;
    let mut s = Session::with_review(project).map_err(|e| (3, e))?;
    if !ops.is_empty() {
        s.apply(ops.into_iter().map(Op::Model).collect(), None).map_err(|e| (3, e))?;
        let report = s.save().map_err(|e| (3, e))?;
        if !report.conflicts.is_empty() {
            return Err((3, open_schema_core::tr!("File modificati nel frattempo, non sovrascritti: {}", "Files changed in the meantime, not overwritten: {}", report.conflicts.join(", "))));
        }
    }
    finish_sync(&s.project, c, &choice).map_err(|e| (3, e))?;
    // Only the Project keeps comments: those written in the text of the database stay there.
    let commented = c.commented.iter().filter(|(q, _)| c.cmp.changes.iter().any(|x| x.key.name == *q && choice.import.contains(&x.id))).count();
    if json {
        let mut v = serde_json::json!({ "imported": choice.import, "conflicts": conflicts });
        if commented > 0 {
            v["commented_tables"] = commented.into();
        }
        writeln!(out, "{v}").map_err(io)?;
    } else {
        writeln!(out, "{}", open_schema_core::tr!("Importate {} modifiche da {}", "Imported {} changes from {}", choice.import.len(), c.database)).map_err(io)?;
        if commented > 0 {
            writeln!(out, "{}", open_schema_core::tr!("avviso: tabelle con commenti -- nel testo del database, non importati: {commented}", "warning: tables with -- comments in the text of the database, not imported: {commented}")).map_err(io)?;
        }
        for id in &choice.import {
            writeln!(out, "  {id}").map_err(io)?;
        }
        for id in &conflicts {
            writeln!(out, "{}", open_schema_core::tr!("conflitto non importato: {id}", "conflict not imported: {id}")).map_err(io)?;
        }
    }
    Ok(i32::from(!conflicts.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_schema_core::compare::{ItemKey, Part, Rename};
    use open_schema_core::model::QName;
    use open_schema_db::flow::Target;

    fn ch(id: &str, side: Side, project: Option<&str>, db: Option<&str>, rename: Option<Rename>) -> Change {
        Change { id: id.into(), key: ItemKey::new(QName::new("s", id), Part::Table), side, project: project.map(String::from), db: db.map(String::from), rename, blocked: None, maybe_same: false }
    }

    fn compared(changes: Vec<Change>) -> Compared {
        let ds = open_schema_core::datasource::Datasources::parse("datasources: [{id: d, host: h, database: shop, user: u}]").unwrap().datasources.remove(0);
        Compared {
            source: open_schema_core::compare::baseline::Source::of(&ds),
            target: Target { ds, env: Some("dev".into()), protected: false },
            version: "18.1".into(),
            database: "shop".into(),
            db: Default::default(),
            base: None,
            meta: None,
            cmp: Comparison { changes, ..Default::default() },
            warnings: vec!["SSL".into()],
            commented: vec![],
            ms: 1,
        }
    }

    #[test]
    fn defaults_and_printing() {
        let changes = vec![
            ch("a", Side::Project, Some("x"), None, None),
            ch("b", Side::Db, None, Some("x"), Some(Rename { from: "s.old".into(), proposed: true })),
            ch("c", Side::Conflict, Some("x"), Some("y"), None),
            ch("d", Side::TwoWay, None, Some("x"), None),
            ch("e", Side::TwoWay, Some("x"), None, Some(Rename { from: "s.e0".into(), proposed: false })),
        ];
        let mut c = compared(changes);
        assert_eq!(default_apply(&c.cmp), ["a", "e"]);
        assert_eq!(default_sync(&c.cmp), ["b", "d"]);
        assert!(left_out(&c.cmp).is_empty());
        // A view that may be the same is shown and never applied by default.
        c.cmp.changes.push(Change { maybe_same: true, ..ch("f", Side::TwoWay, Some("x"), Some("y"), None) });
        assert_eq!((default_apply(&c.cmp), left_out(&c.cmp).len()), (vec!["a".to_string(), "e".to_string()], 1));
        let mut out = vec![];
        print_changes(&mut out, &c).unwrap();
        assert!(String::from_utf8(out).unwrap().contains("f (may be the same)"));
        c.cmp.changes.pop();
        let mut out = vec![];
        print_changes(&mut out, &c).unwrap();
        let text = String::from_utf8(out).unwrap();
        for want in ["d (shop, PostgreSQL 18.1): 5 differences", "warning: SSL", "-db  Project", "+db  database", "renamed from s.old?", "CONFLICT", "to align", "renamed from s.e0)"] {
            assert!(text.contains(want), "{want}\n{text}");
        }
        let p = Plan { excluded: vec![("x".into(), "perché".into())], ..Plan::default() };
        let mut out = vec![];
        print_plan(&mut out, &c, &p, &PlanOptions::default(), false).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("-- warning: SSL") && text.contains("-- left out x: perché") && text.contains("BEGIN;"), "{text}");
        let mut out = vec![];
        print_plan(&mut out, &c, &p, &PlanOptions::default(), true).unwrap();
        assert!(serde_json::from_slice::<serde_json::Value>(&out).unwrap()["script"].as_str().unwrap().contains("COMMIT;"));
        assert_eq!(io(std::io::Error::other("x")), (3, "x".to_string()));
    }
}
