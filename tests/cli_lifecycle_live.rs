//! End-to-end lifecycle test against the real stack.
//!
//! Ignored by default: it needs `supergateway` and `cloudflared` on PATH (the
//! Docker verification image has both) and outbound network for the quick
//! tunnel. Run it with:
//!
//!     cargo test --test cli_lifecycle_live -- --ignored --nocapture
//!
//! Everything runs in a temporary `XDG_CONFIG_HOME`, so the operator's real
//! configuration and state are untouched.

#![cfg(unix)]

use assert_cmd::Command;
use serde_json::Value;
use std::io::Read;
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn temp_home() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("span-live-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

fn span(home: &Path) -> Command {
    let mut cmd = Command::cargo_bin("span").expect("span binary");
    cmd.env("XDG_CONFIG_HOME", home);
    cmd.env("SPAN_START_TIMEOUT", "90");
    cmd
}

fn parse_json(stdout: &[u8]) -> Value {
    serde_json::from_slice(stdout).expect("stdout is a JSON envelope")
}

fn wait_for_port(port: u16, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

fn write_fixture(home: &Path) -> (PathBuf, PathBuf, u16, u16) {
    let sg_port = free_port();
    let oauth_port = free_port();
    let app_dir = home.join("span");
    std::fs::create_dir_all(&app_dir).unwrap();

    let config = app_dir.join("config.toml");
    std::fs::write(
        &config,
        format!("supergateway_port = {sg_port}\noauth_port = {oauth_port}\n"),
    )
    .unwrap();

    let servers = app_dir.join("servers.json");
    // `sleep` keeps the stdio child alive without needing network; the test
    // verifies the supervision/HTTP surface, not MCP message handling.
    std::fs::write(
        &servers,
        r#"{
  "mcpServers": {
    "fixture": { "command": "sleep", "args": ["600"] }
  }
}"#,
    )
    .unwrap();

    (config, servers, sg_port, oauth_port)
}

#[test]
#[ignore = "requires supergateway + cloudflared on PATH and outbound network"]
fn full_lifecycle_round_trip() {
    let home = temp_home();
    let (config, _servers, sg_port, oauth_port) = write_fixture(&home);

    // --- start -------------------------------------------------------------
    let output = span(&home)
        .args(["--config"])
        .arg(&config)
        .args(["start", "--json"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "start failed: {}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let started = parse_json(&output.stdout);
    assert_eq!(started["command"], "start");
    assert_eq!(started["data"]["services"][0]["id"], "supergateway");
    assert!(
        started["data"]["supervisor_pid"].as_u64().unwrap() > 0,
        "supervisor pid must be published"
    );

    // --- status ------------------------------------------------------------
    let output = span(&home).args(["status", "--json"]).output().unwrap();
    assert!(output.status.success());
    let status = parse_json(&output.stdout);
    assert_eq!(status["data"]["running"], true);
    assert_eq!(status["data"]["status"], "running");
    assert_eq!(status["data"]["services"][0]["state"], "running");
    assert!(
        status["data"]["services"][0]["listening"]
            .as_bool()
            .unwrap()
    );

    // --- live ports --------------------------------------------------------
    assert!(
        wait_for_port(sg_port, Duration::from_secs(10)),
        "supergateway port {sg_port} must accept connections"
    );
    assert!(
        wait_for_port(oauth_port, Duration::from_secs(10)),
        "oauth port {oauth_port} must accept connections"
    );

    // --- logs --------------------------------------------------------------
    let output = span(&home).args(["logs", "-n", "200"]).output().unwrap();
    assert!(output.status.success());
    let logs = String::from_utf8_lossy(&output.stdout);
    assert!(logs.contains("supervise started"), "logs: {logs}");
    assert!(
        logs.contains("Supergateway") || logs.contains("tunnel"),
        "logs should mention services: {logs}"
    );

    // --- second start is rejected -----------------------------------------
    let output = span(&home)
        .args(["--config"])
        .arg(&config)
        .arg("start")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("already running"),
        "unexpected stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    // --- stop --------------------------------------------------------------
    let output = span(&home).args(["stop", "--json"]).output().unwrap();
    assert!(
        output.status.success(),
        "stop failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stopped = parse_json(&output.stdout);
    assert_eq!(stopped["data"]["stopped"], true);

    // Ports must be released promptly.
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && TcpStream::connect(("127.0.0.1", sg_port)).is_ok() {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(
        TcpStream::connect(("127.0.0.1", sg_port)).is_err(),
        "supergateway port must be closed after stop"
    );

    // --- status after stop -------------------------------------------------
    let output = span(&home).args(["status", "--json"]).output().unwrap();
    let status = parse_json(&output.stdout);
    assert_eq!(status["data"]["running"], false);
    assert_eq!(status["data"]["status"], "stopped");
    assert!(
        !home.join("span/state/stack.json").exists(),
        "state file must be removed on stop"
    );

    // --- stop again --------------------------------------------------------
    span(&home).arg("stop").assert().code(1);

    // --- log file is on disk ----------------------------------------------
    let log = home.join("span/logs/stack.log");
    let mut text = String::new();
    std::fs::File::open(&log)
        .expect("log file exists")
        .read_to_string(&mut text)
        .unwrap();
    assert!(text.contains("span supervise stopped"), "log tail: {text}");
    let mode = std::fs::metadata(&log).unwrap().permissions().mode() & 0o777;
    assert_eq!(
        mode & 0o002,
        0,
        "log must not be world-writable (mode {mode:o})"
    );

    let _ = std::fs::remove_dir_all(&home);
}
