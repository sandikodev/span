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
fn uninstall_dry_run_lists_paths_and_purge_needs_yes() {
    let home = temp_home("uninstall");
    let data_home = home.join("data");
    let config_home = home.join("config");
    // Pre-seed managed runtimes + user config markers.
    let runtimes = data_home.join("span").join("runtimes");
    std::fs::create_dir_all(&runtimes).unwrap();
    std::fs::write(runtimes.join("marker.txt"), "managed").unwrap();
    let config_dir = config_home.join("span");
    std::fs::create_dir_all(&config_dir).unwrap();
    std::fs::write(config_dir.join("config.toml"), "# mine\n").unwrap();

    let mut cmd = span_in(&home);
    cmd.env("XDG_DATA_HOME", &data_home)
        .env("XDG_CONFIG_HOME", &config_home);

    let output = cmd
        .args(["uninstall", "--dry-run", "--json"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "dry-run failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value = parse_json(&output.stdout);
    assert_eq!(value["data"]["dry_run"], true);
    assert_eq!(value["data"]["purged"], false);
    let paths: Vec<String> = value["data"]["paths"]
        .as_array()
        .expect("paths array")
        .iter()
        .map(|p| p["path"].as_str().unwrap_or_default().to_string())
        .collect();
    assert!(
        paths.iter().any(|p| p.contains("runtimes")),
        "managed runtimes must be listed: {paths:?}"
    );
    assert!(
        runtimes.join("marker.txt").exists(),
        "dry-run must not delete"
    );

    // Purge without --yes must refuse.
    let mut cmd = span_in(&home);
    cmd.env("XDG_DATA_HOME", &data_home)
        .env("XDG_CONFIG_HOME", &config_home);
    let output = cmd
        .args(["uninstall", "--purge", "--json"])
        .output()
        .unwrap();
    assert!(!output.status.success(), "purge without --yes must refuse");
    assert!(runtimes.join("marker.txt").exists());

    // Purge with --yes removes managed runtimes AND the config dir.
    let mut cmd = span_in(&home);
    cmd.env("XDG_DATA_HOME", &data_home)
        .env("XDG_CONFIG_HOME", &config_home);
    let output = cmd
        .args(["uninstall", "--purge", "--yes", "--json"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "purge failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value = parse_json(&output.stdout);
    assert_eq!(value["data"]["purged"], true);
    assert!(!runtimes.exists(), "managed runtimes removed");
    assert!(!config_dir.exists(), "config dir purged");
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn uninstall_purge_without_yes_is_usage_error_exit2() {
    let home = temp_home("uninstall-exit2");
    let output = span_in(&home)
        .args(["uninstall", "--purge"])
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(2),
        "purge without --yes must be a usage error (exit 2), got {:?}: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn help_lists_setup_config_tunnel_and_uninstall() {
    span_in(&temp_home("help"))
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("setup"))
        .stdout(predicate::str::contains("config"))
        .stdout(predicate::str::contains("tunnel"))
        .stdout(predicate::str::contains("uninstall"))
        .stdout(predicate::str::contains("--install-missing"));
}

#[test]
fn uninstall_classifies_token_file_preserved_vs_in_plan() {
    let home = temp_home("uninstall-preserved");
    let data_home = home.join("data");
    let config_home = home.join("config");
    let config_dir = config_home.join("span");
    std::fs::create_dir_all(&config_dir).unwrap();
    // Token OUTSIDE span dirs: preserved by purge.
    let external_token = home.join("secrets").join("cf-token");
    std::fs::create_dir_all(external_token.parent().unwrap()).unwrap();
    std::fs::write(&external_token, "token-outside\n").unwrap();
    std::fs::write(
        config_dir.join("config.toml"),
        format!("tunnel_token_file = \"{}\"\n", external_token.display()),
    )
    .unwrap();

    let mut cmd = span_in(&home);
    cmd.env("XDG_DATA_HOME", &data_home)
        .env("XDG_CONFIG_HOME", &config_home);
    let output = cmd
        .args(["uninstall", "--purge", "--dry-run", "--json"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value = parse_json(&output.stdout);
    let preserved: Vec<String> = value["data"]["preserved_external"]
        .as_array()
        .expect("preserved_external array")
        .iter()
        .map(|v| v.as_str().unwrap_or_default().to_string())
        .collect();
    assert!(
        preserved.iter().any(|p| p.contains("cf-token")),
        "external token must be classified preserved: {preserved:?}"
    );
    let deleted: Vec<String> = value["data"]["deleted_in_plan"]
        .as_array()
        .expect("deleted_in_plan array")
        .iter()
        .map(|v| v.as_str().unwrap_or_default().to_string())
        .collect();
    assert!(deleted.is_empty(), "nothing in-plan yet: {deleted:?}");

    // Token INSIDE the config dir: purge will delete it — must be
    // reported as deleted-in-plan, never as preserved.
    let inside_token = config_dir.join("cf-token");
    std::fs::write(&inside_token, "token-inside\n").unwrap();
    std::fs::write(
        config_dir.join("config.toml"),
        format!("tunnel_token_file = \"{}\"\n", inside_token.display()),
    )
    .unwrap();
    let mut cmd = span_in(&home);
    cmd.env("XDG_DATA_HOME", &data_home)
        .env("XDG_CONFIG_HOME", &config_home);
    let output = cmd
        .args(["uninstall", "--purge", "--dry-run", "--json"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let value = parse_json(&output.stdout);
    let preserved: Vec<String> = value["data"]["preserved_external"]
        .as_array()
        .expect("preserved_external array")
        .iter()
        .map(|v| v.as_str().unwrap_or_default().to_string())
        .collect();
    assert!(
        preserved.is_empty(),
        "in-plan token must not claim preserved: {preserved:?}"
    );
    let deleted: Vec<String> = value["data"]["deleted_in_plan"]
        .as_array()
        .expect("deleted_in_plan array")
        .iter()
        .map(|v| v.as_str().unwrap_or_default().to_string())
        .collect();
    assert!(
        deleted.iter().any(|p| p.contains("cf-token")),
        "in-plan token must be listed as deleted: {deleted:?}"
    );
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn uninstall_classifies_external_passcode_file_by_location() {
    let home = temp_home("uninstall-extpass");
    let data_home = home.join("data");
    let config_home = home.join("config");
    let config_dir = config_home.join("span");
    std::fs::create_dir_all(&config_dir).unwrap();
    // External passcode file OUTSIDE span dirs -> preserved.
    let ext_pass = home.join("secrets").join("ext-pass.txt");
    std::fs::create_dir_all(ext_pass.parent().unwrap()).unwrap();
    std::fs::write(&ext_pass, "external-pass\n").unwrap();
    // Tunnel token INSIDE config dir -> deleted with purge.
    let inside_token = config_dir.join("cf-token");
    std::fs::write(&inside_token, "token-inside\n").unwrap();
    std::fs::write(
        config_dir.join("config.toml"),
        format!(
            "tunnel_token_file = \"{}\"\nexternal_oauth_passcode_file = \"{}\"\n",
            inside_token.display(),
            ext_pass.display()
        ),
    )
    .unwrap();

    let mut cmd = span_in(&home);
    cmd.env("XDG_DATA_HOME", &data_home)
        .env("XDG_CONFIG_HOME", &config_home);
    let output = cmd
        .args(["uninstall", "--purge", "--dry-run", "--json"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value = parse_json(&output.stdout);
    let preserved: Vec<String> = value["data"]["preserved_external"]
        .as_array()
        .expect("preserved_external array")
        .iter()
        .map(|v| v.as_str().unwrap_or_default().to_string())
        .collect();
    assert!(
        preserved.iter().any(|p| p.contains("ext-pass.txt")),
        "external passcode file must be preserved: {preserved:?}"
    );
    let deleted: Vec<String> = value["data"]["deleted_in_plan"]
        .as_array()
        .expect("deleted_in_plan array")
        .iter()
        .map(|v| v.as_str().unwrap_or_default().to_string())
        .collect();
    assert!(
        deleted.iter().any(|p| p.contains("cf-token")),
        "in-plan token must be listed deleted: {deleted:?}"
    );
    let _ = std::fs::remove_dir_all(&home);
}
