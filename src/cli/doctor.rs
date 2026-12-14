//! `doctor` command: preflight report plus Span-specific items.

use super::{Cli, CliError, EXIT_FAILURE, EXIT_OK};
use crate::config::default_config_toml_path;
use crate::output;
use crate::platform::detect::detect_environment;
use crate::platform::preflight::{CheckStatus, OsCommandRunner, run_preflight};
use serde::Serialize;

#[derive(Serialize)]
struct DoctorItem {
    name: String,
    status: &'static str,
    detail: String,
    remediation: Option<String>,
}

#[derive(Serialize)]
struct DoctorReport {
    target: String,
    ok: bool,
    errors: usize,
    warnings: usize,
    items: Vec<DoctorItem>,
}

fn status_label(status: &CheckStatus) -> &'static str {
    match status {
        CheckStatus::Ok => "ok",
        CheckStatus::Warning => "warning",
        CheckStatus::Error => "error",
    }
}

/// Doctor honesty fix: the port-in-use warning fires precisely
/// because Span's own supervisor is running. When it is, the warning
/// is downgraded to Ok with the owning pid named, instead of telling
/// the user to stop a "conflicting process" that is Span.
fn annotate_own_port_items(
    items: &mut [DoctorItem],
    running_pid: Option<u32>,
    supergateway_port: u16,
) {
    let Some(pid) = running_pid else { return };
    for item in items.iter_mut() {
        let port = if item.name == format!("Port {supergateway_port}") {
            Some(supergateway_port)
        } else {
            None
        };
        if let Some(port) = port
            && item.status == "warning"
        {
            item.status = "ok";
            item.detail =
                format!("port {port} is in use by the running Span supervisor (pid {pid})");
            item.remediation = None;
        }
    }
}

pub fn doctor(cli: &Cli) -> Result<u8, CliError> {
    let cfg = cli.load_config()?;
    let scan = detect_environment(&cfg.target);
    let target = scan.recommended;
    let runner = OsCommandRunner;
    let report = run_preflight(&cfg, &target, &runner);

    let mut items = report
        .items
        .iter()
        .map(|item| DoctorItem {
            name: item.name.clone(),
            status: status_label(&item.status),
            detail: item.detail.clone(),
            remediation: item.remediation.clone(),
        })
        .collect::<Vec<_>>();

    // Tunnel exposure honesty: with no supergateway-native API key,
    // the public tunnel URL is unauthenticated — anyone holding it
    // can use every MCP server in servers.json. Span does not wrap
    // supergateway in an auth proxy anymore, so surface this plainly.
    if cfg.tunnel_provider == "cloudflared" && !cfg.has_native_supergateway_auth() {
        items.push(DoctorItem {
            name: "Tunnel exposure".to_string(),
            status: "warning",
            detail: "public tunnel reaches supergateway without an API key; anyone with the URL can use your MCP servers".to_string(),
            remediation: Some(
                "Add --apiKeyFile to supergateway_extra_args in config.toml (supergateway-native auth), or put an access policy on the tunnel provider."
                    .to_string(),
            ),
        });
    } else if cfg.tunnel_provider != "cloudflared" {
        items.push(DoctorItem {
            name: "Tunnel provider".to_string(),
            status: "warning",
            detail: format!("unknown tunnel provider '{}'", cfg.tunnel_provider),
            remediation: Some(
                "Supported providers: cloudflared. Fix tunnel_provider in config.toml.".to_string(),
            ),
        });
    }

    // Legacy pre-simplify OAuth keys deserialize but are ignored;
    // warn once so an old built-in-auth setup does not silently
    // become unauthenticated exposure.
    let cfg_path = cli.config.clone().unwrap_or_else(default_config_toml_path);
    if let Ok(text) = std::fs::read_to_string(&cfg_path)
        && text.contains("oauth_")
    {
        items.push(DoctorItem {
            name: "Legacy config".to_string(),
            status: "warning",
            detail:
                "config contains pre-simplify OAuth keys (oauth_mode/oauth_port/...), now ignored"
                    .to_string(),
            remediation: Some(
                "Remove the legacy keys. If you need authentication, set supergateway_extra_args with --apiKeyFile."
                    .to_string(),
            ),
        });
    }

    // Named-tunnel token file (Ep8): surface a missing token file as
    // a Warning instead of letting the tunnel fail silently later.
    // Aggregates only — the token path is shown, never its content.
    if let Some(token_path) = &cfg.tunnel_token_file {
        let (status, detail, remediation) = if token_path.is_file() {
            let host_note = match &cfg.tunnel_hostname {
                Some(host) => format!("hostname {host}"),
                None => "hostname from Cloudflare dashboard".to_string(),
            };
            (
                CheckStatus::Ok,
                format!(
                    "named tunnel token file present at {}; {host_note}",
                    token_path.display()
                ),
                None,
            )
        } else {
            (
                CheckStatus::Warning,
                format!("tunnel token file missing at {}", token_path.display()),
                Some(
                    "Create a tunnel in the Cloudflare ZeroTrust dashboard, save its token to this file (0600), route the hostname to the supergateway port — or run `span tunnel login`."
                        .to_string(),
                ),
            )
        };
        items.push(DoctorItem {
            name: "Named tunnel".to_string(),
            status: status_label(&status),
            detail,
            remediation,
        });
    }

    let running_pid = match crate::state::inspect() {
        Ok((crate::state::Presence::Running, Some(state))) => Some(state.supervisor_pid),
        _ => None,
    };
    annotate_own_port_items(&mut items, running_pid, cfg.supergateway_port);

    let errors = report
        .items
        .iter()
        .filter(|item| item.status == CheckStatus::Error)
        .count();
    let warnings = items.iter().filter(|item| item.status == "warning").count();

    let doctor = DoctorReport {
        target: target.label(),
        ok: errors == 0,
        errors,
        warnings,
        items,
    };

    if cli.mode().is_json() {
        output::print_json("doctor", &doctor);
    } else {
        println!("span doctor · target {}", doctor.target);
        for item in &doctor.items {
            println!("[{:<7}] {} — {}", item.status, item.name, item.detail);
            if let Some(remediation) = &item.remediation {
                println!("          ↳ {remediation}");
            }
        }
        println!(
            "\n{} error(s), {} warning(s)",
            doctor.errors, doctor.warnings
        );
    }

    if doctor.ok {
        Ok(EXIT_OK)
    } else {
        Ok(EXIT_FAILURE)
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn annotate_own_port_items_marks_own_ports_ok() {
        use super::{DoctorItem, annotate_own_port_items};
        let mut items = vec![
            DoctorItem {
                name: "Port 8000".to_string(),
                status: "warning",
                detail: "in use".to_string(),
                remediation: Some("Stop the conflicting process".to_string()),
            },
            DoctorItem {
                name: "Port 9999".to_string(),
                status: "warning",
                detail: "in use".to_string(),
                remediation: None,
            },
        ];
        annotate_own_port_items(&mut items, Some(4242), 8000);
        assert_eq!(items[0].status, "ok");
        assert!(items[0].detail.contains("4242"), "got: {}", items[0].detail);
        assert_eq!(items[0].remediation, None);
        // Unrelated port warning untouched.
        assert_eq!(items[1].status, "warning");

        // No running supervisor: warnings stay warnings.
        let mut items2 = vec![DoctorItem {
            name: "Port 8000".to_string(),
            status: "warning",
            detail: "in use".to_string(),
            remediation: None,
        }];
        annotate_own_port_items(&mut items2, None, 8000);
        assert_eq!(items2[0].status, "warning");
    }
}
