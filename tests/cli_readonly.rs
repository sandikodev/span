//! Contract tests for the read-only CLI surface.
//!
//! These run the real binary (no GUI needed) and assert both the human and the
//! JSON contracts. They are offline and exercise real host probes.

use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::Value;

fn span() -> Command {
    Command::cargo_bin("span").expect("span binary is built for integration tests")
}

fn parse_json(stdout: &[u8]) -> Value {
    serde_json::from_slice(stdout).expect("stdout is a JSON envelope")
}

#[test]
fn version_prints_human_summary() {
    span()
        .arg("version")
        .assert()
        .success()
        .stdout(predicate::str::contains("span "))
        .stdout(predicate::str::contains("features: cli"));
}

#[test]
fn version_json_matches_schema() {
    let output = span().args(["version", "--json"]).output().unwrap();
    assert!(output.status.success());
    let value = parse_json(&output.stdout);
    assert_eq!(value["schema_version"], 1);
    assert_eq!(value["command"], "version");
    assert_eq!(value["ok"], true);
    assert_eq!(value["data"]["name"], "span");
    assert_eq!(value["data"]["version"], env!("CARGO_PKG_VERSION"));
    let features = value["data"]["features"].as_array().unwrap();
    assert!(features.iter().any(|f| f == "cli"));
}

#[test]
fn info_json_reports_paths_targets_and_tools() {
    let output = span().args(["info", "--json"]).output().unwrap();
    assert!(output.status.success());
    let value = parse_json(&output.stdout);
    assert_eq!(value["command"], "info");
    assert!(value["data"]["paths"]["config_dir"].is_string());
    assert!(
        !value["data"]["targets"]["recommended"]
            .as_str()
            .unwrap_or_default()
            .is_empty()
    );
    let tools = value["data"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 4);
    for expected in ["bun", "node", "supergateway", "cloudflared"] {
        assert!(tools.iter().any(|tool| tool["name"] == expected));
    }
}

#[test]
fn status_json_is_structured_when_nothing_runs() {
    let output = span().args(["status", "--json"]).output().unwrap();
    assert!(output.status.success());
    let value = parse_json(&output.stdout);
    assert_eq!(value["command"], "status");
    assert_eq!(value["data"]["running"], false);
    assert!(value["data"]["reason"].is_string());
    let services = value["data"]["services"].as_array().unwrap();
    assert_eq!(services.len(), 2);
    assert!(
        services
            .iter()
            .all(|service| service["listening"].is_boolean())
    );
}

#[test]
fn status_honours_custom_config_file() {
    let dir = std::env::temp_dir().join(format!("span-cli-config-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let config = dir.join("config.toml");
    std::fs::write(
        &config,
        "supergateway_port = 18123\ntunnel_provider = \"cloudflared\"\n",
    )
    .unwrap();

    let output = span()
        .args(["status", "--json", "--config"])
        .arg(&config)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);

    assert!(output.status.success());
    let value = parse_json(&output.stdout);
    assert_eq!(value["data"]["services"][0]["port"], 18123);
    assert_eq!(value["data"]["services"][1]["id"], "tunnel");
    assert_eq!(value["data"]["services"].as_array().unwrap().len(), 2);
}

#[test]
fn doctor_json_is_parseable_and_reports_items() {
    let output = span().args(["doctor", "--json"]).output().unwrap();
    let value = parse_json(&output.stdout);
    assert_eq!(value["schema_version"], 1);
    assert_eq!(value["command"], "doctor");
    assert_eq!(value["ok"], true);
    assert!(value["data"]["items"].as_array().unwrap().len() >= 4);
    let exit = output.status.code().unwrap();
    assert!(exit == 0 || exit == 1, "doctor exit code must be 0 or 1");
}

#[test]
fn invalid_config_path_fails_with_json_error_envelope() {
    let output = span()
        .args([
            "--json",
            "status",
            "--config",
            "/nonexistent/span/config.toml",
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let value = parse_json(&output.stdout);
    assert_eq!(value["ok"], false);
    assert_eq!(value["error"]["code"], 2);
}

#[test]
fn unknown_command_exits_with_usage_error() {
    span()
        .arg("nonsense")
        .assert()
        .code(2)
        .stderr(predicate::str::contains("unrecognized"));
}

#[test]
fn help_lists_the_read_only_commands() {
    span()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("doctor"))
        .stdout(predicate::str::contains("info"))
        .stdout(predicate::str::contains("status"));
}
