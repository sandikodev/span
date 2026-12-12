use crate::config::{AppConfig, OAuthMode, default_app_dir, write_secret_file};
use crate::oauth::{OAuthStore, ProxyHandle, start_oauth_proxy};
use crate::platform::detect::windows_path_to_wsl;
use crate::platform::preflight::{PreflightReport, TargetEnv};
use crate::platform::ResolvedTarget;
use crate::supervisor::process::{CommandSpec, ManagedProcess};
use rand::RngCore;
use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_LOGS: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceId {
    Supergateway,
    OAuthProxy,
    Tunnel,
}

impl ServiceId {
    pub fn label(self) -> &'static str {
        match self {
            Self::Supergateway => "Supergateway",
            Self::OAuthProxy => "OAuth 2.1 Proxy",
            Self::Tunnel => "Cloudflare Tunnel",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceState {
    Stopped,
    Starting,
    Running,
    Failed(String),
}

impl ServiceState {
    pub fn is_active(&self) -> bool {
        matches!(self, Self::Starting | Self::Running)
    }

    pub fn label(&self) -> String {
        match self {
            Self::Stopped => "Stopped".into(),
            Self::Starting => "Starting...".into(),
            Self::Running => "Running".into(),
            Self::Failed(err) => format!("Failed: {err}"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct LogEntry {
    pub timestamp: String,
    pub service: ServiceId,
    pub line: String,
    pub is_err: bool,
}

#[derive(Debug, Clone)]
pub struct StackSnapshot {
    pub supergateway: ServiceState,
    pub oauth_proxy: ServiceState,
    pub tunnel: ServiceState,
    pub tunnel_url: Option<String>,
    pub endpoints: Vec<String>,
    pub logs: Vec<LogEntry>,
}

struct StackInner {
    supergateway_state: ServiceState,
    oauth_state: ServiceState,
    tunnel_state: ServiceState,
    supergateway_proc: Option<ManagedProcess>,
    external_oauth_proc: Option<ManagedProcess>,
    builtin_oauth_handle: Option<ProxyHandle>,
    tunnel_proc: Option<ManagedProcess>,
    tunnel_url: Option<String>,
    route_paths: Vec<String>,
    logs: VecDeque<LogEntry>,
    allow_unauthenticated_tunnel: bool,
    internal_api_key: String,
    internal_key_path: std::path::PathBuf,
}

pub struct StackController {
    inner: Arc<Mutex<StackInner>>,
    runtime: Arc<tokio::runtime::Runtime>,
    oauth_store: Arc<Mutex<OAuthStore>>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl StackController {
    pub fn new(wake: Arc<dyn Fn() + Send + Sync>) -> Result<Self, String> {
        let app_dir = default_app_dir();
        let store = OAuthStore::load_or_init(&app_dir)?;
        let key_path = app_dir.join(".internal-api-key");
        let internal_api_key = generate_hex_key();
        write_secret_file(&key_path, &format!("{internal_api_key}\n"))
            .map_err(|e| format!("write internal key: {e}"))?;

        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|e| format!("tokio runtime: {e}"))?;

        Ok(Self {
            inner: Arc::new(Mutex::new(StackInner {
                supergateway_state: ServiceState::Stopped,
                oauth_state: ServiceState::Stopped,
                tunnel_state: ServiceState::Stopped,
                supergateway_proc: None,
                external_oauth_proc: None,
                builtin_oauth_handle: None,
                tunnel_proc: None,
                tunnel_url: None,
                route_paths: vec!["/mcp".to_string()],
                logs: VecDeque::with_capacity(MAX_LOGS),
                allow_unauthenticated_tunnel: false,
                internal_api_key,
                internal_key_path: key_path,
            })),
            runtime: Arc::new(runtime),
            oauth_store: Arc::new(Mutex::new(store)),
            wake,
        })
    }

    pub fn snapshot(&self) -> StackSnapshot {
        let guard = self.inner.lock().unwrap();
        let endpoints = match &guard.tunnel_url {
            Some(base) => guard
                .route_paths
                .iter()
                .map(|p| {
                    if p == "(stdio)" {
                        format!("{base} (stdio)")
                    } else {
                        format!("{base}{p}")
                    }
                })
                .collect(),
            None => Vec::new(),
        };
        StackSnapshot {
            supergateway: guard.supergateway_state.clone(),
            oauth_proxy: guard.oauth_state.clone(),
            tunnel: guard.tunnel_state.clone(),
            tunnel_url: guard.tunnel_url.clone(),
            endpoints,
            logs: guard.logs.iter().cloned().collect(),
        }
    }

    pub fn passcode(&self) -> String {
        self.oauth_store.lock().unwrap().passcode().to_string()
    }

    pub fn regenerate_passcode(&self) -> Result<String, String> {
        let next = self.oauth_store.lock().unwrap().regenerate_passcode()?;
        self.push_log(
            ServiceId::OAuthProxy,
            false,
            "Rotated OAuth passcode and revoked all active tokens.".into(),
        );
        Ok(next)
    }

    pub fn clear_logs(&self) {
        self.inner.lock().unwrap().logs.clear();
        (self.wake)();
    }

    pub fn start_all(
        &self,
        cfg: &AppConfig,
        target: &ResolvedTarget,
        preflight: &PreflightReport,
    ) -> Result<(), String> {
        if preflight.has_errors() {
            return Err("Preflight checks have errors; fix them before starting.".into());
        }
        self.start_service(ServiceId::Supergateway, cfg, target, preflight)?;
        if !matches!(cfg.oauth_mode, OAuthMode::Disabled) {
            self.start_service(ServiceId::OAuthProxy, cfg, target, preflight)?;
        }
        self.start_service(ServiceId::Tunnel, cfg, target, preflight)?;
        Ok(())
    }

    pub fn stop_all(&self) {
        self.stop_service(ServiceId::Tunnel);
        self.stop_service(ServiceId::OAuthProxy);
        self.stop_service(ServiceId::Supergateway);
    }

    pub fn start_service(
        &self,
        id: ServiceId,
        cfg: &AppConfig,
        target: &ResolvedTarget,
        preflight: &PreflightReport,
    ) -> Result<(), String> {
        {
            let mut guard = self.inner.lock().unwrap();
            guard.allow_unauthenticated_tunnel = cfg.allow_unauthenticated_tunnel;
            if !preflight.endpoints.is_empty() {
                guard.route_paths = preflight
                    .endpoints
                    .iter()
                    .map(|e| e.route_path.clone())
                    .collect();
            }
        }

        match id {
            ServiceId::Supergateway => self.start_supergateway(cfg, target),
            ServiceId::OAuthProxy => self.start_oauth(cfg, target),
            ServiceId::Tunnel => self.start_tunnel(cfg, target, preflight),
        }
    }

    pub fn stop_service(&self, id: ServiceId) {
        let mut stop_tunnel_too = false;
        {
            let mut guard = self.inner.lock().unwrap();
            match id {
                ServiceId::Supergateway => {
                    if let Some(mut p) = guard.supergateway_proc.take() {
                        p.stop();
                    }
                    guard.supergateway_state = ServiceState::Stopped;
                }
                ServiceId::OAuthProxy => {
                    if let Some(mut h) = guard.builtin_oauth_handle.take() {
                        h.stop();
                    }
                    if let Some(mut p) = guard.external_oauth_proc.take() {
                        p.stop();
                    }
                    guard.oauth_state = ServiceState::Stopped;
                    if !guard.allow_unauthenticated_tunnel && guard.tunnel_state.is_active() {
                        stop_tunnel_too = true;
                    }
                }
                ServiceId::Tunnel => {
                    if let Some(mut p) = guard.tunnel_proc.take() {
                        p.stop();
                    }
                    guard.tunnel_url = None;
                    guard.tunnel_state = ServiceState::Stopped;
                }
            }
        }
        if stop_tunnel_too {
            self.push_log(
                ServiceId::Tunnel,
                false,
                "Stopping Cloudflare Tunnel because OAuth Proxy stopped.".into(),
            );
            self.stop_service(ServiceId::Tunnel);
        }
        (self.wake)();
    }

    fn start_supergateway(&self, cfg: &AppConfig, target: &ResolvedTarget) -> Result<(), String> {
        self.stop_service(ServiceId::Supergateway);
        let target_env = TargetEnv::from(target);
        let (cfg_arg, key_path_str, internal_key) = {
            let guard = self.inner.lock().unwrap();
            let c = match target {
                ResolvedTarget::Wsl { .. } => windows_path_to_wsl(&cfg.config_path),
                _ => cfg.config_path.to_string_lossy().into_owned(),
            };
            let k = match target {
                ResolvedTarget::Wsl { .. } => windows_path_to_wsl(&guard.internal_key_path),
                _ => guard.internal_key_path.to_string_lossy().into_owned(),
            };
            (c, k, guard.internal_api_key.clone())
        };

        // Ensure WSL sees the internal API key file even if Windows %APPDATA% isn't readable or sync is needed
        let mut final_key_arg = key_path_str.clone();
        if let TargetEnv::Wsl(distro) = &target_env {
            let wsl_key = format!("/tmp/sg-tray-internal-{}.key", std::process::id());
            let script = format!(
                "umask 077 && printf '%s\\n' {} > {}",
                crate::platform::preflight::shell_quote(&internal_key),
                wsl_key
            );
            let _ = std::process::Command::new("wsl.exe")
                .args(["-d", distro, "--", "bash", "-lc", &script])
                .output();
            final_key_arg = wsl_key;
        }

        let mut args = vec![
            "--config".to_string(),
            cfg_arg,
            "--host".to_string(),
            "127.0.0.1".to_string(),
            "--port".to_string(),
            cfg.supergateway_port.to_string(),
        ];
        if !matches!(cfg.oauth_mode, OAuthMode::Disabled) {
            args.push("--apiKeyFile".to_string());
            args.push(final_key_arg);
        }

        {
            let mut guard = self.inner.lock().unwrap();
            guard.supergateway_state = ServiceState::Starting;
        }
        (self.wake)();

        let inner_log = Arc::clone(&self.inner);
        let wake_log = Arc::clone(&self.wake);
        let inner_exit = Arc::clone(&self.inner);
        let wake_exit = Arc::clone(&self.wake);

        let proc = ManagedProcess::spawn(
            CommandSpec {
                target: target_env,
                program: "supergateway".into(),
                args,
                env: vec![],
            },
            move |is_err, line| {
                if line.contains("Listening on port") || line.contains("endpoint:") {
                    inner_log.lock().unwrap().supergateway_state = ServiceState::Running;
                }
                append_log(&inner_log, ServiceId::Supergateway, is_err, line);
                (wake_log)();
            },
            move |code| {
                let mut g = inner_exit.lock().unwrap();
                if g.supergateway_state.is_active() {
                    g.supergateway_state = match code {
                        Some(0) => ServiceState::Stopped,
                        _ => ServiceState::Failed(format!("exit code {code:?}")),
                    };
                }
                (wake_exit)();
            },
        )?;

        let mut guard = self.inner.lock().unwrap();
        guard.supergateway_proc = Some(proc);
        if matches!(guard.supergateway_state, ServiceState::Starting) {
            guard.supergateway_state = ServiceState::Running;
        }
        (self.wake)();
        Ok(())
    }

    fn start_oauth(&self, cfg: &AppConfig, target: &ResolvedTarget) -> Result<(), String> {
        self.stop_service(ServiceId::OAuthProxy);
        match &cfg.oauth_mode {
            OAuthMode::Disabled => Ok(()),
            OAuthMode::BuiltIn => {
                let (internal_key, port, upstream) = {
                    let g = self.inner.lock().unwrap();
                    (
                        g.internal_api_key.clone(),
                        cfg.oauth_port,
                        cfg.supergateway_port,
                    )
                };
                let store = Arc::clone(&self.oauth_store);
                let handle = self
                    .runtime
                    .block_on(start_oauth_proxy(port, upstream, internal_key, store))?;
                let mut g = self.inner.lock().unwrap();
                g.builtin_oauth_handle = Some(handle);
                g.oauth_state = ServiceState::Running;
                drop(g);
                self.push_log(
                    ServiceId::OAuthProxy,
                    false,
                    format!("Built-in OAuth 2.1 proxy listening on http://127.0.0.1:{port} -> 127.0.0.1:{upstream}"),
                );
                Ok(())
            }
            OAuthMode::External { command } => {
                let (key_file, pass_file) = {
                    let g = self.inner.lock().unwrap();
                    (
                        g.internal_key_path.clone(),
                        cfg.external_oauth_passcode_file
                            .clone()
                            .unwrap_or_else(|| self.oauth_store.lock().unwrap().passcode_file()),
                    )
                };
                let env = build_external_oauth_env(cfg, &key_file, &pass_file);
                let target_env = TargetEnv::from(target);
                let (prog, args) = if matches!(target_env, TargetEnv::WindowsNative) {
                    ("cmd.exe".to_string(), vec!["/C".to_string(), command.clone()])
                } else {
                    ("bash".to_string(), vec!["-lc".to_string(), command.clone()])
                };

                {
                    self.inner.lock().unwrap().oauth_state = ServiceState::Starting;
                }
                let inner_log = Arc::clone(&self.inner);
                let wake_log = Arc::clone(&self.wake);
                let inner_exit = Arc::clone(&self.inner);
                let wake_exit = Arc::clone(&self.wake);

                let proc = ManagedProcess::spawn(
                    CommandSpec {
                        target: target_env,
                        program: prog,
                        args,
                        env,
                    },
                    move |is_err, line| {
                        append_log(&inner_log, ServiceId::OAuthProxy, is_err, line);
                        (wake_log)();
                    },
                    move |code| {
                        let mut g = inner_exit.lock().unwrap();
                        if g.oauth_state.is_active() {
                            g.oauth_state = match code {
                                Some(0) => ServiceState::Stopped,
                                _ => ServiceState::Failed(format!("exit code {code:?}")),
                            };
                        }
                        (wake_exit)();
                    },
                )?;
                let mut g = self.inner.lock().unwrap();
                g.external_oauth_proc = Some(proc);
                g.oauth_state = ServiceState::Running;
                (self.wake)();
                Ok(())
            }
        }
    }

    fn start_tunnel(
        &self,
        cfg: &AppConfig,
        target: &ResolvedTarget,
        preflight: &PreflightReport,
    ) -> Result<(), String> {
        let oauth_active = self.inner.lock().unwrap().oauth_state.is_active();
        if matches!(cfg.oauth_mode, OAuthMode::Disabled) && !cfg.allow_unauthenticated_tunnel {
            return Err(
                "Refusing to expose unauthenticated tunnel: enable OAuth or allow_unauthenticated_tunnel."
                    .into(),
            );
        }
        if !matches!(cfg.oauth_mode, OAuthMode::Disabled) && !oauth_active {
            return Err("Start OAuth 2.1 Proxy before starting Cloudflare Tunnel.".into());
        }

        self.stop_service(ServiceId::Tunnel);
        let upstream_port = if matches!(cfg.oauth_mode, OAuthMode::Disabled) {
            cfg.supergateway_port
        } else {
            cfg.oauth_port
        };

        let tunnel_target = if preflight.use_windows_cloudflared_fallback {
            TargetEnv::WindowsNative
        } else {
            TargetEnv::from(target)
        };

        let mut args = vec![
            "tunnel".to_string(),
            "--no-autoupdate".to_string(),
            "--url".to_string(),
            format!("http://127.0.0.1:{upstream_port}"),
        ];
        args.extend(cfg.extra_tunnel_args.clone());

        {
            let mut g = self.inner.lock().unwrap();
            g.tunnel_url = None;
            g.tunnel_state = ServiceState::Starting;
        }
        (self.wake)();

        let inner_log = Arc::clone(&self.inner);
        let wake_log = Arc::clone(&self.wake);
        let inner_exit = Arc::clone(&self.inner);
        let wake_exit = Arc::clone(&self.wake);

        let proc = ManagedProcess::spawn(
            CommandSpec {
                target: tunnel_target,
                program: "cloudflared".into(),
                args,
                env: vec![],
            },
            move |is_err, line| {
                if let Some(url) = extract_trycloudflare_url(&line) {
                    let mut g = inner_log.lock().unwrap();
                    g.tunnel_url = Some(url);
                    g.tunnel_state = ServiceState::Running;
                }
                append_log(&inner_log, ServiceId::Tunnel, is_err, line);
                (wake_log)();
            },
            move |code| {
                let mut g = inner_exit.lock().unwrap();
                if g.tunnel_state.is_active() {
                    g.tunnel_state = match code {
                        Some(0) => ServiceState::Stopped,
                        _ => ServiceState::Failed(format!("exit code {code:?}")),
                    };
                }
                g.tunnel_url = None;
                (wake_exit)();
            },
        )?;

        self.inner.lock().unwrap().tunnel_proc = Some(proc);
        (self.wake)();
        Ok(())
    }

    fn push_log(&self, service: ServiceId, is_err: bool, line: String) {
        append_log(&self.inner, service, is_err, line);
        (self.wake)();
    }
}

impl Drop for StackController {
    fn drop(&mut self) {
        self.stop_all();
    }
}

fn append_log(inner: &Arc<Mutex<StackInner>>, service: ServiceId, is_err: bool, line: String) {
    let mut g = inner.lock().unwrap();
    if g.logs.len() >= MAX_LOGS {
        g.logs.pop_front();
    }
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let h = (secs / 3600) % 24;
    let m = (secs / 60) % 60;
    let s = secs % 60;
    g.logs.push_back(LogEntry {
        timestamp: format!("{h:02}:{m:02}:{s:02}"),
        service,
        line,
        is_err,
    });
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

pub fn build_external_oauth_env(
    cfg: &AppConfig,
    internal_key_file: &Path,
    passcode_file: &Path,
) -> Vec<(String, String)> {
    vec![
        (
            "SUPERGATEWAY_UPSTREAM_URL".into(),
            format!("http://127.0.0.1:{}", cfg.supergateway_port),
        ),
        ("SUPERGATEWAY_LISTEN_HOST".into(), "127.0.0.1".into()),
        (
            "SUPERGATEWAY_LISTEN_PORT".into(),
            cfg.oauth_port.to_string(),
        ),
        (
            "SUPERGATEWAY_INTERNAL_KEY_FILE".into(),
            internal_key_file.to_string_lossy().into_owned(),
        ),
        (
            "SUPERGATEWAY_PASSCODE_FILE".into(),
            passcode_file.to_string_lossy().into_owned(),
        ),
    ]
}

fn generate_hex_key() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_trycloudflare_url() {
        let banner = "2026-12-12T00:00:00Z INF |  https://bright-river-fox-99.trycloudflare.com          |";
        assert_eq!(
            extract_trycloudflare_url(banner).as_deref(),
            Some("https://bright-river-fox-99.trycloudflare.com")
        );
        assert_eq!(
            extract_trycloudflare_url("Visit https://developers.cloudflare.com/docs"),
            None
        );
    }

    #[test]
    fn test_build_external_oauth_env() {
        let cfg = AppConfig {
            supergateway_port: 8111,
            oauth_port: 8112,
            ..Default::default()
        };
        let env = build_external_oauth_env(
            &cfg,
            Path::new("/tmp/key"),
            Path::new("/tmp/pass"),
        );
        assert!(env.contains(&("SUPERGATEWAY_UPSTREAM_URL".into(), "http://127.0.0.1:8111".into())));
        assert!(env.contains(&("SUPERGATEWAY_LISTEN_HOST".into(), "127.0.0.1".into())));
        assert!(env.contains(&("SUPERGATEWAY_LISTEN_PORT".into(), "8112".into())));
        assert!(env.contains(&("SUPERGATEWAY_INTERNAL_KEY_FILE".into(), "/tmp/key".into())));
        assert!(env.contains(&("SUPERGATEWAY_PASSCODE_FILE".into(), "/tmp/pass".into())));
    }

    #[test]
    fn test_stopping_oauth_stops_tunnel_when_unauth_disallowed() {
        let dir = std::env::temp_dir().join(format!("sg-tray-stack-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = OAuthStore::load_or_init(&dir).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let ctrl = StackController {
            inner: Arc::new(Mutex::new(StackInner {
                supergateway_state: ServiceState::Running,
                oauth_state: ServiceState::Running,
                tunnel_state: ServiceState::Running,
                supergateway_proc: None,
                external_oauth_proc: None,
                builtin_oauth_handle: None,
                tunnel_proc: None,
                tunnel_url: Some("https://demo.trycloudflare.com".into()),
                route_paths: vec!["/mcp".into()],
                logs: VecDeque::new(),
                allow_unauthenticated_tunnel: false,
                internal_api_key: "k".into(),
                internal_key_path: dir.join("k"),
            })),
            runtime: Arc::new(runtime),
            oauth_store: Arc::new(Mutex::new(store)),
            wake: Arc::new(|| {}),
        };

        ctrl.stop_service(ServiceId::OAuthProxy);
        let snap = ctrl.snapshot();
        assert_eq!(snap.oauth_proxy, ServiceState::Stopped);
        assert_eq!(snap.tunnel, ServiceState::Stopped);
        assert_eq!(snap.tunnel_url, None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
