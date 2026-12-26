//! The same program as `main.rs` without the parser: the difference in size is what the parser adds.

fn main() -> std::process::ExitCode {
    for path in std::env::args().skip(1) {
        let sql = match std::fs::read_to_string(&path) {
            Ok(sql) => sql,
            Err(error) => {
                eprintln!("{path}: {error}");
                return std::process::ExitCode::FAILURE;
            }
        };
        println!("{path}: {} lines", sql.lines().count());
    }
    std::process::ExitCode::SUCCESS
}
