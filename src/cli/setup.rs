//! `span setup`: report component detection. Span distributes
//! runtimes bundled in the release archives (version-pinned at
//! packaging time); system installs are respected as-is. Missing
//! components are reported loudly, never downloaded at runtime.

use super::{Cli, CliError, EXIT_OK};
use crate::output::{self};

pub fn setup(cli: &Cli) -> Result<u8, CliError> {
    let components = crate::platform::runtime::detect_components();
    let all_found = components.iter().all(|c| c.found);
    if cli.mode().is_json() {
        output::print_json("setup", &serde_json::json!({ "components": components }));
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
        if !all_found {
            println!(
                "hint: install missing components manually (Node.js >= 20 or Bun, supergateway, cloudflared), or use a bundled release archive which ships them pinned"
            );
        }
    }
    Ok(EXIT_OK)
}
