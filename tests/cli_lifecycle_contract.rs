//! Contract tests for lifecycle commands that must work without any stack.
//!
//! Each test points `XDG_CONFIG_HOME` at a temporary directory so it never
//! touches the operator's real configuration, state, or logs.

#![cfg(unix)]

use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::Value;
use std::path::{Path, PathBuf};

fn temp_home(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("span-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn span(home: &Path) -> Command {
    let mut cmd = Command::cargo_bin("span").expect("span binary");
    cmd.env("XDG_CONFIG_HOME", home);
    cmd
}

fn parse_json(stdout: &[u8]) -> Value {
    serde_json::from_slice(stdout).expect("stdout is a JSON envelope")
}

#[test]
fn stop_without_supervisor_fails_with_clear_message() {
    let home = temp_home("stop-none");
    span(&home)
        .arg("stop")
        .assert()
        .code(1)
        .stderr(predicate::str::contains("no span supervisor is running"));
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn stop_json_failure_uses_error_envelope() {
    let home = temp_home("stop-none-json");
    let output = span(&home).args(["stop", "--json"]).output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    let value = parse_json(&output.stdout);
    assert_eq!(value["schema_version"], 1);
    assert_eq!(value["command"], "stop");
    assert_eq!(value["ok"], false);
    assert_eq!(value["error"]["code"], 1);
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn logs_without_log_file_fails_with_hint() {
    let home = temp_home("logs-none");
    span(&home)
        .arg("logs")
        .assert()
        .code(1)
        .stderr(predicate::str::contains("no logs yet"));
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn status_reports_stale_state_and_stop_cleans_it() {
    let home = temp_home("stale");
    let state_dir = home.join("span").join("state");
    std::fs::create_dir_all(&state_dir).unwrap();
    let state_file = state_dir.join("stack.json");
    std::fs::write(
        &state_file,
        serde_json::json!({
            "schema_version": 1,
            "supervisor_pid": 0,
            "supervisor_exe": "/nonexistent/span",
            "started_at": 1,
            "updated_at": 2,
            "target": "unix-native",
            "log_path": "/nonexistent/stack.log",
            "services": [
                { "id": "supergateway", "state": "running" },
                { "id": "oauth", "state": "running" },
                { "id": "tunnel", "state": "running" }
            ]
        })
        .to_string(),
    )
    .unwrap();

    let output = span(&home).args(["status", "--json"]).output().unwrap();
    assert!(output.status.success());
    let value = parse_json(&output.stdout);
    assert_eq!(value["data"]["running"], false);
    assert_eq!(value["data"]["status"], "stale");
    // A stale "running" service is not trusted blindly.
    assert_eq!(value["data"]["services"][0]["state"], "stopped");

    span(&home).arg("stop").assert().success();
    assert!(!state_file.exists(), "stop must remove stale state");

    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn version_flag_comes_from_cargo() {
    let home = temp_home("version-flag");
    span(&home)
        .arg("--version")
        .assert()
        .success()
        .stdout(predicate::str::contains(env!("CARGO_PKG_VERSION")));
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn start_help_documents_lifecycle_flags() {
    let home = temp_home("start-help");
    span(&home)
        .args(["start", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("--foreground"));
    span(&home)
        .args(["logs", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("--follow"))
        .stdout(predicate::str::contains("--lines"));
    let _ = std::fs::remove_dir_all(&home);
}
