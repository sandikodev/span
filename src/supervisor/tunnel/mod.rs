//! Tunnel providers: how Span exposes the local supergateway port
//! to the internet. `local_port` in every spec is always the
//! supergateway port — providers never target anything else.
//!
//! Only `cloudflared` (quick + named) is implemented today. Adding
//! a provider means one new submodule + one registry arm; there are
//! deliberately no placeholder providers.

pub mod cloudflared;

use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct TunnelSpec {
    /// Local port to expose. Always the supergateway port.
    pub local_port: u16,
    /// Named-tunnel token file (cloudflared named mode). When set,
    /// the provider runs in named mode instead of quick mode.
    pub token_file: Option<PathBuf>,
    /// Public hostname for named mode display (not passed to the
    /// tunnel binary; routing lives in the provider's dashboard).
    pub hostname: Option<String>,
    /// Extra user args appended verbatim to the tunnel command.
    pub extra_args: Vec<String>,
}

pub trait TunnelProvider: Send + Sync {
    /// Stable config name (`tunnel_provider` value).
    fn name(&self) -> &'static str;
    /// Binary to spawn.
    fn binary(&self) -> &'static str;
    /// Full argument list for the tunnel process.
    fn build_args(&self, spec: &TunnelSpec) -> Vec<String>;
    /// Extract the assigned public URL from a log line, if this
    /// line carries one (the provider's "I am up" signal).
    fn extract_url(&self, line: &str) -> Option<String>;
}

/// Resolve a `tunnel_provider` config value to its provider.
/// Unknown names fail loudly with the supported list.
pub fn provider_by_name(name: &str) -> Result<Arc<dyn TunnelProvider>, String> {
    match name {
        "cloudflared" => Ok(Arc::new(cloudflared::CloudflaredProvider)),
        other => Err(format!(
            "unknown tunnel provider '{other}'; supported providers: cloudflared"
        )),
    }
}

pub use cloudflared::extract_trycloudflare_url;
