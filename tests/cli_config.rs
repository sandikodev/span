//! Contract tests for `span config init`.
//!
//! Runs the real binary against a temporary XDG_CONFIG_HOME so the
//! operator's real configuration is untouched. Offline.
//!
//! Platform note: `dirs::config_dir` honors XDG_CONFIG_HOME on Unix
//! but uses the Roaming profile on Windows, so the default-path test
//! is Unix-only; the explicit `--config` path test is portable and
//! carries the human+JSON assertions everywhere.

use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::Value;
use std::path::{Path, PathBuf};

fn temp_home(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("span-config-test-{tag}-{}", std::process::id()));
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

#[cfg(unix)]
#[test]
fn config_init_creates_default_config_exactly_once() {
    let home = temp_home("init-json");
    let output = span_in(&home)
        .args(["config", "init", "--json"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "config init failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value = parse_json(&output.stdout);
    assert_eq!(value["command"], "config");
    assert_eq!(value["data"]["created"], true);

    // The config dir is platform-defined: trust the reported path.
    let path = PathBuf::from(value["data"]["path"].as_str().expect("path string"));
    let content = std::fs::read_to_string(&path).expect("config file written");
    assert!(
        content.contains("supergateway_port = 8000"),
        "got: {content}"
    );
    assert!(
        content.contains("tunnel_provider = \"cloudflared\""),
        "got: {content}"
    );
    assert!(
        !content.contains("oauth_port"),
        "legacy oauth keys must not be written: {content}"
    );

    // Second run must not clobber an existing file.
    std::fs::write(&path, "# operator marker\n").unwrap();
    let output = span_in(&home)
        .args(["config", "init", "--json"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let value = parse_json(&output.stdout);
    assert_eq!(value["data"]["created"], false);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "# operator marker\n"
    );

    // And `span info` now reports the config as existing.
    let output = span_in(&home).args(["info", "--json"]).output().unwrap();
    assert!(output.status.success());
    let value = parse_json(&output.stdout);
    assert_eq!(value["data"]["paths"]["config_exists"], true);
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn config_init_honors_custom_config_path() {
    let home = temp_home("init-custom-path");
    let custom = home.join("nested").join("custom.toml");

    // Human mode first: reports creation at the custom path.
    span_in(&home)
        .args(["--config", custom.to_str().unwrap(), "config", "init"])
        .assert()
        .success()
        .stdout(predicate::str::contains("custom.toml"))
        .stdout(predicate::str::contains("created"));
    assert!(custom.exists(), "custom config file must be created");

    // JSON second run on a marked file: no clobber, created=false.
    std::fs::write(&custom, "# operator marker\n").unwrap();
    let output = span_in(&home)
        .args([
            "--config",
            custom.to_str().unwrap(),
            "config",
            "init",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "custom-path config init failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value = parse_json(&output.stdout);
    assert_eq!(value["data"]["created"], false);
    assert_eq!(
        value["data"]["path"].as_str().unwrap_or_default(),
        custom.display().to_string()
    );
    assert_eq!(
        std::fs::read_to_string(&custom).unwrap(),
        "# operator marker\n"
    );
    let _ = std::fs::remove_dir_all(&home);
}
