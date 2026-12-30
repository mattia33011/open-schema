//! `docker` for the tests, also included by the ones of other crates. It never waits without a limit: a command
//! that does not answer fails its test and says which one it was.
#![allow(dead_code)]

use std::io::{Read, Write};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

/// Starting a container may have to download its image, and Flyway waits for its database.
const RUN_LIMIT: Duration = Duration::from_secs(300);
const LIMIT: Duration = Duration::from_secs(120);

/// Runs `docker` to its end.
pub fn docker(args: &[&str], input: &str) -> Output {
    try_docker(args, input).unwrap_or_else(|e| panic!("{e}"))
}

pub fn try_docker(args: &[&str], input: &str) -> Result<Output, String> {
    let mut cmd = Command::new("docker");
    cmd.args(args);
    within(if args.first() == Some(&"run") { RUN_LIMIT } else { LIMIT }, cmd, input)
}

/// For a `Drop`, which may run while its test is already failing.
pub fn remove(id: &str) {
    if let Err(e) = try_docker(&["rm", "-f", "-v", id], "") {
        eprintln!("{e}");
    }
}

/// Runs a command to its end, or stops it after `limit`.
pub fn within(limit: Duration, mut cmd: Command, input: &str) -> Result<Output, String> {
    let shown = format!("{cmd:?}");
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{shown}: {e} (docker is required for this test: set OPEN_SCHEMA_SKIP_DOCKER=1 to skip)"))?;
    let (mut stdin, input) = (child.stdin.take().unwrap(), input.to_string());
    // The command may end without reading everything: its own message says why.
    std::thread::spawn(move || stdin.write_all(input.as_bytes()));
    let (out, err) = (read(child.stdout.take().unwrap()), read(child.stderr.take().unwrap()));
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if start.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("no answer after {} seconds: {shown}", limit.as_secs()));
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    Ok(Output { status, stdout: out.join().unwrap(), stderr: err.join().unwrap() })
}

fn read(mut from: impl Read + Send + 'static) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut all = vec![];
        from.read_to_end(&mut all).unwrap();
        all
    })
}
