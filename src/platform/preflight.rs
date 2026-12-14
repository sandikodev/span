use crate::config::{AppConfig, OAuthMode, ServerEndpoint, parse_servers_json};
use crate::platform::detect::{
    ResolvedTarget, check_loopback_port_free, check_tcp_reachable, parse_upstream_urls,
    windows_path_to_wsl, wsl_shell_path_prefix,
};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckStatus {
    Ok,
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreflightItem {
    pub name: String,
    pub status: CheckStatus,
    pub detail: String,
    pub remediation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreflightReport {
    pub items: Vec<PreflightItem>,
    pub use_windows_cloudflared_fallback: bool,
    pub endpoints: Vec<ServerEndpoint>,
}

impl PreflightReport {
    pub fn has_errors(&self) -> bool {
        self.items.iter().any(|i| i.status == CheckStatus::Error)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CmdResult {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetEnv {
    WindowsNative,
    UnixNative,
    Wsl(String),
}

impl From<&ResolvedTarget> for TargetEnv {
    fn from(value: &ResolvedTarget) -> Self {
        match value {
            ResolvedTarget::WindowsNative => Self::WindowsNative,
            ResolvedTarget::UnixNative => Self::UnixNative,
            ResolvedTarget::Wsl { distro, .. } => Self::Wsl(distro.clone()),
        }
    }
}

pub trait CommandRunner: Send + Sync {
    fn run(&self, target: &TargetEnv, program: &str, args: &[&str]) -> CmdResult;
    fn read_file(&self, target: &TargetEnv, path: &Path) -> Result<String, String>;
    fn is_port_free(&self, port: u16) -> bool;
    fn is_tcp_reachable(&self, port: u16) -> bool;
}

pub struct OsCommandRunner;

impl CommandRunner for OsCommandRunner {
    fn run(&self, target: &TargetEnv, program: &str, args: &[&str]) -> CmdResult {
        match target {
            TargetEnv::WindowsNative => {
                let mut cmd = crate::platform::detect::command_for_program(
                    &crate::platform::detect::resolve_program_on_path(program),
                );
                cmd.args(args);
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    cmd.creation_flags(0x0800_0000);
                }
                to_cmd_result(cmd.output())
            }
            TargetEnv::UnixNative => {
                let quoted = shell_join(program, args);
                let script = format!("{}; {quoted}", wsl_shell_path_prefix());
                to_cmd_result(Command::new("bash").args(["-lc", &script]).output())
            }
            TargetEnv::Wsl(distro) => {
                let quoted = shell_join(program, args);
                let script = format!("{}; {quoted}", wsl_shell_path_prefix());
                let mut cmd = Command::new("wsl.exe");
                cmd.args(["-d", distro, "--", "bash", "-lc", &script]);
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    cmd.creation_flags(0x0800_0000);
                }
                to_cmd_result(cmd.output())
            }
        }
    }

    fn read_file(&self, target: &TargetEnv, path: &Path) -> Result<String, String> {
        match target {
            TargetEnv::Wsl(distro) => {
                if let Ok(local) = fs::read_to_string(path) {
                    return Ok(local);
                }
                let wsl_path = windows_path_to_wsl(path);
                let res = self.run(&TargetEnv::Wsl(distro.clone()), "cat", &[&wsl_path]);
                if res.ok {
                    Ok(res.stdout)
                } else {
                    Err(res.stderr.trim().to_string())
                }
            }
            _ => fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display())),
        }
    }

    fn is_port_free(&self, port: u16) -> bool {
        check_loopback_port_free(port)
    }

    fn is_tcp_reachable(&self, port: u16) -> bool {
        check_tcp_reachable(port, Duration::from_millis(350))
    }
}

fn to_cmd_result(out: std::io::Result<std::process::Output>) -> CmdResult {
    match out {
        Ok(o) => CmdResult {
            ok: o.status.success(),
            stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
        },
        Err(e) => CmdResult {
            ok: false,
            stdout: String::new(),
            stderr: e.to_string(),
        },
    }
}

pub fn shell_quote(arg: &str) -> String {
    if arg.is_empty() {
        return "''".to_string();
    }
    format!("'{}'", arg.replace('\'', "'\"'\"'"))
}

pub fn shell_join(program: &str, args: &[&str]) -> String {
    let mut parts = Vec::with_capacity(1 + args.len());
    parts.push(shell_quote(program));
    for a in args {
        parts.push(shell_quote(a));
    }
    parts.join(" ")
}

/// Major version from `node --version` output ("v22.21.0" -> 22).
pub fn node_major(version_stdout: &str) -> Option<u64> {
    let trimmed = version_stdout
        .trim()
        .trim_start_matches('v')
        .trim_start_matches('V');
    let major = trimmed.split('.').next()?;
    major.parse::<u64>().ok()
}

pub fn run_preflight(
    cfg: &AppConfig,
    target: &ResolvedTarget,
    runner: &dyn CommandRunner,
) -> PreflightReport {
    let mut items = Vec::new();
    let target_env = TargetEnv::from(target);
    let mut use_windows_cloudflared_fallback = false;
    let mut endpoints = Vec::new();

    // 1. JS runtime check (node or bun)
    let bun_res = runner.run(&target_env, "bun", &["--version"]);
    let node_res = runner.run(&target_env, "node", &["--version"]);
    if bun_res.ok {
        items.push(PreflightItem {
            name: "JS Runtime".into(),
            status: CheckStatus::Ok,
            detail: format!("bun {}", bun_res.stdout.trim()),
            remediation: None,
        });
    } else if node_res.ok {
        // Node below the >= 20 floor is a Warning, not green: the
        // managed installer pins Node 22, so say so plainly.
        let (status, remediation) = match node_major(&node_res.stdout) {
            Some(major) if major < 20 => (
                CheckStatus::Warning,
                Some(
                    "Run `span setup --install-missing` for pinned Node 22, or upgrade Node to >= 20."
                        .to_string(),
                ),
            ),
            _ => (CheckStatus::Ok, None),
        };
        items.push(PreflightItem {
            name: "JS Runtime".into(),
            status,
            detail: format!("node {}", node_res.stdout.trim()),
            remediation,
        });
    } else {
        items.push(PreflightItem {
            name: "JS Runtime".into(),
            status: CheckStatus::Error,
            detail: "Neither node nor bun was found in PATH".into(),
            remediation: Some("Run `span setup --install-missing` (pinned, checksum-verified), or install Node.js >= 20 / Bun manually.".into()),
        });
    }

    // 2. Supergateway check
    let sg_res = runner.run(&target_env, "supergateway", &["--version"]);
    if sg_res.ok {
        items.push(PreflightItem {
            name: "supergateway".into(),
            status: CheckStatus::Ok,
            detail: format!("v{}", sg_res.stdout.trim()),
            remediation: None,
        });
    } else {
        items.push(PreflightItem {
            name: "supergateway".into(),
            status: CheckStatus::Error,
            detail: non_empty(&sg_res.stderr, "supergateway command not found"),
            remediation: Some(
                "Run `span setup --install-missing` (pinned supergateway@4.4.0, integrity-verified), or install supergateway manually."
                    .into(),
            ),
        });
    }

    // 3. cloudflared check (+ WSL2 NAT fallback handling)
    let cf_res = runner.run(&target_env, "cloudflared", &["--version"]);
    match target {
        ResolvedTarget::Wsl {
            mirrored_networking: false,
            ..
        } => {
            let win_cf = runner.run(&TargetEnv::WindowsNative, "cloudflared", &["--version"]);
            if win_cf.ok {
                use_windows_cloudflared_fallback = true;
                items.push(PreflightItem {
                    name: "cloudflared (WSL NAT fallback)".into(),
                    status: CheckStatus::Warning,
                    detail: format!(
                        "WSL2 is in NAT mode; using Windows cloudflared ({})",
                        first_line(&win_cf.stdout)
                    ),
                    remediation: Some(
                        "Optional: set networkingMode=mirrored in %USERPROFILE%\\.wslconfig to run cloudflared inside WSL."
                            .into(),
                    ),
                });
            } else {
                items.push(PreflightItem {
                    name: "cloudflared".into(),
                    status: CheckStatus::Error,
                    detail: "WSL2 is in NAT mode (WSL cannot reach Windows 127.0.0.1 OAuth proxy) and Windows cloudflared is not installed".into(),
                    remediation: Some("Either add `networkingMode=mirrored` under `[wsl2]` in %USERPROFILE%\\.wslconfig (then `wsl --shutdown`) or install cloudflared on Windows (`winget install Cloudflare.cloudflared`).".into()),
                });
            }
        }
        _ => {
            if cf_res.ok {
                items.push(PreflightItem {
                    name: "cloudflared".into(),
                    status: CheckStatus::Ok,
                    detail: first_line(&cf_res.stdout),
                    remediation: None,
                });
            } else {
                items.push(PreflightItem {
                    name: "cloudflared".into(),
                    status: CheckStatus::Error,
                    detail: non_empty(&cf_res.stderr, "cloudflared not found"),
                    remediation: Some(
                        "Run `span setup --install-missing` (pinned cloudflared, digest-verified), or install cloudflared manually."
                            .into(),
                    ),
                });
            }
        }
    }

    // 4. servers.json read, parse, and `supergateway --checkConfig`
    let cfg_path_str = match target {
        ResolvedTarget::Wsl { .. } => windows_path_to_wsl(&cfg.config_path),
        _ => cfg.config_path.to_string_lossy().into_owned(),
    };
    match runner.read_file(&target_env, &cfg.config_path) {
        Ok(raw) => {
            match parse_servers_json(&raw) {
                Ok(parsed) => {
                    endpoints = parsed;
                    if sg_res.ok {
                        let chk = runner.run(
                            &target_env,
                            "supergateway",
                            &["--config", &cfg_path_str, "--checkConfig"],
                        );
                        if chk.ok {
                            items.push(PreflightItem {
                                name: "servers.json".into(),
                                status: CheckStatus::Ok,
                                detail: format!(
                                    "{} valid ({} endpoint{})",
                                    cfg.config_path.display(),
                                    endpoints.len(),
                                    if endpoints.len() == 1 { "" } else { "s" }
                                ),
                                remediation: None,
                            });
                        } else {
                            items.push(PreflightItem {
                                name: "servers.json".into(),
                                status: CheckStatus::Error,
                                detail: non_empty(&chk.stderr, &chk.stdout),
                                remediation: Some("Fix the config error reported by `supergateway --checkConfig`.".into()),
                            });
                        }
                    } else {
                        items.push(PreflightItem {
                            name: "servers.json".into(),
                            status: CheckStatus::Warning,
                            detail: format!(
                                "JSONC syntax OK ({} endpoint{}); skipped --checkConfig because supergateway is missing",
                                endpoints.len(),
                                if endpoints.len() == 1 { "" } else { "s" }
                            ),
                            remediation: None,
                        });
                    }
                    let cleaned = crate::config::strip_jsonc_comments_and_trailing_commas(&raw);
                    if let Ok(val) = serde_json::from_str::<serde_json::Value>(&cleaned)
                        && let Some(obj) = val.as_object()
                    {
                        if let Some(h) = obj.get("host").and_then(serde_json::Value::as_str)
                            && h != "127.0.0.1"
                            && h != "::1"
                        {
                            items.push(PreflightItem {
                                name: "Config host override".into(),
                                status: CheckStatus::Warning,
                                detail: format!("servers.json sets host \"{h}\"; Span overrides to --host 127.0.0.1"),
                                remediation: None,
                            });
                        }
                        if let Some(p) = obj.get("port").and_then(serde_json::Value::as_u64)
                            && p != u64::from(cfg.supergateway_port)
                        {
                            items.push(PreflightItem {
                                name: "Config port override".into(),
                                status: CheckStatus::Warning,
                                detail: format!(
                                    "servers.json sets port {p}; Span overrides to --port {}",
                                    cfg.supergateway_port
                                ),
                                remediation: None,
                            });
                        }
                    }
                }
                Err(e) => {
                    items.push(PreflightItem {
                        name: "servers.json".into(),
                        status: CheckStatus::Error,
                        detail: e,
                        remediation: Some("Fix JSON/JSONC syntax or click Create Starter.".into()),
                    });
                }
            }

            // Warn if upstream local URL ports appear unreachable
            for (url, port) in parse_upstream_urls(&raw) {
                if runner.is_tcp_reachable(port) {
                    items.push(PreflightItem {
                        name: format!("Upstream :{port}"),
                        status: CheckStatus::Ok,
                        detail: format!("{url} is reachable on 127.0.0.1:{port}"),
                        remediation: None,
                    });
                } else {
                    items.push(PreflightItem {
                        name: format!("Upstream :{port}"),
                        status: CheckStatus::Warning,
                        detail: format!("{url} is not listening on 127.0.0.1:{port} right now"),
                        remediation: Some(
                            "Start that upstream MCP server before connecting clients.".into(),
                        ),
                    });
                }
            }
        }
        Err(err) => {
            items.push(PreflightItem {
                name: "servers.json".into(),
                status: CheckStatus::Error,
                detail: err,
                remediation: Some(
                    "Choose an existing servers.json or click Create Starter.".into(),
                ),
            });
        }
    }

    // 5. Loopback port availability
    if runner.is_port_free(cfg.supergateway_port) {
        items.push(PreflightItem {
            name: format!("Port {}", cfg.supergateway_port),
            status: CheckStatus::Ok,
            detail: "127.0.0.1 port available for Supergateway".into(),
            remediation: None,
        });
    } else {
        items.push(PreflightItem {
            name: format!("Port {}", cfg.supergateway_port),
            status: CheckStatus::Warning,
            detail: format!("127.0.0.1:{} is currently in use", cfg.supergateway_port),
            remediation: Some("Stop the conflicting process or change supergateway_port.".into()),
        });
    }

    if !matches!(cfg.oauth_mode, OAuthMode::Disabled) {
        if cfg.oauth_port == cfg.supergateway_port {
            items.push(PreflightItem {
                name: format!("Port {}", cfg.oauth_port),
                status: CheckStatus::Error,
                detail: format!(
                    "OAuth proxy port {} collides with Supergateway port",
                    cfg.oauth_port
                ),
                remediation: Some("Use distinct ports for Supergateway and OAuth proxy.".into()),
            });
        } else if runner.is_port_free(cfg.oauth_port) {
            items.push(PreflightItem {
                name: format!("Port {}", cfg.oauth_port),
                status: CheckStatus::Ok,
                detail: "127.0.0.1 port available for OAuth proxy".into(),
                remediation: None,
            });
        } else {
            items.push(PreflightItem {
                name: format!("Port {}", cfg.oauth_port),
                status: CheckStatus::Warning,
                detail: format!("127.0.0.1:{} is currently in use", cfg.oauth_port),
                remediation: Some("Stop the conflicting process or change oauth_port.".into()),
            });
        }
    }

    PreflightReport {
        items,
        use_windows_cloudflared_fallback,
        endpoints,
    }
}

fn first_line(s: &str) -> String {
    s.lines().next().unwrap_or("").trim().to_string()
}

fn non_empty(primary: &str, fallback: &str) -> String {
    let p = primary.trim();
    if p.is_empty() {
        fallback.trim().to_string()
    } else {
        p.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::path::PathBuf;

    struct FakeRunner {
        cmds: HashMap<(String, String), CmdResult>,
        files: HashMap<PathBuf, String>,
        free_ports: Vec<u16>,
        reachable_ports: Vec<u16>,
    }

    impl CommandRunner for FakeRunner {
        fn run(&self, target: &TargetEnv, program: &str, args: &[&str]) -> CmdResult {
            let tkey = match target {
                TargetEnv::WindowsNative => "win",
                TargetEnv::UnixNative => "unix",
                TargetEnv::Wsl(_) => "wsl",
            };
            let cmd_key = format!("{program} {}", args.join(" "));
            self.cmds
                .get(&(tkey.to_string(), cmd_key))
                .or_else(|| self.cmds.get(&(tkey.to_string(), program.to_string())))
                .cloned()
                .unwrap_or(CmdResult {
                    ok: false,
                    stdout: String::new(),
                    stderr: "not found".into(),
                })
        }

        fn read_file(&self, _target: &TargetEnv, path: &Path) -> Result<String, String> {
            self.files
                .get(path)
                .cloned()
                .ok_or_else(|| "file not found".into())
        }

        fn is_port_free(&self, port: u16) -> bool {
            self.free_ports.contains(&port)
        }

        fn is_tcp_reachable(&self, port: u16) -> bool {
            self.reachable_ports.contains(&port)
        }
    }

    fn base_cfg() -> AppConfig {
        AppConfig {
            config_path: PathBuf::from("/tmp/servers.json"),
            ..Default::default()
        }
    }

    #[test]
    fn test_node_major_parses_version_output() {
        assert_eq!(node_major("v22.21.0"), Some(22));
        assert_eq!(node_major("v18.19.0\n"), Some(18));
        assert_eq!(node_major("v20"), Some(20));
        assert_eq!(node_major("garbage"), None);
        assert_eq!(node_major(""), None);
    }

    #[test]
    fn test_preflight_reports_real_failure_when_cloudflared_missing() {
        let mut cmds = HashMap::new();
        cmds.insert(
            ("unix".into(), "bun --version".into()),
            CmdResult {
                ok: true,
                stdout: "1.3.0".into(),
                stderr: "".into(),
            },
        );
        cmds.insert(
            ("unix".into(), "supergateway --version".into()),
            CmdResult {
                ok: true,
                stdout: "4.5.0".into(),
                stderr: "".into(),
            },
        );
        cmds.insert(
            (
                "unix".into(),
                "supergateway --config /tmp/servers.json --checkConfig".into(),
            ),
            CmdResult {
                ok: true,
                stdout: "valid".into(),
                stderr: "".into(),
            },
        );
        let mut files = HashMap::new();
        files.insert(PathBuf::from("/tmp/servers.json"), r#"{"outputTransport":"streamableHttp","mcpServers":{"a":{"path":"/","command":"echo"}}}"#.into());

        let runner = FakeRunner {
            cmds,
            files,
            free_ports: vec![8000, 8002],
            reachable_ports: vec![],
        };
        let report = run_preflight(&base_cfg(), &ResolvedTarget::UnixNative, &runner);
        assert!(report.has_errors());
        let cf = report
            .items
            .iter()
            .find(|i| i.name == "cloudflared")
            .unwrap();
        assert_eq!(cf.status, CheckStatus::Error);
    }

    #[test]
    fn test_preflight_wsl_nat_mode_falls_back_to_windows_cloudflared_or_fails() {
        let mut cmds = HashMap::new();
        cmds.insert(
            ("wsl".into(), "bun --version".into()),
            CmdResult {
                ok: true,
                stdout: "1.3.0".into(),
                stderr: "".into(),
            },
        );
        cmds.insert(
            ("wsl".into(), "supergateway --version".into()),
            CmdResult {
                ok: true,
                stdout: "4.5.0".into(),
                stderr: "".into(),
            },
        );
        cmds.insert(
            (
                "wsl".into(),
                "supergateway --config /tmp/servers.json --checkConfig".into(),
            ),
            CmdResult {
                ok: true,
                stdout: "valid".into(),
                stderr: "".into(),
            },
        );
        let mut files = HashMap::new();
        files.insert(PathBuf::from("/tmp/servers.json"), r#"{"outputTransport":"streamableHttp","mcpServers":{"a":{"path":"/","command":"echo"}}}"#.into());

        let target = ResolvedTarget::Wsl {
            distro: "Ubuntu".into(),
            mirrored_networking: false,
        };

        // Without Windows cloudflared -> error with .wslconfig remediation
        let runner_no_win_cf = FakeRunner {
            cmds: cmds.clone(),
            files: files.clone(),
            free_ports: vec![8000, 8002],
            reachable_ports: vec![],
        };
        let rep_err = run_preflight(&base_cfg(), &target, &runner_no_win_cf);
        assert!(rep_err.has_errors());
        assert!(!rep_err.use_windows_cloudflared_fallback);

        // With Windows cloudflared -> fallback warning, no hard error
        cmds.insert(
            ("win".into(), "cloudflared --version".into()),
            CmdResult {
                ok: true,
                stdout: "cloudflared version 2026.12.0".into(),
                stderr: "".into(),
            },
        );
        let runner_win_cf = FakeRunner {
            cmds,
            files,
            free_ports: vec![8000, 8002],
            reachable_ports: vec![],
        };
        let rep_ok = run_preflight(&base_cfg(), &target, &runner_win_cf);
        assert!(!rep_ok.has_errors());
        assert!(rep_ok.use_windows_cloudflared_fallback);
    }

    #[test]
    fn test_preflight_runs_check_config_and_flags_bad_config() {
        let mut cmds = HashMap::new();
        cmds.insert(
            ("unix".into(), "bun --version".into()),
            CmdResult {
                ok: true,
                stdout: "1.3.0".into(),
                stderr: "".into(),
            },
        );
        cmds.insert(
            ("unix".into(), "supergateway --version".into()),
            CmdResult {
                ok: true,
                stdout: "4.5.0".into(),
                stderr: "".into(),
            },
        );
        cmds.insert(
            ("unix".into(), "cloudflared --version".into()),
            CmdResult {
                ok: true,
                stdout: "2026.12.0".into(),
                stderr: "".into(),
            },
        );
        cmds.insert(
            (
                "unix".into(),
                "supergateway --config /tmp/servers.json --checkConfig".into(),
            ),
            CmdResult {
                ok: false,
                stdout: "".into(),
                stderr: "Error: port invalid".into(),
            },
        );
        let mut files = HashMap::new();
        files.insert(PathBuf::from("/tmp/servers.json"), r#"{"outputTransport":"streamableHttp","mcpServers":{"a":{"path":"/","command":"echo"}}}"#.into());

        let runner = FakeRunner {
            cmds,
            files,
            free_ports: vec![8000, 8002],
            reachable_ports: vec![],
        };
        let report = run_preflight(&base_cfg(), &ResolvedTarget::UnixNative, &runner);
        assert!(report.has_errors());
        let cfg_item = report
            .items
            .iter()
            .find(|i| i.name == "servers.json")
            .unwrap();
        assert_eq!(cfg_item.status, CheckStatus::Error);
        assert!(cfg_item.detail.contains("port invalid"));
    }

    #[test]
    fn test_preflight_flags_port_collision_and_non_loopback_host_warning() {
        let mut cmds = HashMap::new();
        cmds.insert(
            ("unix".into(), "bun --version".into()),
            CmdResult {
                ok: true,
                stdout: "1.3.0".into(),
                stderr: "".into(),
            },
        );
        cmds.insert(
            ("unix".into(), "supergateway --version".into()),
            CmdResult {
                ok: true,
                stdout: "4.5.0".into(),
                stderr: "".into(),
            },
        );
        cmds.insert(
            ("unix".into(), "cloudflared --version".into()),
            CmdResult {
                ok: true,
                stdout: "2026.12.0".into(),
                stderr: "".into(),
            },
        );
        cmds.insert(
            (
                "unix".into(),
                "supergateway --config /tmp/servers.json --checkConfig".into(),
            ),
            CmdResult {
                ok: true,
                stdout: "valid".into(),
                stderr: "".into(),
            },
        );
        let mut files = HashMap::new();
        files.insert(PathBuf::from("/tmp/servers.json"), r#"{"host":"0.0.0.0","port":9000,"outputTransport":"streamableHttp","mcpServers":{"a":{"path":"/","command":"echo"}}}"#.into());

        let mut cfg = base_cfg();
        cfg.supergateway_port = 8000;
        cfg.oauth_port = 8000;
        let runner = FakeRunner {
            cmds,
            files,
            free_ports: vec![8000],
            reachable_ports: vec![],
        };
        let report = run_preflight(&cfg, &ResolvedTarget::UnixNative, &runner);
        assert!(report.has_errors());
        assert!(
            report
                .items
                .iter()
                .any(|i| i.name == "Config host override" && i.status == CheckStatus::Warning)
        );
        assert!(
            report
                .items
                .iter()
                .any(|i| i.name == "Config port override" && i.status == CheckStatus::Warning)
        );
    }
}
