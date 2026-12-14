//! Cloudflare Tunnel provider: quick tunnel (`--url`) by default,
//! or named tunnel (`run --token-file`) when a token file is set.

use super::{TunnelProvider, TunnelSpec};

pub struct CloudflaredProvider;

impl TunnelProvider for CloudflaredProvider {
    fn name(&self) -> &'static str {
        "cloudflared"
    }

    fn binary(&self) -> &'static str {
        "cloudflared"
    }

    fn build_args(&self, spec: &TunnelSpec) -> Vec<String> {
        let mut args = vec!["tunnel".to_string(), "--no-autoupdate".to_string()];
        if let Some(token_file) = &spec.token_file {
            args.push("run".to_string());
            args.push("--token-file".to_string());
            args.push(token_file.to_string_lossy().into_owned());
        } else {
            args.push("--url".to_string());
            args.push(format!("http://127.0.0.1:{}", spec.local_port));
        }
        args.extend(spec.extra_args.iter().cloned());
        args
    }

    fn extract_url(&self, line: &str) -> Option<String> {
        extract_trycloudflare_url(line)
    }
}

pub fn extract_trycloudflare_url(line: &str) -> Option<String> {
    let idx = line.find("https://")?;
    let rest = &line[idx..];
    let end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | ':' | '/')))
        .unwrap_or(rest.len());
    let candidate = rest[..end].trim_end_matches('/');
    let host = candidate.strip_prefix("https://")?;
    if host.ends_with(".trycloudflare.com") && host.len() > ".trycloudflare.com".len() {
        Some(candidate.to_string())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::supervisor::tunnel::TunnelSpec;
    use std::path::PathBuf;

    fn spec(local_port: u16) -> TunnelSpec {
        TunnelSpec {
            local_port,
            token_file: None,
            hostname: None,
            extra_args: Vec::new(),
        }
    }

    #[test]
    fn quick_mode_uses_url_to_supergateway_port() {
        let args = CloudflaredProvider.build_args(&spec(8000));
        assert_eq!(
            args,
            vec![
                "tunnel",
                "--no-autoupdate",
                "--url",
                "http://127.0.0.1:8000"
            ]
        );
    }

    #[test]
    fn named_mode_uses_token_file() {
        let mut sp = spec(8000);
        sp.token_file = Some(PathBuf::from("/span/secrets/cf-token"));
        let args = CloudflaredProvider.build_args(&sp);
        assert_eq!(
            args,
            vec![
                "tunnel",
                "--no-autoupdate",
                "run",
                "--token-file",
                "/span/secrets/cf-token"
            ]
        );
    }

    #[test]
    fn extra_args_preserved_at_end() {
        let mut sp = spec(8000);
        sp.extra_args = vec!["--protocol".to_string(), "http2".to_string()];
        let args = CloudflaredProvider.build_args(&sp);
        assert_eq!(args.last().map(String::as_str), Some("http2"));
        assert!(args.contains(&"http://127.0.0.1:8000".to_string()));
    }

    #[test]
    fn extract_trycloudflare_url_from_banner() {
        let banner =
            "2026-12-12T00:00:00Z INF |  https://bright-river-fox-99.trycloudflare.com          |";
        assert_eq!(
            extract_trycloudflare_url(banner).as_deref(),
            Some("https://bright-river-fox-99.trycloudflare.com")
        );
        assert_eq!(
            extract_trycloudflare_url("Visit https://developers.cloudflare.com/docs"),
            None
        );
    }
}
