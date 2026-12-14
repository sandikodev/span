//! `setup` command: report (and optionally install) runtime components.

use super::{Cli, CliError, EXIT_OK};
use crate::output::{self};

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
