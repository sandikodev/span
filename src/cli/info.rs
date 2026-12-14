//! `version` and `info` commands: build/OS/tool inventory reports.

use super::{Cli, CliError, EXIT_OK};
use crate::config::{
    TargetPreference, default_app_dir, default_config_toml_path, default_servers_json_path,
};
use crate::output::{self, Mode};
use crate::platform::detect::{
    detect_environment, detect_running_in_wsl_distro, resolve_binary_in_target,
};
use crate::platform::preflight::CommandRunner;
use crate::platform::{OsCommandRunner, ResolvedTarget, TargetEnv};
use serde::Serialize;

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

pub(crate) fn preference_label(preference: &TargetPreference) -> String {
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
