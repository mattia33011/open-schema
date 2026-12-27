//! Applica (SPEC §5.2): impact checks in a read-only transaction, then the plan in one transaction
//! with the outcome of every statement. The guard (`read_only`, protected environment confirmed
//! with the real database name) is checked here, so no caller can skip it.

use crate::connect::{Reader, Writer};
use open_schema_core::datasource::{check_apply, Datasource};
use open_schema_core::plan::{Plan, PlanOptions, Step};
use serde::Serialize;
use std::time::Instant;
use tokio_postgres::SimpleQueryMessage;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Status {
    Ok,
    Failed,
    /// Not run: an earlier statement failed.
    Skipped,
    /// Ran, then undone by the rollback.
    RolledBack,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct StepOutcome {
    pub sql: String,
    pub item: Option<String>,
    pub status: Status,
    pub ms: u32,
    /// Rows the command reported (e.g. a table rewritten), when it reports any.
    pub rows: Option<u64>,
    pub error: Option<String>,
    pub notices: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Outcome {
    pub steps: Vec<StepOutcome>,
    /// Every statement ran and the transaction (if any) was committed.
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
pub async fn impacts(c: &mut Reader, plan: &mut Plan) -> Result<(), String> {
    let mut results = vec![];
    {
        let tx = c.read_only().await?;
        for s in &plan.steps {
            let Some(i) = &s.impact else {
                results.push(None);
                continue;
            };
            // A failed check (e.g. on a name a rename in the plan introduces) must not abort the others.
            let _ = tx.batch_execute("SAVEPOINT impact").await;
            let r = match tx.query_one(i.sql.as_str(), &[]).await {
                Ok(row) => Ok(row.get::<_, i64>(0)),
                Err(e) => Err(crate::connect::error_text(&e)),
            };
            let _ = tx.batch_execute(if r.is_ok() { "RELEASE SAVEPOINT impact" } else { "ROLLBACK TO SAVEPOINT impact" }).await;
            results.push(Some(r));
        }
        // A read-only transaction has nothing to keep.
        let _ = tx.rollback().await;
    }
    for (s, r) in plan.steps.iter_mut().zip(results) {
        let (Some(i), Some(r)) = (&s.impact, r) else { continue };
        let text = match r {
            Ok(0) if !s.destructive => None,
            Ok(n) => Some(impact_text(&i.message, n)),
            Err(e) => Some(open_schema_core::tr!("controllo non riuscito: {}", "check failed: {}", c.redact(&e))),
        };
        s.note = match (s.note.take(), text) {
            (Some(a), Some(b)) => Some(format!("{a} — {b}")),
            (a, b) => b.or(a),
        };
    }
    Ok(())
}

async fn run(c: &mut Writer, sql: &str) -> (Result<Option<u64>, String>, u32, Vec<String>) {
    let t = Instant::now();
    let r = c.link.simple_query(sql).await;
    let took = ms(t);
    // Notices travel on the connection task: give it a moment to deliver them.
    tokio::task::yield_now().await;
    let notices = c.link.notices();
    let r = match r {
        Ok(msgs) => Ok(msgs.iter().rev().find_map(|m| match m {
            SimpleQueryMessage::CommandComplete(n) => Some(*n).filter(|n| *n > 0),
            _ => None,
        })),
        Err(e) => Err(c.link.err(&e)),
    };
    (r, took, notices)
}

fn outcome(s: &Step, status: Status) -> StepOutcome {
    StepOutcome { sql: s.sql.clone(), item: s.item.clone(), status, ms: 0, rows: None, error: None, notices: vec![] }
}

/// Executes the plan. Refuses a `read_only` datasource and, on a protected environment, anything
/// but `confirm` equal to the database's real name (SPEC §5.1).
pub async fn execute(c: &mut Writer, ds: &Datasource, protected: bool, confirm: Option<&str>, plan: &Plan, o: &PlanOptions) -> Result<Outcome, String> {
    check_apply(ds, protected, &c.database, confirm)?;
    let start = Instant::now();
    let mut done: Vec<StepOutcome> = vec![];
    let (inside, outside): (Vec<&Step>, Vec<&Step>) = plan.steps.iter().partition(|s| s.transactional);
    let mut failed = false;
    if o.single_transaction {
        let (r, _, _) = run(c, "BEGIN").await;
        r?;
    }
    for s in &inside {
        if failed {
            done.push(outcome(s, Status::Skipped));
            continue;
        }
        let (r, took, notices) = run(c, &s.sql).await;
        let mut out = StepOutcome { ms: took, notices, ..outcome(s, Status::Ok) };
        match r {
            Ok(rows) => out.rows = rows,
            Err(e) => {
                out.status = Status::Failed;
                out.error = Some(e);
                failed = true;
            }
        }
        done.push(out);
    }
    if o.single_transaction {
        let (r, _, _) = run(c, if failed { "ROLLBACK" } else { "COMMIT" }).await;
        if failed {
            done.iter_mut().filter(|d| d.status == Status::Ok).for_each(|d| d.status = Status::RolledBack);
        } else if let Err(e) = r {
            // COMMIT itself failed (deferred constraint, serialization): nothing was kept.
            done.iter_mut().for_each(|d| d.status = Status::RolledBack);
            done.push(StepOutcome { sql: "COMMIT;".into(), item: None, status: Status::Failed, ms: 0, rows: None, error: Some(e), notices: vec![] });
            failed = true;
        }
    }
    // Statements Postgres runs only outside a transaction, one by one.
    for s in &outside {
        if failed {
            done.push(outcome(s, Status::Skipped));
            continue;
        }
        let (r, took, notices) = run(c, &s.sql).await;
        let mut out = StepOutcome { ms: took, notices, ..outcome(s, Status::Ok) };
        if let Err(e) = r {
            out.status = Status::Failed;
            out.error = Some(e);
            failed = true;
        }
        done.push(out);
    }
    Ok(Outcome { steps: done, ok: !failed, ms: ms(start), warning: None })
}

/// Items whose every statement succeeded (and stayed): their baseline is updated.
pub fn applied_items(o: &Outcome) -> Vec<String> {
    let mut ok: Vec<String> = o.steps.iter().filter_map(|s| s.item.clone()).collect();
    ok.sort();
    ok.dedup();
    ok.retain(|id| o.steps.iter().filter(|s| s.item.as_deref() == Some(id)).all(|s| s.status == Status::Ok));
    ok
}

/// Plain-text log of an outcome ("Scarica log").
pub fn log(o: &Outcome, header: &str) -> String {
    let mut out = format!("{header}\n{} in {} ms\n\n", if o.ok { open_schema_core::lang::pick("Completato", "Completed") } else { open_schema_core::lang::pick("Non riuscito", "Failed") }, o.ms);
    if let Some(w) = &o.warning {
        out.push_str(&open_schema_core::tr!("avviso: {w}", "warning: {w}"));
        out.push_str("\n\n");
    }
    for s in &o.steps {
        let st = match s.status {
            Status::Ok => "OK",
            Status::Failed => open_schema_core::lang::pick("ERRORE", "ERROR"),
            Status::Skipped => open_schema_core::lang::pick("NON ESEGUITA", "NOT RUN"),
            Status::RolledBack => open_schema_core::lang::pick("ANNULLATA", "ROLLED BACK"),
        };
        out.push_str(&format!("[{st}] {} ms{}\n{}\n", s.ms, s.rows.map(|r| open_schema_core::tr!(" · {r} righe", " · {r} rows")).unwrap_or_default(), s.sql));
        for n in &s.notices {
            out.push_str(&format!("  {n}\n"));
        }
        if let Some(e) = &s.error {
            out.push_str(&format!("  {e}\n"));
        }
        out.push('\n');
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

    fn so(item: &str, status: Status) -> StepOutcome {
        StepOutcome { sql: "x;".into(), item: Some(item.into()), status, ms: 1, rows: None, error: None, notices: vec![] }
    }

    #[test]
    fn only_fully_applied_items_count() {
        let o = Outcome { steps: vec![so("a", Status::Ok), so("b", Status::Ok), so("b", Status::Failed), so("c", Status::Skipped), so("a", Status::Ok)], ok: false, ms: 3, warning: None };
        assert_eq!(applied_items(&o), ["a"]);
    }

    #[test]
    fn log_lists_every_statement() {
        let mut f = so("b", Status::Failed);
        f.error = Some("boom".into());
        f.notices = vec!["NOTICE: n".into()];
        let mut ok = so("a", Status::Ok);
        ok.rows = Some(12);
        let l = log(&Outcome { steps: vec![ok, f, so("c", Status::Skipped), so("d", Status::RolledBack)], ok: false, ms: 9, warning: Some("disk full".into()) }, "shop");
        for want in ["shop", "Failed in 9 ms", "warning: disk full", "[OK] 1 ms · 12 rows", "[ERROR]", "boom", "NOTICE: n", "NOT RUN", "ROLLED BACK"] {
            assert!(l.contains(want), "{want}\n{l}");
        }
    }
}
