//! Contract tests for `span setup` (dependency detection + managed install plan).
//!
//! `span setup --json` is offline: it only detects components. The
//! --install-missing path downloads real components and is exercised
//! manually / in release dry-runs, not here.

use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::Value;
use std::path::{Path, PathBuf};

fn temp_home(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("span-setup-test-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn span_in(home: &Path) -> Command {
    let mut cmd = Command::cargo_bin("span").expect("span binary is built for integration tests");
    cmd.env("XDG_CONFIG_HOME", home);
    cmd.env("HOME", home);
    cmd
}

fn parse_json(stdout: &[u8]) -> Value {
    serde_json::from_slice(stdout).expect("stdout is a JSON envelope")
}

#[test]
fn setup_json_reports_all_components() {
    let home = temp_home("detect-json");
    let output = span_in(&home).args(["setup", "--json"]).output().unwrap();
    assert!(
        output.status.success(),
        "setup --json failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value = parse_json(&output.stdout);
    assert_eq!(value["command"], "setup");
    let components = value["data"]["components"]
        .as_array()
        .expect("components array");
    let names: Vec<&str> = components
        .iter()
        .map(|c| c["name"].as_str().expect("component name"))
        .collect();
    for expected in ["node-or-bun", "supergateway", "cloudflared"] {
        assert!(
            names.contains(&expected),
            "missing component {expected}: {names:?}"
        );
    }
    for component in components {
        assert!(
            component["found"].is_boolean(),
            "found must be bool: {component}"
        );
        assert!(
            component["source"].is_string(),
            "source must be string: {component}"
        );
    }
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn setup_human_output_lists_components() {
    let home = temp_home("detect-human");
    let output = span_in(&home).args(["setup"]).output().unwrap();
    assert!(output.status.success());
    let text = String::from_utf8_lossy(&output.stdout);
    for expected in ["supergateway", "cloudflared"] {
        assert!(
            text.contains(expected),
            "human output missing {expected}: {text}"
        );
    }
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn help_lists_setup_config_and_tunnel() {
    span_in(&temp_home("help"))
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("setup"))
        .stdout(predicate::str::contains("config"))
        .stdout(predicate::str::contains("tunnel"))
        .stdout(predicate::str::contains("--install-missing"));
}
