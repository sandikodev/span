//! `status` command: merge supervisor state with live loopback probes.

use super::{Cli, CliError, EXIT_OK};
use crate::config::{AppConfig, default_config_toml_path};
use crate::output;
use crate::platform::detect::{check_loopback_port_free, check_tcp_reachable, detect_environment};
use crate::state::Presence;
use serde::Serialize;
use std::time::Duration;

#[derive(Serialize)]
struct ServiceStatus {
    id: String,
    state: String,
    port: u16,
    listening: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
}

#[derive(Serialize)]
struct StatusReport {
    running: bool,
    /// `running`, `stopped`, `stale`, or `unreadable`.
    status: &'static str,
    reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    supervisor_pid: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    started_at: Option<u64>,
    target: String,
    config_toml: String,
    config_exists: bool,
    tunnel_provider: String,
    services: Vec<ServiceStatus>,
    tunnel_url: Option<String>,
    log_path: String,
}

fn port_for(id: &str, cfg: &AppConfig) -> u16 {
    match id {
        "supergateway" => cfg.supergateway_port,
        _ => 0,
    }
}

fn live(listening: bool, port: u16) -> bool {
    port > 0 && listening
}

/// Health of the tunnel service, which has no loopback port to probe:
/// a public URL in state is the reachability signal, not a TCP dial.
/// Returns (reported state, detail).
fn tunnel_health(
    recorded_state: &str,
    recorded_detail: &Option<String>,
    tunnel_url: Option<&str>,
) -> (String, Option<String>) {
    match recorded_state {
        "running" if tunnel_url.is_some() => ("running".to_string(), None),
        "running" => (
            "unhealthy".to_string(),
            Some("tunnel process is running but no public URL has been assigned yet".to_string()),
        ),
        "starting" => ("starting".to_string(), tunnel_url.map(ToString::to_string)),
        other => (other.to_string(), recorded_detail.clone()),
    }
}

pub fn status(cli: &Cli) -> Result<u8, CliError> {
    let cfg = cli.load_config()?;
    let scan = detect_environment(&cfg.target);
    let config_toml = default_config_toml_path();
    let log_path = crate::state::stack_log_path();

    let inspect = crate::state::inspect();
    let (running, status_kind, reason, state) = match inspect {
        Err(err) => (false, "unreadable", err, None),
        Ok((Presence::Absent, _)) => (
            false,
            "stopped",
            "no supervisor state file (Span is not supervising a stack)".to_string(),
            None,
        ),
        Ok((Presence::Stale, Some(state))) => (
            false,
            "stale",
            format!(
                "supervisor pid {} is gone but left state behind; `span start` replaces it, `span stop` cleans it up",
                state.supervisor_pid
            ),
            Some(state),
        ),
        Ok((Presence::Running, Some(state))) => (
            true,
            "running",
            "supervisor is running".to_string(),
            Some(state),
        ),
        Ok((_, None)) => (false, "stopped", "no supervisor state".to_string(), None),
    };

    // Merge recorded state with live probes. A service that claims to be
    // running but does not accept connections is reported as unhealthy, not
    // silently trusted.
    let services = match &state {
        Some(state) => state
            .services
            .iter()
            .map(|entry| {
                let port = port_for(&entry.id, &cfg);
                // The tunnel has no loopback port; its assigned public
                // URL is the listening signal (see `tunnel_health`).
                let listening = if entry.id == "tunnel" {
                    state.tunnel_url.is_some()
                } else if port == 0 {
                    false
                } else {
                    check_tcp_reachable(port, Duration::from_millis(300))
                };
                let (service_state, detail) = if !running {
                    // The supervisor is gone; recorded "running" states are
                    // historical, not current.
                    ("stopped".to_string(), None)
                } else if entry.id == "tunnel" {
                    tunnel_health(&entry.state, &entry.detail, state.tunnel_url.as_deref())
                } else if entry.state == "running" && !live(listening, port) {
                    (
                        "unhealthy".to_string(),
                        Some(format!(
                            "state says running but 127.0.0.1:{port} is not accepting connections"
                        )),
                    )
                } else {
                    (entry.state.clone(), entry.detail.clone())
                };
                ServiceStatus {
                    id: entry.id.clone(),
                    state: service_state,
                    port,
                    listening,
                    detail,
                }
            })
            .collect(),
        None => ["supergateway", "tunnel"]
            .into_iter()
            .map(|id| {
                let port = port_for(id, &cfg);
                ServiceStatus {
                    id: id.to_string(),
                    state: "stopped".to_string(),
                    port,
                    listening: port > 0 && check_tcp_reachable(port, Duration::from_millis(300)),
                    detail: None,
                }
            })
            .collect(),
    };

    let report = StatusReport {
        running,
        status: status_kind,
        reason,
        supervisor_pid: state.as_ref().map(|state| state.supervisor_pid),
        started_at: state.as_ref().map(|state| state.started_at),
        target: state
            .as_ref()
            .map(|state| state.target.clone())
            .unwrap_or_else(|| scan.recommended.label()),
        config_toml: config_toml.display().to_string(),
        config_exists: config_toml.exists(),
        tunnel_provider: cfg.tunnel_provider.clone(),
        services,
        tunnel_url: state.as_ref().and_then(|state| state.tunnel_url.clone()),
        log_path: log_path.display().to_string(),
    };

    if cli.mode().is_json() {
        output::print_json("status", &report);
        return Ok(EXIT_OK);
    }

    println!("span status");
    let supervisor = match (report.running, report.supervisor_pid) {
        (true, Some(pid)) => format!("running (pid {pid})"),
        (_, Some(pid)) => format!("{} (pid {pid})", report.status),
        _ => report.status.to_string(),
    };
    let rows = vec![
        ("Supervisor".to_string(), supervisor),
        ("Detail".to_string(), report.reason.clone()),
        ("Target".to_string(), report.target.clone()),
        (
            "Tunnel provider".to_string(),
            report.tunnel_provider.clone(),
        ),
        (
            "Supergateway auth".to_string(),
            if cfg.has_native_supergateway_auth() {
                "API key configured (--apiKey/--apiKeyFile)".to_string()
            } else {
                "none — tunnel URL is unauthenticated".to_string()
            },
        ),
        (
            "config.toml".to_string(),
            format!(
                "{} ({})",
                report.config_toml,
                if report.config_exists {
                    "found"
                } else {
                    "not created yet — run `span config init` to persist defaults"
                }
            ),
        ),
        ("Log".to_string(), report.log_path.clone()),
    ];
    output::print_rows(&rows);

    println!("\nServices:");
    let width = report
        .services
        .iter()
        .map(|service| service.id.len())
        .max()
        .unwrap_or(0);
    for service in &report.services {
        let port = if service.port == 0 {
            "—".to_string()
        } else if service.listening {
            format!("127.0.0.1:{} listening", service.port)
        } else if check_loopback_port_free(service.port) {
            format!("127.0.0.1:{} free", service.port)
        } else {
            format!("127.0.0.1:{} in use", service.port)
        };
        let detail = service
            .detail
            .as_deref()
            .map(|detail| format!(" — {detail}"))
            .unwrap_or_default();
        println!(
            "  {:<width$}  {:<10} {port}{detail}",
            service.id,
            service.state,
            width = width
        );
    }

    if let Some(url) = &report.tunnel_url {
        println!("\nTunnel: {url}");
    }
    Ok(EXIT_OK)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tunnel_running_with_url_is_running() {
        let (state, detail) =
            tunnel_health("running", &None, Some("https://demo.trycloudflare.com"));
        assert_eq!(state, "running");
        assert_eq!(detail, None);
    }

    #[test]
    fn tunnel_running_without_url_is_unhealthy_without_fake_port() {
        let (state, detail) = tunnel_health("running", &None, None);
        assert_eq!(state, "unhealthy");
        let detail = detail.expect("unhealthy tunnel needs a reason");
        assert!(
            !detail.contains("127.0.0.1"),
            "tunnel has no loopback port; detail must not invent one: {detail}"
        );
    }

    #[test]
    fn tunnel_starting_with_url_surfaces_url() {
        let (state, detail) =
            tunnel_health("starting", &None, Some("https://demo.trycloudflare.com"));
        assert_eq!(state, "starting");
        assert_eq!(detail.as_deref(), Some("https://demo.trycloudflare.com"));
    }

    #[test]
    fn tunnel_failed_and_stopped_pass_through_with_detail() {
        let failed_detail = Some("exit code Some(1)".to_string());
        let (state, detail) = tunnel_health("failed", &failed_detail, None);
        assert_eq!(state, "failed");
        assert_eq!(detail, failed_detail);

        let (state, detail) = tunnel_health("stopped", &None, None);
        assert_eq!(state, "stopped");
        assert_eq!(detail, None);
    }
}
