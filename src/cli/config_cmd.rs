//! `config init` command and the shared config summary string.

use super::{Cli, CliError, EXIT_OK};
use crate::cli::info::preference_label;
use crate::config::{AppConfig, default_config_toml_path};
use crate::output::{self};
use serde::Serialize;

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

/// Used by the GUI-agnostic commands to report a configuration summary.
pub fn config_summary(cfg: &AppConfig) -> String {
    format!(
        "target={} supergateway_port={} tunnel_provider={} supergateway_extra_args={}",
        preference_label(&cfg.target),
        cfg.supergateway_port,
        cfg.tunnel_provider,
        cfg.supergateway_extra_args.len()
    )
}
