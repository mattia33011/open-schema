//! The helper that runs `docker` for the other tests, tried on other commands: Docker is not needed.
#![cfg(unix)]

#[path = "common/docker.rs"]
mod docker;

use docker::within;
use std::process::Command;
use std::time::{Duration, Instant};

#[test]
fn a_command_that_does_not_answer_is_stopped_and_named() {
    let mut cmd = Command::new("sleep");
    cmd.arg("60");
    let start = Instant::now();
    assert_eq!(within(Duration::from_secs(1), cmd, "").unwrap_err(), "no answer after 1 seconds: \"sleep\" \"60\"");
    assert!(start.elapsed() < Duration::from_secs(20));
}

#[test]
fn a_long_input_and_a_long_answer_do_not_wait_for_each_other() {
    let long = "x".repeat(4_000_000);
    let out = within(Duration::from_secs(60), Command::new("cat"), &long).unwrap();
    assert!(out.status.success() && out.stdout == long.as_bytes());
}

#[test]
fn a_command_that_fails_keeps_its_message() {
    let mut cmd = Command::new("sh");
    cmd.args(["-c", "echo no >&2; exit 3"]);
    let out = within(Duration::from_secs(60), cmd, "not read").unwrap();
    assert_eq!((out.status.code(), &*out.stderr), (Some(3), &b"no\n"[..]));
    assert!(within(Duration::from_secs(1), Command::new("no-such-command"), "").unwrap_err().contains("OPEN_SCHEMA_SKIP_DOCKER=1"));
}
