//! Reads the files given as arguments: used to measure what the parser adds to a release binary.

fn main() -> std::process::ExitCode {
    for path in std::env::args().skip(1) {
        let sql = match std::fs::read_to_string(&path) {
            Ok(sql) => sql,
            Err(error) => {
                eprintln!("{path}: {error}");
                return std::process::ExitCode::FAILURE;
            }
        };
        let mut statements = 0;
        match open_schema_sqlite_proof::read(&sql, |_, _| statements += 1) {
            Ok(comments) => println!(
                "{path}: {statements} statements, {} comments",
                comments.len()
            ),
            Err(error) => {
                eprintln!("{path}:{}: {}", error.line, error.message);
                return std::process::ExitCode::FAILURE;
            }
        }
    }
    std::process::ExitCode::SUCCESS
}
