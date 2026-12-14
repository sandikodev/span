//! Read-only inspection commands: `version`, `info`, `status`, `doctor`.

use super::{Cli, CliError, EXIT_FAILURE, EXIT_OK};
use crate::config::{
    AppConfig, OAuthMode, TargetPreference, default_app_dir, default_config_toml_path,
    default_servers_json_path,
};
use crate::oauth::store::{
    MAX_CLIENTS, MAX_REFRESH_AGE_SECS, MIN_PASSCODE_CHARS, client_count_from_dir, now_secs,
    passcode_info_from_dir, refresh_lifetime_summary_from_dir,
};
use crate::output::{self, Mode};
use crate::platform::detect::{
    check_loopback_port_free, check_tcp_reachable, detect_environment,
    detect_running_in_wsl_distro, resolve_binary_in_target,
};
use crate::platform::preflight::{CheckStatus, CommandRunner, OsCommandRunner, run_preflight};
use crate::platform::{ResolvedTarget, TargetEnv};
use crate::state::Presence;
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

const SCHEMA_VERSION: u32 = crate::output::SCHEMA_VERSION;

#[derive(Serialize)]
struct VersionInfo {
    name: &'static str,
    version: &'static str,
    commit: &'static str,
    rustc: &'static str,
    target: &'static str,
    features: Vec<&'static str>,
    schema_version: u32,
}

fn version_info() -> VersionInfo {
    let mut features = vec!["cli"];
    if cfg!(feature = "gui") {
        features.push("gui");
    }
    VersionInfo {
        name: env!("CARGO_PKG_NAME"),
        version: env!("CARGO_PKG_VERSION"),
        commit: option_env!("SPAN_GIT_COMMIT").unwrap_or("unknown"),
        rustc: option_env!("SPAN_RUSTC_VERSION").unwrap_or("unknown"),
        target: option_env!("SPAN_BUILD_TARGET").unwrap_or(std::env::consts::ARCH),
        features,
        schema_version: SCHEMA_VERSION,
    }
}

pub fn version(mode: Mode) -> Result<u8, CliError> {
    let info = version_info();
    if mode.is_json() {
        output::print_json("version", &info);
    } else {
        println!("span {} ({})", info.version, info.commit);
        println!("rustc {} · target {}", info.rustc, info.target);
        println!("features: {}", info.features.join(", "));
    }
    Ok(EXIT_OK)
}

#[derive(Serialize)]
struct OsInfo {
    os: &'static str,
    arch: &'static str,
    family: &'static str,
    distro: String,
}

#[derive(Serialize)]
struct EnvironmentInfo {
    native: bool,
    wsl_distro: Option<String>,
}

#[derive(Serialize)]
struct PathsInfo {
    config_dir: String,
    config_toml: String,
    config_exists: bool,
    servers_json: String,
    servers_exists: bool,
    state_dir: String,
    logs_dir: String,
}

#[derive(Serialize)]
struct TargetsInfo {
    preference: String,
    recommended: String,
    available: Vec<String>,
}

#[derive(Serialize)]
struct ToolInfo {
    name: &'static str,
    found: bool,
    path: Option<String>,
    version: Option<String>,
}

#[derive(Serialize)]
struct InfoReport {
    version: &'static str,
    commit: &'static str,
    os: OsInfo,
    environment: EnvironmentInfo,
    paths: PathsInfo,
    targets: TargetsInfo,
    tools: Vec<ToolInfo>,
}

fn os_label() -> String {
    if cfg!(target_os = "windows") {
        return "Windows".to_string();
    }
    if let Ok(raw) = std::fs::read_to_string("/etc/os-release") {
        for line in raw.lines() {
            if let Some(value) = line.strip_prefix("PRETTY_NAME=") {
                return value.trim_matches('"').to_string();
            }
        }
    }
    std::env::consts::OS.to_string()
}

fn preference_label(preference: &TargetPreference) -> String {
    match preference {
        TargetPreference::Auto => "auto".to_string(),
        TargetPreference::Native => "native".to_string(),
        TargetPreference::Wsl(Some(distro)) => format!("wsl:{distro}"),
        TargetPreference::Wsl(None) => "wsl:auto".to_string(),
    }
}

fn first_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_string)
}

fn tool_info(target: &ResolvedTarget, name: &'static str) -> ToolInfo {
    let path = resolve_binary_in_target(target, name);
    let runner = OsCommandRunner;
    let result = runner.run(&TargetEnv::from(target), name, &["--version"]);
    let version = first_line(&result.stdout).or_else(|| first_line(&result.stderr));
    let found = path.is_some() || result.ok || version.is_some();
    ToolInfo {
        name,
        found,
        path,
        version: if found { version } else { None },
    }
}

fn build_info(cli: &Cli) -> Result<InfoReport, CliError> {
    let cfg = cli.load_config()?;
    let scan = detect_environment(&cfg.target);
    let config_toml = default_config_toml_path();
    let servers_json = default_servers_json_path();
    let app_dir = default_app_dir();

    let recommended = scan.recommended.clone();
    let available = scan
        .available_targets
        .iter()
        .map(ResolvedTarget::label)
        .collect::<Vec<_>>();

    let tools = ["bun", "node", "supergateway", "cloudflared"]
        .into_iter()
        .map(|name| tool_info(&recommended, name))
        .collect::<Vec<_>>();

    let info = version_info();
    Ok(InfoReport {
        version: info.version,
        commit: info.commit,
        os: OsInfo {
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
            family: std::env::consts::FAMILY,
            distro: os_label(),
        },
        environment: EnvironmentInfo {
            native: !cfg!(target_os = "windows"),
            wsl_distro: detect_running_in_wsl_distro(),
        },
        paths: PathsInfo {
            config_dir: app_dir.display().to_string(),
            config_exists: config_toml.exists(),
            config_toml: config_toml.display().to_string(),
            servers_exists: servers_json.exists(),
            servers_json: servers_json.display().to_string(),
            state_dir: crate::config::state_dir().display().to_string(),
            logs_dir: crate::config::logs_dir().display().to_string(),
        },
        targets: TargetsInfo {
            preference: preference_label(&cfg.target),
            recommended: recommended.label(),
            available,
        },
        tools,
    })
}

pub fn info(cli: &Cli) -> Result<u8, CliError> {
    let report = build_info(cli)?;
    if cli.mode().is_json() {
        output::print_json("info", &report);
        return Ok(EXIT_OK);
    }

    println!("span {} ({})", report.version, report.commit);
    let rows = vec![
        (
            "Platform".to_string(),
            format!(
                "{} ({}, {})",
                report.os.distro, report.os.family, report.os.arch
            ),
        ),
        (
            "Environment".to_string(),
            match &report.environment.wsl_distro {
                Some(distro) => format!("WSL: {distro}"),
                None => "native".to_string(),
            },
        ),
        ("Target".to_string(), report.targets.recommended.clone()),
        ("Available".to_string(), report.targets.available.join(", ")),
        ("Config dir".to_string(), report.paths.config_dir.clone()),
        (
            "config.toml".to_string(),
            format!(
                "{} ({})",
                report.paths.config_toml,
                if report.paths.config_exists {
                    "found"
                } else {
                    "not created yet — run `span config init` to persist defaults"
                }
            ),
        ),
        (
            "servers.json".to_string(),
            format!(
                "{} ({})",
                report.paths.servers_json,
                if report.paths.servers_exists {
                    "found"
                } else {
                    "missing"
                }
            ),
        ),
    ];
    output::print_rows(&rows);

    println!("\nTools on target:");
    for tool in &report.tools {
        if tool.found {
            println!(
                "  {:<13} {}{}",
                tool.name,
                tool.version.as_deref().unwrap_or("(version unknown)"),
                tool.path
                    .as_deref()
                    .map(|p| format!("  [{p}]"))
                    .unwrap_or_default()
            );
        } else {
            println!("  {:<13} not found", tool.name);
        }
    }
    Ok(EXIT_OK)
}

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
    oauth_mode: &'static str,
    services: Vec<ServiceStatus>,
    tunnel_url: Option<String>,
    log_path: String,
}

fn port_for(id: &str, cfg: &AppConfig) -> u16 {
    match id {
        "supergateway" => cfg.supergateway_port,
        "oauth" => cfg.oauth_port,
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

    let oauth_mode = match &cfg.oauth_mode {
        OAuthMode::BuiltIn => "built-in",
        OAuthMode::External { .. } => "external",
        OAuthMode::Disabled => "disabled",
    };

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
        None => ["supergateway", "oauth", "tunnel"]
            .into_iter()
            .map(|id| {
                let port = port_for(id, &cfg);
                ServiceStatus {
                    id: id.to_string(),
                    state: if id == "oauth" && oauth_mode == "disabled" {
                        "disabled".to_string()
                    } else {
                        "stopped".to_string()
                    },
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
        oauth_mode,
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
        ("OAuth mode".to_string(), report.oauth_mode.to_string()),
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

/// Doctor honesty fix: the port-in-use warnings fire precisely
/// because Span's own supervisor is running. When it is, those two
/// warnings are downgraded to Ok with the owning pid named, instead
/// of telling the user to stop a "conflicting process" that is Span.
fn annotate_own_port_items(
    items: &mut [DoctorItem],
    running_pid: Option<u32>,
    supergateway_port: u16,
    oauth_port: u16,
) {
    let Some(pid) = running_pid else { return };
    for item in items.iter_mut() {
        let port = if item.name == format!("Port {supergateway_port}") {
            Some(supergateway_port)
        } else if item.name == format!("Port {oauth_port}") {
            Some(oauth_port)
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

    // Refresh-token absolute lifetimes (aggregate counts only, raw read of
    // the canonical OAuth dir — the same dir StackController uses). Omitted
    // when OAuth is disabled or no refresh tokens exist. A Warning here
    // counts toward `warnings` but, like every warning, never flips `ok`.
    if !matches!(cfg.oauth_mode, OAuthMode::Disabled)
        && let Some(summary) = refresh_lifetime_summary_from_dir(&default_app_dir())
    {
        let now = now_secs();
        let near_deadline = summary
            .nearest_deadline
            .is_some_and(|deadline| deadline < now.saturating_add(30 * 24 * 60 * 60));
        let status = if summary.legacy_count > 0 || near_deadline {
            CheckStatus::Warning
        } else {
            CheckStatus::Ok
        };
        let days_remaining = match summary.nearest_deadline {
            Some(deadline) => (deadline.saturating_sub(now) / 86_400).to_string(),
            None => "unknown".to_string(),
        };
        items.push(DoctorItem {
            name: "Refresh-token lifetimes".to_string(),
            status: status_label(&status),
            detail: format!(
                "{} refresh token(s), {} legacy (no issued_at); nearest maximum-lifetime deadline in {}d (cap {}d)",
                summary.total,
                summary.legacy_count,
                days_remaining,
                MAX_REFRESH_AGE_SECS / 86_400
            ),
            remediation: Some(
                "Re-authorize before the deadline; regenerate the passcode if a leak is suspected."
                    .to_string(),
            ),
        });
    }

    // Passcode length (Ep7): driven by file presence, not OAuthMode.
    // `OAuthStore::load_or_init` runs unconditionally in
    // `StackController::new` (src/supervisor/stack.rs:125) for every
    // mode, so a <8-char passcode file bricks startup in BuiltIn,
    // External, and Disabled alike — present-file-driven so doctor
    // predicts that failure in every mode. Raw read, length only:
    // never the passcode content. Omitted when the file is
    // missing/unreadable (generated at start).
    if let Some(chars) = passcode_info_from_dir(&default_app_dir()) {
        let passcode_path = default_app_dir().join(".oauth-passcode");
        let (status, detail, remediation) = if chars < MIN_PASSCODE_CHARS {
            (
                CheckStatus::Error,
                format!(
                    "passcode file at {} is too short ({chars} chars, minimum {MIN_PASSCODE_CHARS})",
                    passcode_path.display()
                ),
                Some(
                    "Lengthen the passcode in place keeping the file 0600, or delete the file and restart to regenerate one; clients/tokens are unaffected by lengthening in place."
                        .to_string(),
                ),
            )
        } else {
            (
                CheckStatus::Ok,
                format!(
                    "passcode file at {} has {chars} chars (minimum {MIN_PASSCODE_CHARS})",
                    passcode_path.display()
                ),
                None,
            )
        };
        items.push(DoctorItem {
            name: "OAuth passcode".to_string(),
            status: status_label(&status),
            detail,
            remediation,
        });
    }

    // Client count near the DCR cap (Ep7): the 64-client limit is
    // enforced by built-in registration (which now rejects instead of
    // evicting), so warn as it approaches. Aggregate count only.
    // Omitted below the threshold or when state is missing/unparseable.
    if matches!(cfg.oauth_mode, OAuthMode::BuiltIn)
        && let Some(count) = client_count_from_dir(&default_app_dir())
        && count >= 56
    {
        items.push(DoctorItem {
            name: "OAuth clients".to_string(),
            status: status_label(&CheckStatus::Warning),
            detail: format!("{count}/{MAX_CLIENTS} clients registered (limit {MAX_CLIENTS})"),
            remediation: Some(
                "New client registration will be rejected at the limit; remove stale clients from oauth-state.json on this device if needed."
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
                    "Create a tunnel in the Cloudflare ZeroTrust dashboard, save its token to this file (0600), route the hostname to the OAuth port — or run `span tunnel login`."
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
    annotate_own_port_items(
        &mut items,
        running_pid,
        cfg.supergateway_port,
        cfg.oauth_port,
    );

    // Count errors after appending doctor items (and the own-port
    // annotation above) so a doctor-added Error item flips `ok`.
    // Equivalent for preflight items: `items` starts as their map.
    let errors = items.iter().filter(|item| item.status == "error").count();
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

#[derive(Serialize)]
struct ConfigInitReport {
    path: String,
    created: bool,
    servers_path: String,
    servers_created: bool,
}

/// `span config init`: write a default config.toml when none exists at
/// the selected path (never overwrites). Honors the global --config.
pub fn config_init(cli: &Cli) -> Result<u8, CliError> {
    let path = cli.config.clone().unwrap_or_else(default_config_toml_path);
    let created = AppConfig::write_default_config_if_missing(&path).map_err(CliError::failure)?;
    // Starter servers.json goes where the (existing or just-written)
    // config.toml points, unless --servers overrides explicitly.
    let servers_path = if let Some(servers) = &cli.servers {
        servers.clone()
    } else if path.exists() {
        match AppConfig::load_from(&path) {
            Ok(cfg) => cfg.config_path,
            Err(e) => {
                return Err(CliError::failure(format!(
                    "existing config {} could not be parsed to locate servers.json: {e}",
                    path.display()
                )));
            }
        }
    } else {
        AppConfig::default().config_path
    };
    let servers_created =
        AppConfig::write_starter_servers_if_missing(&servers_path).map_err(CliError::failure)?;
    let report = ConfigInitReport {
        servers_path: servers_path.display().to_string(),
        servers_created,
        path: path.display().to_string(),
        created,
    };
    if cli.mode().is_json() {
        output::print_json("config", &report);
    } else if created {
        println!(
            "created {} (defaults; edit it, then run `span doctor`)",
            report.path
        );
    } else {
        println!("{} already exists (left untouched)", report.path);
    }
    if !cli.mode().is_json() && report.servers_created {
        println!(
            "created starter {} (demo filesystem folder only — edit it to expose your own paths)",
            report.servers_path
        );
    }
    Ok(EXIT_OK)
}

/// `span setup`: report component detection; with --install-missing,
/// download missing components (pinned + checksum-verified) into the
/// Span-managed runtime dir — no system package manager required.
pub fn setup(cli: &Cli, install_missing: bool) -> Result<u8, CliError> {
    let mut installed: Vec<String> = Vec::new();
    if install_missing {
        installed = crate::platform::runtime::install_missing(|line| {
            if !cli.mode().is_json() {
                println!("{line}");
            }
        })
        .map_err(CliError::failure)?;
    }
    let components = crate::platform::runtime::detect_components();
    let all_found = components.iter().all(|c| c.found);
    let still_missing = install_missing && !all_found;
    if cli.mode().is_json() {
        // Exactly one envelope: on the still-missing error path the
        // error envelope (printed by main) is the only output.
        if !still_missing {
            output::print_json(
                "setup",
                &serde_json::json!({ "components": components, "installed": installed }),
            );
        }
    } else {
        for c in &components {
            let state = if c.found { "found  " } else { "MISSING" };
            let detail = match (&c.path, &c.version) {
                (Some(path), Some(version)) => {
                    format!("{state} {} ({version}) [{}]", c.source, path)
                }
                (Some(path), None) => format!("{state} {path} [{}]", c.source, path = path),
                _ => format!("{state} [{}]", c.source),
            };
            println!("{:<14} {}", c.name, detail);
        }
        if !installed.is_empty() {
            println!("installed: {}", installed.join(", "));
        }
        if !all_found && !install_missing {
            println!(
                "hint: run `span setup --install-missing` to download missing components (checksum-verified, no package manager needed)"
            );
        }
    }
    if still_missing {
        return Err(CliError::failure(
            "required components still missing after install attempt; see output above",
        ));
    }
    Ok(EXIT_OK)
}

#[derive(Clone, Serialize)]
struct UninstallPath {
    path: String,
    exists: bool,
    size_bytes: u64,
}

#[derive(Serialize)]
struct UninstallReport {
    dry_run: bool,
    purged: bool,
    paths: Vec<UninstallPath>,
    /// External user files (e.g. Cloudflare tunnel token) that purge
    /// deliberately does NOT delete.
    preserved_external: Vec<String>,
    /// Candidate external files found INSIDE the purge roots: these
    /// are deleted with the purge (never reported as preserved).
    deleted_in_plan: Vec<String>,
}

/// `span uninstall`: remove Span-managed runtimes; with `--purge
/// --yes` also remove the whole config dir (state, tokens,
/// passcodes, keys). Refuses while the supervisor is running
/// (it would recreate state immediately). System/bundled runtimes
/// outside Span-managed dirs are never touched.
pub fn uninstall(cli: &Cli, dry_run: bool, purge: bool, yes: bool) -> Result<u8, CliError> {
    let check_not_running = || -> Result<(), CliError> {
        match crate::state::inspect() {
            Ok((crate::state::Presence::Running, _)) => Err(CliError::failure(
                "Span supervisor is running; run `span stop` first",
            )),
            Ok(_) => Ok(()),
            Err(e) => Err(CliError::failure(e)),
        }
    };
    check_not_running()?;
    let plan = crate::platform::runtime::uninstall_plan(
        &crate::platform::runtime::managed_root(),
        &default_app_dir(),
        purge,
    );
    // Classify external secret files against the plan roots BEFORE
    // deleting anything: only truly-outside files are preserved;
    // files inside the purge roots are reported as deleted.
    let loaded_cfg = cli.load_config().ok();
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(cfg) = &loaded_cfg {
        if let Some(p) = &cfg.tunnel_token_file {
            candidates.push(p.clone());
        }
        if let Some(p) = &cfg.external_oauth_passcode_file {
            candidates.push(p.clone());
        }
    }
    let absolutize = |p: &Path| {
        if p.is_absolute() {
            p.to_path_buf()
        } else {
            std::env::current_dir()
                .map(|cwd| cwd.join(p))
                .unwrap_or_else(|_| p.to_path_buf())
        }
    };
    // Canonicalize where things exist so `..` segments and symlinked
    // parents cannot misclassify preserved-vs-deleted; lexical
    // absolutized comparison is the fallback for missing paths.
    let roots_canon: Vec<PathBuf> = plan
        .iter()
        .map(|r| {
            let abs = absolutize(r);
            fs::canonicalize(&abs).unwrap_or(abs)
        })
        .collect();
    let (preserved_abs, deleted_abs): (Vec<PathBuf>, Vec<PathBuf>) = candidates
        .iter()
        .map(|c| {
            let abs = absolutize(c);
            fs::canonicalize(&abs).unwrap_or(abs)
        })
        .partition(|abs| !roots_canon.iter().any(|root| abs.starts_with(root)));
    let preserved_external: Vec<String> = preserved_abs
        .iter()
        .map(|p| p.display().to_string())
        .collect();
    let deleted_in_plan: Vec<String> = deleted_abs
        .iter()
        .map(|p| p.display().to_string())
        .collect();
    // Snapshot the listing BEFORE any deletion so the final report
    // describes what was removed, not the empty aftermath.
    let snapshot: Vec<UninstallPath> = plan
        .iter()
        .map(|p| UninstallPath {
            size_bytes: crate::platform::runtime::dir_size_bytes(p),
            exists: p.symlink_metadata().is_ok(),
            path: p.display().to_string(),
        })
        .collect();
    let print_report = |report: &UninstallReport| {
        if cli.mode().is_json() {
            output::print_json("uninstall", report);
        } else {
            for entry in &report.paths {
                println!(
                    "{} ({}, {} bytes)",
                    entry.path,
                    if entry.exists { "present" } else { "absent" },
                    entry.size_bytes
                );
            }
            if purge {
                println!(
                    "warning: purge deletes settings, passcode and ALL client tokens — every AI client must sign in again; this cannot be undone."
                );
            }
            for ext in &report.preserved_external {
                println!("preserved (external, not deleted): {ext}");
            }
            for gone in &report.deleted_in_plan {
                if report.purged {
                    println!("deleted (was inside purge area): {gone}");
                } else {
                    println!("will be deleted (inside purge area): {gone}");
                }
            }
            if report.purged {
                println!("removed Span-managed data");
            }
        }
    };
    let mut report = UninstallReport {
        dry_run,
        purged: false,
        paths: snapshot,
        preserved_external,
        deleted_in_plan,
    };
    if dry_run {
        print_report(&report);
        return Ok(EXIT_OK);
    }
    if purge && !yes {
        // JSON mode: only the error envelope (printed by main), no
        // success envelope before it.
        if !cli.mode().is_json() {
            print_report(&report);
        }
        return Err(CliError::usage(
            "refusing to purge user data without --yes (state, tokens and passcodes would be deleted)",
        ));
    }
    // Re-inspect immediately before removal (TOCTOU shrink): a
    // supervisor started after the first check must block deletion.
    check_not_running()?;
    crate::platform::runtime::remove_span_data(purge).map_err(CliError::failure)?;
    report.purged = true;
    print_report(&report);
    Ok(EXIT_OK)
}

/// `span tunnel login`: run `cloudflared tunnel login`, which opens
/// the Cloudflare browser auth flow and writes the origin certificate
/// to ~/.cloudflared/cert.pem. Inherits stdio (the URL/findings are
/// printed by cloudflared itself). Managed cloudflared installs are
/// on PATH via ensure_managed_path at startup.
pub fn tunnel_login(cli: &Cli) -> Result<u8, CliError> {
    let status = std::process::Command::new("cloudflared")
        .args(["tunnel", "login"])
        .status()
        .map_err(|e| {
            CliError::failure(format!(
                "run cloudflared tunnel login: {e} (install it via `span setup --install-missing`)"
            ))
        })?;
    if cli.mode().is_json() {
        output::print_json(
            "tunnel",
            &serde_json::json!({ "action": "login", "success": status.success() }),
        );
    }
    if status.success() {
        Ok(EXIT_OK)
    } else {
        Err(CliError::failure(format!(
            "cloudflared tunnel login exited with status {status}"
        )))
    }
}

/// Used by the GUI-agnostic commands to report a configuration summary.
pub fn config_summary(cfg: &AppConfig) -> String {
    format!(
        "target={} supergateway_port={} oauth_port={} oauth_mode={:?}",
        preference_label(&cfg.target),
        cfg.supergateway_port,
        cfg.oauth_port,
        cfg.oauth_mode
    )
}

#[cfg(test)]
mod tests {
    use super::tunnel_health;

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
        annotate_own_port_items(&mut items, Some(4242), 8000, 8002);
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
        annotate_own_port_items(&mut items2, None, 8000, 8002);
        assert_eq!(items2[0].status, "warning");
    }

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
