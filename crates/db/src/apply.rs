//! Applica (SPEC §5.2): impact checks in a read-only transaction, then the plan in one transaction
//! with the outcome of every statement. The guard (`read_only`, protected environment confirmed
//! with the real database name) is checked here, so no caller can skip it.

use crate::driver::{Ran, Reader, Writer};
use open_schema_core::datasource::{check_apply, Datasource};
use open_schema_core::plan::{Phase, Plan, PlanOptions, Step};
use serde::{Deserialize, Serialize};
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Status {
    Ok,
    Failed,
    /// Not run: an earlier statement failed.
    Skipped,
    /// Ran, then undone by the rollback.
    RolledBack,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StepOutcome {
    pub sql: String,
    pub item: Option<String>,
    pub phase: Phase,
    pub status: Status,
    pub ms: u32,
    /// Rows the command reported (e.g. a table rewritten), when it reports any.
    pub rows: Option<u64>,
    pub error: Option<String>,
    pub notices: Vec<String>,
}

/// How a verification before the commit went.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VerificationOutcome {
    pub what: String,
    pub status: Status,
    pub ms: u32,
    /// What is wrong.
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Outcome {
    pub steps: Vec<StepOutcome>,
    pub verifications: Vec<VerificationOutcome>,
    /// Where the copy made before anything else is.
    pub backup: Option<String>,
    /// Every statement ran, no verification failed and the transaction (if any) was committed.
    pub ok: bool,
    pub ms: u32,
    /// Something that failed after the database had already changed: the baseline was not updated.
    pub warning: Option<String>,
}

fn ms(t: Instant) -> u32 {
    t.elapsed().as_millis().min(u32::MAX as u128) as u32
}

/// Runs the impact checks and writes their result into each step's note. Read-only: a failed
/// check is reported in the note, never fatal.
pub async fn impacts(c: &mut dyn Reader, plan: &mut Plan) -> Result<(), String> {
    data(c, plan).await?;
    let queries: Vec<String> = plan.steps.iter().filter_map(|s| s.impact.as_ref()).map(|i| i.sql.clone()).collect();
    let mut results = c.counts(&queries).await?.into_iter();
    for s in &mut plan.steps {
        let Some(i) = &s.impact else { continue };
        let Some(r) = results.next() else { break };
        let text = match r {
            Ok(0) if !s.destructive => None,
            Ok(n) => Some(impact_text(&i.message, n)),
            Err(e) => Some(open_schema_core::tr!("controllo non riuscito: {}", "check failed: {}", e)),
        };
        s.note = match (s.note.take(), text) {
            (Some(a), Some(b)) => Some(format!("{a} — {b}")),
            (a, b) => b.or(a),
        };
    }
    Ok(())
}

/// Counts the rows the plan is about: the ones to copy, the ones that stop it, the ones whose values change.
async fn data(c: &mut dyn Reader, plan: &mut Plan) -> Result<(), String> {
    let queries: Vec<String> = plan.checks.iter().map(|c| c.sql.clone()).chain(plan.rebuilds.iter().map(|r| r.count.clone())).collect();
    if queries.is_empty() {
        return Ok(());
    }
    let mut results = c.counts(&queries).await?.into_iter();
    for (check, r) in plan.checks.iter_mut().zip(results.by_ref()) {
        let text = match r {
            Ok(n) => {
                check.rows = Some(n);
                check.message = impact_text(&check.message, n);
                if n == 0 {
                    continue;
                }
                check.message.clone()
            }
            Err(e) => open_schema_core::tr!("controllo non riuscito: {}", "check failed: {}", e),
        };
        for s in plan.steps.iter_mut().filter(|s| s.sql == check.step) {
            // Not known is as if they changed.
            s.destructive |= !check.blocks;
            s.note = Some(s.note.take().map_or(text.clone(), |note| format!("{note} — {text}")));
        }
    }
    for (rebuild, r) in plan.rebuilds.iter_mut().zip(results) {
        rebuild.rows = r.ok();
    }
    Ok(())
}

/// A driver that cannot even answer counts as a statement that failed.
async fn run(c: &mut dyn Writer, sql: &str) -> Ran {
    c.run(sql).await.unwrap_or_else(|e| Ran { result: Err(e), ms: 0, notices: vec![] })
}

fn outcome(s: &Step, status: Status) -> StepOutcome {
    StepOutcome { sql: s.sql.clone(), item: s.item.clone(), phase: s.phase, status, ms: 0, rows: None, error: None, notices: vec![] }
}

/// Runs the steps of one phase. After a failure, its own or an earlier one (`failed`), only those that
/// restore a state still run.
async fn run_phase(c: &mut dyn Writer, plan: &Plan, phase: Phase, failed: &mut bool) -> Vec<StepOutcome> {
    let mut done = vec![];
    for s in plan.steps.iter().filter(|s| s.phase == phase) {
        if *failed && !(phase == Phase::After && s.restores) {
            done.push(outcome(s, Status::Skipped));
            continue;
        }
        let Ran { result, ms, notices } = run(c, &s.sql).await;
        let mut out = StepOutcome { ms, notices, ..outcome(s, Status::Ok) };
        match result {
            Ok(rows) => out.rows = rows,
            Err(e) => {
                out.status = Status::Failed;
                out.error = Some(e);
                *failed = true;
            }
        }
        done.push(out);
    }
    done
}

async fn verify(c: &mut dyn Writer, plan: &Plan, failed: &mut bool) -> Vec<VerificationOutcome> {
    let mut done = vec![];
    for v in &plan.verifications {
        let mut out = VerificationOutcome { what: v.what.clone(), status: Status::Skipped, ms: 0, error: None };
        if !*failed {
            let start = Instant::now();
            out.error = match c.count(&v.sql).await {
                Ok(0) => None,
                Ok(n) => Some(impact_text(&v.message, n)),
                Err(e) => Some(open_schema_core::tr!("controllo non riuscito: {}", "check failed: {}", e)),
            };
            out.ms = ms(start);
            *failed = out.error.is_some();
            out.status = if *failed { Status::Failed } else { Status::Ok };
        }
        done.push(out);
    }
    done
}

/// Executes the plan, in the order that is the same for every database: backup, steps before the
/// transaction, transaction, verifications, commit, steps after. Refuses a `read_only` datasource and,
/// on a protected environment, anything but `confirm` equal to the database's real name (SPEC §5.1).
/// `Err` means that no change was made.
pub async fn execute(c: &mut dyn Writer, ds: &Datasource, protected: bool, confirm: Option<&str>, plan: &Plan, o: &PlanOptions) -> Result<Outcome, String> {
    check_apply(ds, protected, &c.server().database, confirm)?;
    let blocked = plan.blocked();
    if !blocked.is_empty() {
        return Err(open_schema_core::tr!("Righe da correggere prima di applicare:\n{}", "Rows to correct before applying:\n{}", blocked.join("\n")));
    }
    let start = Instant::now();
    let mut backup = None;
    if plan.backup {
        backup = Some(c.backup().await.map_err(|e| open_schema_core::tr!("Backup non riuscito, il database non è stato modificato: {e}", "Backup failed, the database was not changed: {e}"))?);
    }
    let mut failed = false;
    let mut steps = run_phase(c, plan, Phase::Before, &mut failed).await;
    // Without the choice there is always one.
    let choice = ds.dialect.capabilities()?.apply.single_transaction;
    let transaction = (o.single_transaction || !choice) && !failed;
    if transaction && let Err(e) = c.begin().await {
        let restored = run_phase(c, plan, Phase::After, &mut true).await;
        return Err(restored.into_iter().filter_map(|s| s.error).fold(e, |all, e| format!("{all}\n{e}")));
    }
    let mut inside = run_phase(c, plan, Phase::Inside, &mut failed).await;
    let verifications = verify(c, plan, &mut failed).await;
    if transaction {
        if failed {
            // Closing the connection undoes everything too, if this does not.
            let _ = c.rollback().await;
            inside.iter_mut().filter(|d| d.status == Status::Ok).for_each(|d| d.status = Status::RolledBack);
        } else if let Err(e) = c.commit().await {
            // COMMIT itself failed (deferred constraint, serialization): nothing was kept.
            inside.iter_mut().for_each(|d| d.status = Status::RolledBack);
            inside.push(StepOutcome { sql: "COMMIT;".into(), item: None, phase: Phase::Inside, status: Status::Failed, ms: 0, rows: None, error: Some(e), notices: vec![] });
            failed = true;
        }
    }
    steps.extend(inside);
    steps.extend(run_phase(c, plan, Phase::After, &mut failed).await);
    Ok(Outcome { steps, verifications, backup, ok: !failed, ms: ms(start), warning: None })
}

/// Items whose every statement succeeded (and stayed): their baseline is updated.
pub fn applied_items(o: &Outcome, plan: &Plan) -> Vec<String> {
    let mut ok: Vec<String> = o.steps.iter().filter_map(|s| s.item.clone()).collect();
    ok.sort();
    ok.dedup();
    ok.retain(|id| o.steps.iter().filter(|s| s.item.as_deref() == Some(id)).all(|s| s.status == Status::Ok));
    let rebuilt = plan.rebuilds.iter().filter(|r| ok.contains(&r.item)).flat_map(|r| r.items.clone()).collect::<Vec<_>>();
    ok.extend(rebuilt);
    ok.sort();
    ok.dedup();
    ok
}

/// Plain-text log of an outcome ("Scarica log").
pub fn log(o: &Outcome, header: &str) -> String {
    let mut out = format!("{header}\n{} in {} ms\n\n", if o.ok { open_schema_core::lang::pick("Completato", "Completed") } else { open_schema_core::lang::pick("Non riuscito", "Failed") }, o.ms);
    if let Some(w) = &o.warning {
        out.push_str(&open_schema_core::tr!("avviso: {w}", "warning: {w}"));
        out.push_str("\n\n");
    }
    if let Some(b) = &o.backup {
        out.push_str(&open_schema_core::tr!("backup: {b}", "backup: {b}"));
        out.push_str("\n\n");
    }
    let label = |s: Status| match s {
        Status::Ok => "OK",
        Status::Failed => open_schema_core::lang::pick("ERRORE", "ERROR"),
        Status::Skipped => open_schema_core::lang::pick("NON ESEGUITA", "NOT RUN"),
        Status::RolledBack => open_schema_core::lang::pick("ANNULLATA", "ROLLED BACK"),
    };
    let verifications: String = o.verifications.iter().map(|v| {
        let error = v.error.iter().map(|e| format!("  {e}\n")).collect::<String>();
        format!("[{}] {} ms\n{}\n{error}\n", label(v.status), v.ms, open_schema_core::tr!("verifica: {}", "verification: {}", v.what))
    }).collect();
    // The verifications are between the transaction and the steps after it.
    let after = o.steps.iter().position(|s| s.phase == Phase::After).unwrap_or(o.steps.len());
    for (i, s) in o.steps.iter().enumerate() {
        if i == after {
            out.push_str(&verifications);
        }
        out.push_str(&format!("[{}] {} ms{}\n{}\n", label(s.status), s.ms, s.rows.map(|r| open_schema_core::tr!(" · {r} righe", " · {r} rows")).unwrap_or_default(), s.sql));
        for n in &s.notices {
            out.push_str(&format!("  {n}\n"));
        }
        if let Some(e) = &s.error {
            out.push_str(&format!("  {e}\n"));
        }
        out.push('\n');
    }
    if after == o.steps.len() {
        out.push_str(&verifications);
    }
    out
}

/// The impact message with its count; singular for one row or value.
fn impact_text(message: &str, n: i64) -> String {
    const ONE: [(&str, &str); 12] = [
        ("{n} righe", "1 riga"),
        ("{n} valori più lunghi", "1 valore più lungo"),
        ("{n} rows", "1 row"),
        ("{n} values longer", "1 value longer"),
        ("{n} filas", "1 fila"),
        ("{n} valores de más", "1 valor de más"),
        ("{n} lignes", "1 ligne"),
        ("{n} valeurs de plus", "1 valeur de plus"),
        ("{n} Zeilen", "1 Zeile"),
        ("{n} Werte länger", "1 Wert länger"),
        ("{n} rijen", "1 rij"),
        ("{n} waarden langer", "1 waarde langer"),
    ];
    let one = if n == 1 { &ONE[..] } else { &[] };
    one.iter().fold(message.to_string(), |m, (many, single)| m.replace(many, single)).replace("{n}", &n.to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn impact_text_agrees_with_the_count() {
        use super::impact_text;
        assert_eq!(impact_text("Elimina i dati di {n} righe", 1), "Elimina i dati di 1 riga");
        assert_eq!(impact_text("Elimina i dati di {n} righe", 3), "Elimina i dati di 3 righe");
        assert_eq!(impact_text("{n} valori più lunghi di 10 caratteri", 1), "1 valore più lungo di 10 caratteri");
        assert_eq!(impact_text("it fails if the table has rows ({n})", 1), "it fails if the table has rows (1)");
        assert_eq!(impact_text("Deletes {n} rows", 1), "Deletes 1 row");
        assert_eq!(impact_text("{n} values longer than 10 characters", 1), "1 value longer than 10 characters");
        assert_eq!(impact_text("{n} values longer than 10 characters", 0), "0 values longer than 10 characters");
        assert_eq!(impact_text("Borra {n} filas", 1), "Borra 1 fila");
        assert_eq!(impact_text("{n} valeurs de plus de 10 caractères", 1), "1 valeur de plus de 10 caractères");
        assert_eq!(impact_text("Löscht {n} Zeilen", 1), "Löscht 1 Zeile");
        assert_eq!(impact_text("{n} waarden langer dan 10 tekens", 1), "1 waarde langer dan 10 tekens");
    }

    use super::*;

    use crate::fake::{Fake, State};
    use open_schema_core::plan::Verification;
    use Status::{Failed, Ok as Done, RolledBack, Skipped};

    /// `OFF`, then `A` and `B` in the transaction, two verifications, then `LATE` and `ON`, which restores.
    fn phased() -> Plan {
        let step = |sql: &str, phase: Phase| Step { sql: sql.into(), item: None, destructive: false, note: None, phase, restores: sql == "ON", impact: None };
        let check = |sql: &str| Verification { sql: sql.into(), what: format!("what {sql}"), message: "{n} rows".into() };
        // The order in the list does not count, only the phase.
        let steps = vec![step("LATE", Phase::After), step("A", Phase::Inside), step("OFF", Phase::Before), step("ON", Phase::After), step("B", Phase::Inside)];
        Plan { steps, verifications: vec![check("V1"), check("V2")], backup: true, ..Plan::default() }
    }

    async fn apply(state: State, o: &PlanOptions) -> (Result<Outcome, String>, String) {
        let mut db = Fake::new(state);
        let r = execute(&mut db, &crate::secret::sample("d"), false, None, &phased(), o).await;
        (r, db.log().join(" "))
    }

    fn statuses(o: &Outcome) -> (Vec<Status>, Vec<Status>) {
        (o.steps.iter().map(|s| s.status).collect(), o.verifications.iter().map(|v| v.status).collect())
    }

    #[tokio::test]
    async fn the_phases_have_one_order() {
        let (o, log) = apply(State::default(), &PlanOptions::default()).await;
        let o = o.unwrap();
        assert_eq!(log, "BACKUP OFF BEGIN A B V1 V2 COMMIT LATE ON");
        assert!(o.ok && o.backup.as_deref() == Some("/x/shop.bak"));
        assert_eq!(statuses(&o), (vec![Done; 5], vec![Done; 2]));
        assert_eq!(o.steps.iter().map(|s| s.phase).collect::<Vec<_>>(), [Phase::Before, Phase::Inside, Phase::Inside, Phase::After, Phase::After]);
        let text = super::log(&o, "shop");
        let at = |s: &str| text.find(s).unwrap_or_else(|| panic!("{s}\n{text}"));
        assert!(at("backup: /x/shop.bak") < at("OFF") && at("\nB\n") < at("verification: what V1") && at("verification: what V2") < at("LATE"));
    }

    #[tokio::test]
    async fn a_failure_undoes_the_transaction_and_restores_the_state() {
        let one = PlanOptions::default();
        for (fails, counts, log, steps, checks) in [
            // A verification that finds problems, and one that cannot answer.
            (None, vec![("V1", 3)], "BACKUP OFF BEGIN A B V1 ROLLBACK ON", [Done, RolledBack, RolledBack, Skipped, Done], [Failed, Skipped]),
            (Some("V2"), vec![], "BACKUP OFF BEGIN A B V1 V2 ROLLBACK ON", [Done, RolledBack, RolledBack, Skipped, Done], [Done, Failed]),
            // Half way.
            (Some("B"), vec![], "BACKUP OFF BEGIN A B ROLLBACK ON", [Done, RolledBack, Failed, Skipped, Done], [Skipped, Skipped]),
            // Before the transaction, which then does not start.
            (Some("OFF"), vec![], "BACKUP OFF ON", [Failed, Skipped, Skipped, Skipped, Done], [Skipped, Skipped]),
            // After the commit: what is in the database stays.
            (Some("LATE"), vec![], "BACKUP OFF BEGIN A B V1 V2 COMMIT LATE ON", [Done, Done, Done, Failed, Done], [Done, Done]),
            (Some("ON"), vec![], "BACKUP OFF BEGIN A B V1 V2 COMMIT LATE ON", [Done, Done, Done, Done, Failed], [Done, Done]),
        ] {
            let (o, ran) = apply(State { fails: fails.into_iter().collect(), counts, ..State::default() }, &one).await;
            let o = o.unwrap();
            assert_eq!(ran, log);
            assert!(!o.ok);
            assert_eq!(statuses(&o), (steps.to_vec(), checks.to_vec()), "{log}");
        }
        let (o, _) = apply(State { counts: vec![("V1", 1)], ..State::default() }, &one).await;
        let o = o.unwrap();
        assert_eq!(o.verifications[0].error.as_deref(), Some("1 row"));
        assert!(super::log(&o, "shop").contains("[ERROR] 0 ms\nverification: what V1\n  1 row\n"));
    }

    #[tokio::test]
    async fn a_commit_that_fails_keeps_nothing() {
        let (o, log) = apply(State { fails: vec!["COMMIT"], ..State::default() }, &PlanOptions::default()).await;
        assert_eq!(log, "BACKUP OFF BEGIN A B V1 V2 COMMIT ON");
        assert_eq!(statuses(&o.unwrap()).0, [Done, RolledBack, RolledBack, Failed, Skipped, Done]);
    }

    #[tokio::test]
    async fn nothing_runs_without_the_backup_or_the_transaction() {
        let (r, log) = apply(State { fails: vec!["BACKUP"], ..State::default() }, &PlanOptions::default()).await;
        assert_eq!((r.unwrap_err().as_str(), log.as_str()), ("Backup failed, the database was not changed: no BACKUP", "BACKUP"));
        let (r, log) = apply(State { fails: vec!["BEGIN", "ON"], ..State::default() }, &PlanOptions::default()).await;
        assert_eq!((r.unwrap_err().as_str(), log.as_str()), ("no BEGIN\nno ON", "BACKUP OFF BEGIN ON"));
    }

    #[tokio::test]
    async fn without_a_transaction_what_ran_stays() {
        let o = PlanOptions { single_transaction: false, ..PlanOptions::default() };
        let (r, log) = apply(State { counts: vec![("V1", 2)], ..State::default() }, &o).await;
        assert_eq!(log, "BACKUP OFF A B V1 ON");
        assert_eq!(statuses(&r.unwrap()).0, [Done, Done, Done, Skipped, Done]);
    }

    fn so(item: &str, status: Status) -> StepOutcome {
        StepOutcome { sql: "x;".into(), item: Some(item.into()), phase: Phase::Inside, status, ms: 1, rows: None, error: None, notices: vec![] }
    }

    #[test]
    fn only_fully_applied_items_count() {
        let o = Outcome { steps: vec![so("a", Status::Ok), so("b", Status::Ok), so("b", Status::Failed), so("c", Status::Skipped), so("a", Status::Ok)], ms: 3, ..Outcome::default() };
        use open_schema_core::model::QName;
        let rebuild = |item: &str| open_schema_core::plan::Rebuild { item: item.into(), table: "t".into(), was: QName::new("main", "t"), count: "ROWS".into(), rows: None, comments: 0, items: vec![format!("{item}1"), format!("{item}2")], because: vec![], loses: vec![] };
        assert_eq!(applied_items(&o, &Plan { rebuilds: vec![rebuild("a"), rebuild("b")], ..Plan::default() }), ["a", "a1", "a2"]);
    }

    #[test]
    fn log_lists_every_statement() {
        let mut f = so("b", Status::Failed);
        f.error = Some("boom".into());
        f.notices = vec!["NOTICE: n".into()];
        let mut ok = so("a", Status::Ok);
        ok.rows = Some(12);
        let l = log(&Outcome { steps: vec![ok, f, so("c", Status::Skipped), so("d", Status::RolledBack)], ms: 9, warning: Some("disk full".into()), ..Outcome::default() }, "shop");
        for want in ["shop", "Failed in 9 ms", "warning: disk full", "[OK] 1 ms · 12 rows", "[ERROR]", "boom", "NOTICE: n", "NOT RUN", "ROLLED BACK"] {
            assert!(l.contains(want), "{want}\n{l}");
        }
    }
}
