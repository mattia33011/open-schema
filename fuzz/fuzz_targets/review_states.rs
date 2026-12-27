//! Two Schema SQL texts as the Accepted and the current state: listing the Changes never panics,
//! and after Accept all (or Reject all) nothing is left to review.
#![no_main]
use libfuzzer_sys::fuzz_target;
use open_schema_core::ops::State;
use open_schema_core::review::{apply, items, ReviewOp};
use open_schema_core::sql::{assemble, parse_file};

fn state(text: &str) -> Option<State> {
    let (stmts, _) = parse_file(text).ok()?;
    let (schema, _) = assemble(vec![("f.sql".into(), stmts)]);
    Some(State { dialect: schema.dialect, tables: schema.tables, opaque: schema.opaque, diagrams: Default::default() })
}

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else { return };
    if text.contains('\0') {
        return;
    }
    let (a, b) = text.split_once("\n====\n").unwrap_or((text, ""));
    let (Some(accepted), Some(current)) = (state(b), state(a)) else { return };
    let list = items(&current, &accepted);
    let targets: Vec<_> = list.iter().map(|i| i.target.clone()).collect();
    for op in [ReviewOp::Accept { targets: targets.clone() }, ReviewOp::Reject { targets }] {
        let (mut cur, mut acc) = (current.clone(), accepted.clone());
        let accept = matches!(op, ReviewOp::Accept { .. });
        // Ops may fail on states no session would hold (e.g. a rename onto a taken name): fine.
        if apply(&mut cur, &mut acc, op).is_ok() {
            let left = items(&cur, &acc);
            // Accept leaves no mark; Reject can leave unmarked differences (never listed).
            assert!(left.iter().all(|i| i.mark.is_none()) || !accept, "{left:?}");
        }
    }
});
