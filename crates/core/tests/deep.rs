//! Hostile files must not crash the app (SPEC §10 security checklist).
use open_schema_core::sql::parse_file;

#[test]
fn deeply_nested_input_is_an_error_not_a_crash() {
    for depth in [10_000usize, 200_000] {
        let expr = format!("{}1{}", "(".repeat(depth), ")".repeat(depth));
        let sql = format!("CREATE TABLE t (c int DEFAULT {expr});");
        let r = std::thread::Builder::new().stack_size(2 << 20).spawn(move || parse_file(&sql).map(|_| ())).unwrap().join();
        assert!(r.is_ok(), "depth {depth}: the thread crashed");
        let long_sum = format!("CREATE TABLE t (c int DEFAULT {});", vec!["1"; depth].join("+"));
        let r = std::thread::Builder::new().stack_size(2 << 20).spawn(move || parse_file(&long_sum).map(|_| ())).unwrap().join();
        assert!(r.is_ok(), "sum of {depth} terms: the thread crashed");
    }
}
