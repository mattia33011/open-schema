//! Measures on the three systems, and tries macOS on Intel, from the CI as it is: the session that
//! wrote this proof could not change the workflows. Only in CI; writes past the capture of the tests.

use std::io::Write as _;
use std::path::PathBuf;
use std::process::Command;
use std::time::Instant;

const INTEL: &str = "x86_64-apple-darwin";

fn say(text: &str) {
    writeln!(
        std::io::stderr(),
        "proof81 {}: {text}",
        std::env::consts::OS
    )
    .expect("stderr");
}

fn run(program: &str, args: &[&str], target_dir: &PathBuf) {
    let status = Command::new(program)
        .args(args)
        .env("CARGO_TARGET_DIR", target_dir)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .status()
        .expect("the program starts");
    assert!(status.success(), "{program} {args:?}: {status}");
}

/// A release build from nothing of the parser and of the two programs that show its size.
fn release(target: Option<&str>) {
    let name = target.unwrap_or("native");
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("release-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    let mut args = vec!["build", "--release", "-p", "open-schema-sqlite-proof"];
    args.extend(target.iter().flat_map(|target| ["--target", target]));
    let start = Instant::now();
    run(env!("CARGO"), &args, &dir);
    let seconds = start.elapsed().as_secs_f32();
    let built = dir.join(target.unwrap_or("")).join("release");
    let size = |program: &str| {
        let file = built.join(format!("{program}{}", std::env::consts::EXE_SUFFIX));
        std::fs::metadata(file).expect("the program").len()
    };
    let (with, without) = (size("open-schema-sqlite-proof"), size("baseline"));
    say(&format!(
        "{name}: release build {seconds:.1} s; program {with} B, without parser {without} B, \
         parser adds {} B",
        with - without
    ));
}

#[test]
fn what_the_parser_adds_on_this_system() {
    if std::env::var_os("CI").is_none() {
        return;
    }
    if cfg!(windows) {
        for (program, args) in [("where", "clang-cl"), ("clang-cl", "--version")] {
            let output = Command::new(program).arg(args).output();
            let output = output.map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
            say(&format!("{program} {args}: {output:?}"));
        }
    }
    release(None);
    if cfg!(target_os = "macos") {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("intel");
        run("rustup", &["target", "add", INTEL], &dir);
        // Built, then run through Rosetta: the reading tests, not this one again.
        let test = [
            "test",
            "-p",
            "open-schema-sqlite-proof",
            "--target",
            INTEL,
            "--test",
            "read",
        ];
        run(env!("CARGO"), &test, &dir);
        say(&format!(
            "{INTEL}: the tests of the reader passed (on {})",
            std::env::consts::ARCH
        ));
        release(Some(INTEL));
    }
}
