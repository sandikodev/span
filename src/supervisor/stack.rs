use crate::config::{AppConfig, OAuthMode, default_app_dir, write_secret_file};
use crate::oauth::store::generate_passcode;
use crate::oauth::{OAuthStore, ProxyHandle, start_oauth_proxy};
use crate::platform::ResolvedTarget;
use crate::platform::detect::{check_tcp_reachable, windows_path_to_wsl};
use crate::platform::preflight::{PreflightReport, TargetEnv, shell_quote};
use crate::supervisor::process::{CommandSpec, ManagedProcess};
use rand::RngCore;
use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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

    pub fn short_label(&self) -> &'static str {
        match self {
            Self::Stopped => "Stopped",
            Self::Starting => "Starting...",
            Self::Running => "Running",
            Self::Failed(_) => "Failed",
        }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone)]
pub struct LogEntry {
    pub timestamp: String,
    pub service: ServiceId,
    pub line: String,
    pub level: LogLevel,
}

#[derive(Debug, Clone)]
pub struct StackSnapshot {
    pub supergateway: ServiceState,
    pub oauth_proxy: ServiceState,
    pub tunnel: ServiceState,
    pub tunnel_url: Option<String>,
    pub endpoints: Vec<String>,
    pub logs: Vec<LogEntry>,
    /// Monotonic sequence number of the newest log entry. Consumers that append
    /// logs to a file use this to detect new entries even when the in-memory
    /// ring buffer is full and its length stops growing.
    pub log_seq: u64,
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
    oauth_mode_enabled: bool,
    allow_unauthenticated_tunnel: bool,
    internal_api_key: String,
    internal_key_path: PathBuf,
    wsl_staged_key_path: Option<String>,
    logs: VecDeque<LogEntry>,
    log_seq: u64,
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
        let internal_api_key = load_or_create_internal_key(&key_path)?;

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
                oauth_mode_enabled: true,
                allow_unauthenticated_tunnel: false,
                internal_api_key,
                internal_key_path: key_path,
                wsl_staged_key_path: None,
                logs: VecDeque::with_capacity(MAX_LOGS),
                log_seq: 0,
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
            log_seq: guard.log_seq,
        }
    }

    pub fn passcode(&self, cfg: &AppConfig) -> Option<String> {
        match &cfg.oauth_mode {
            OAuthMode::BuiltIn => Some(self.oauth_store.lock().unwrap().passcode().to_string()),
            OAuthMode::External { .. } => cfg
                .external_oauth_passcode_file
                .as_ref()
                .and_then(|p| std::fs::read_to_string(p).ok())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            OAuthMode::Disabled => None,
        }
    }

    pub fn regenerate_passcode(&self, cfg: &AppConfig) -> Result<String, String> {
        match &cfg.oauth_mode {
            OAuthMode::BuiltIn => {
                let next = self.oauth_store.lock().unwrap().regenerate_passcode()?;
                self.push_log(
                    ServiceId::OAuthProxy,
                    false,
                    "Rotated OAuth passcode and revoked all active tokens.".into(),
                );
                Ok(next)
            }
            OAuthMode::External { .. } => {
                let Some(path) = &cfg.external_oauth_passcode_file else {
                    return Err("No external_oauth_passcode_file configured.".into());
                };
                let fresh = generate_passcode();
                write_secret_file(path, &format!("{fresh}\n"))
                    .map_err(|e| format!("write {}: {e}", path.display()))?;
                self.push_log(
                    ServiceId::OAuthProxy,
                    false,
                    "Rotated external OAuth passcode file.".into(),
                );
                Ok(fresh)
            }
            OAuthMode::Disabled => Err("OAuth is disabled.".into()),
        }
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
        if let Err(err) = self.start_service(ServiceId::Supergateway, cfg, target, preflight) {
            self.stop_all();
            return Err(err);
        }
        if !matches!(cfg.oauth_mode, OAuthMode::Disabled)
            && let Err(err) = self.start_service(ServiceId::OAuthProxy, cfg, target, preflight)
        {
            self.stop_all();
            return Err(err);
        }
        if let Err(err) = self.start_service(ServiceId::Tunnel, cfg, target, preflight) {
            self.stop_all();
            return Err(err);
        }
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
            guard.oauth_mode_enabled = !matches!(cfg.oauth_mode, OAuthMode::Disabled);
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
        let mut sg_proc = None;
        let mut ext_oauth_proc = None;
        let mut builtin_handle = None;
        let mut tunnel_proc = None;
        let mut stop_tunnel_too = false;

        {
            let mut guard = self.inner.lock().unwrap();
            match id {
                ServiceId::Supergateway => {
                    sg_proc = guard.supergateway_proc.take();
                    guard.supergateway_state = ServiceState::Stopped;
                }
                ServiceId::OAuthProxy => {
                    builtin_handle = guard.builtin_oauth_handle.take();
                    ext_oauth_proc = guard.external_oauth_proc.take();
                    guard.oauth_state = ServiceState::Stopped;
                    if (guard.oauth_mode_enabled || !guard.allow_unauthenticated_tunnel)
                        && guard.tunnel_state.is_active()
                    {
                        stop_tunnel_too = true;
                    }
                }
                ServiceId::Tunnel => {
                    tunnel_proc = guard.tunnel_proc.take();
                    guard.tunnel_url = None;
                    guard.tunnel_state = ServiceState::Stopped;
                }
            }
        }

        // Stop processes outside the mutex lock so GUI & log readers never stall.
        if let Some(mut p) = sg_proc {
            p.stop();
        }
        if let Some(mut h) = builtin_handle {
            h.stop();
        }
        if let Some(mut p) = ext_oauth_proc {
            p.stop();
        }
        if let Some(mut p) = tunnel_proc {
            p.stop();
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

    fn ensure_wsl_internal_key(&self, distro: &str) -> Result<String, String> {
        let (existing, internal_key) = {
            let g = self.inner.lock().unwrap();
            (g.wsl_staged_key_path.clone(), g.internal_api_key.clone())
        };
        if let Some(path) = existing {
            return Ok(path);
        }
        let wsl_key = format!("/tmp/sg-tray-internal-{}.key", std::process::id());
        let script = format!(
            "umask 077 && printf '%s\\n' {} > {}",
            shell_quote(&internal_key),
            wsl_key
        );
        let mut c = std::process::Command::new("wsl.exe");
        c.args(["-d", distro, "--", "bash", "-lc", &script]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x0800_0000);
        }
        let out = c
            .output()
            .map_err(|e| format!("stage WSL key via wsl.exe: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "Failed to write WSL key file: {}",
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        self.inner.lock().unwrap().wsl_staged_key_path = Some(wsl_key.clone());
        Ok(wsl_key)
    }

    fn start_supergateway(&self, cfg: &AppConfig, target: &ResolvedTarget) -> Result<(), String> {
        self.stop_service(ServiceId::Supergateway);
        let target_env = TargetEnv::from(target);
        let cfg_arg = match target {
            ResolvedTarget::Wsl { .. } => windows_path_to_wsl(&cfg.config_path),
            _ => cfg.config_path.to_string_lossy().into_owned(),
        };

        let key_arg = if !matches!(cfg.oauth_mode, OAuthMode::Disabled) {
            match &target_env {
                TargetEnv::Wsl(distro) => Some(self.ensure_wsl_internal_key(distro)?),
                _ => Some(
                    self.inner
                        .lock()
                        .unwrap()
                        .internal_key_path
                        .to_string_lossy()
                        .into_owned(),
                ),
            }
        } else {
            None
        };

        let mut args = vec![
            "--config".to_string(),
            cfg_arg,
            "--host".to_string(),
            "127.0.0.1".to_string(),
            "--port".to_string(),
            cfg.supergateway_port.to_string(),
        ];
        if let Some(k) = key_arg {
            args.push("--apiKeyFile".to_string());
            args.push(k);
        }

        {
            self.inner.lock().unwrap().supergateway_state = ServiceState::Starting;
        }
        (self.wake)();

        let inner_log = Arc::clone(&self.inner);
        let wake_log = Arc::clone(&self.wake);
        let inner_exit = Arc::clone(&self.inner);
        let wake_exit = Arc::clone(&self.wake);

        let mut proc = ManagedProcess::spawn(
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

        let deadline = Instant::now() + Duration::from_secs(6);
        let mut ready = false;
        while Instant::now() < deadline {
            if proc.is_exited() {
                let summary = proc
                    .exit_summary()
                    .unwrap_or_else(|| "exited during startup".into());
                self.inner.lock().unwrap().supergateway_state =
                    ServiceState::Failed(summary.clone());
                (self.wake)();
                return Err(format!("Supergateway failed to start ({summary})"));
            }
            if check_tcp_reachable(cfg.supergateway_port, Duration::from_millis(120)) {
                ready = true;
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }

        if !ready {
            proc.stop();
            let err = format!(
                "Supergateway did not listen on 127.0.0.1:{} within 6s",
                cfg.supergateway_port
            );
            self.inner.lock().unwrap().supergateway_state = ServiceState::Failed(err.clone());
            (self.wake)();
            return Err(err);
        }

        let mut guard = self.inner.lock().unwrap();
        guard.supergateway_proc = Some(proc);
        guard.supergateway_state = ServiceState::Running;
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
                let handle = self.runtime.block_on(start_oauth_proxy(
                    port,
                    upstream,
                    internal_key,
                    store,
                ))?;
                let mut g = self.inner.lock().unwrap();
                g.builtin_oauth_handle = Some(handle);
                g.oauth_state = ServiceState::Running;
                drop(g);
                self.push_log(
                    ServiceId::OAuthProxy,
                    false,
                    format!(
                        "Built-in OAuth 2.1 proxy listening on http://127.0.0.1:{port} -> 127.0.0.1:{upstream}"
                    ),
                );
                Ok(())
            }
            OAuthMode::External { command } => {
                if command.trim().is_empty() {
                    return Err("External OAuth command cannot be empty.".into());
                }
                let target_env = TargetEnv::from(target);
                let (key_file, pass_file) = self.external_oauth_paths(cfg, target, &target_env)?;
                let env = build_external_oauth_env(cfg, &key_file, &pass_file);
                let (prog, args) = if matches!(target_env, TargetEnv::WindowsNative) {
                    (
                        "cmd.exe".to_string(),
                        vec!["/C".to_string(), command.clone()],
                    )
                } else {
                    ("bash".to_string(), vec!["-lc".to_string(), command.clone()])
                };

                {
                    self.inner.lock().unwrap().oauth_state = ServiceState::Starting;
                }
                (self.wake)();

                let inner_log = Arc::clone(&self.inner);
                let wake_log = Arc::clone(&self.wake);
                let inner_exit = Arc::clone(&self.inner);
                let wake_exit = Arc::clone(&self.wake);

                let mut proc = ManagedProcess::spawn(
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

                let deadline = Instant::now() + Duration::from_secs(6);
                let mut ready = false;
                while Instant::now() < deadline {
                    if proc.is_exited() {
                        let summary = proc
                            .exit_summary()
                            .unwrap_or_else(|| "exited during startup".into());
                        self.inner.lock().unwrap().oauth_state =
                            ServiceState::Failed(summary.clone());
                        (self.wake)();
                        return Err(format!("External OAuth proxy exited ({summary})"));
                    }
                    if check_tcp_reachable(cfg.oauth_port, Duration::from_millis(120)) {
                        ready = true;
                        break;
                    }
                    thread::sleep(Duration::from_millis(100));
                }

                if !ready {
                    proc.stop();
                    let err = format!(
                        "External OAuth proxy did not listen on 127.0.0.1:{} within 6s",
                        cfg.oauth_port
                    );
                    self.inner.lock().unwrap().oauth_state = ServiceState::Failed(err.clone());
                    (self.wake)();
                    return Err(err);
                }

                let mut g = self.inner.lock().unwrap();
                g.external_oauth_proc = Some(proc);
                g.oauth_state = ServiceState::Running;
                (self.wake)();
                Ok(())
            }
        }
    }

    fn external_oauth_paths(
        &self,
        cfg: &AppConfig,
        target: &ResolvedTarget,
        target_env: &TargetEnv,
    ) -> Result<(PathBuf, PathBuf), String> {
        let raw_pass = cfg
            .external_oauth_passcode_file
            .clone()
            .unwrap_or_else(|| self.oauth_store.lock().unwrap().passcode_file());
        match (target, target_env) {
            (ResolvedTarget::Wsl { .. }, TargetEnv::Wsl(distro)) => {
                let wsl_key = self.ensure_wsl_internal_key(distro)?;
                Ok((
                    PathBuf::from(wsl_key),
                    PathBuf::from(windows_path_to_wsl(&raw_pass)),
                ))
            }
            _ => Ok((
                self.inner.lock().unwrap().internal_key_path.clone(),
                raw_pass,
            )),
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

        let named_mode = cfg.tunnel_token_file.is_some();
        let args = tunnel_args(cfg, upstream_port);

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

        {
            let mut guard = self.inner.lock().unwrap();
            guard.tunnel_proc = Some(proc);
            if named_mode {
                // No trycloudflare URL will ever be parsed from logs;
                // the configured hostname (if any) is the public URL.
                guard.tunnel_state = ServiceState::Running;
                guard.tunnel_url = cfg.tunnel_hostname.as_ref().map(|h| format!("https://{h}"));
            }
        }
        if named_mode {
            self.push_log(
                ServiceId::Tunnel,
                false,
                "Named tunnel mode (token-file); route configured in the Cloudflare dashboard."
                    .to_string(),
            );
        }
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

/// cloudflared arguments for the configured tunnel mode: quick
/// tunnel (`--url` to the local upstream) by default, or named
/// tunnel (`run --token-file`) when a token file is configured.
/// Extra user args are appended verbatim at the end (existing
/// behavior; the token file itself is never echoed into logs).
fn tunnel_args(cfg: &AppConfig, upstream_port: u16) -> Vec<String> {
    let mut args = vec!["tunnel".to_string(), "--no-autoupdate".to_string()];
    if let Some(token_file) = &cfg.tunnel_token_file {
        args.push("run".to_string());
        args.push("--token-file".to_string());
        args.push(token_file.to_string_lossy().into_owned());
    } else {
        args.push("--url".to_string());
        args.push(format!("http://127.0.0.1:{upstream_port}"));
    }
    args.extend(cfg.extra_tunnel_args.iter().cloned());
    args
}

pub fn classify_log_level(service: ServiceId, is_stderr: bool, line: &str) -> LogLevel {
    match service {
        ServiceId::Tunnel => {
            if line.contains("Z ERR ")
                || line.contains("Z FTL ")
                || line.starts_with("ERR ")
                || line.starts_with("FTL ")
            {
                return LogLevel::Error;
            }
            if line.contains("Z WRN ") || line.starts_with("WRN ") {
                return LogLevel::Warn;
            }
            if line.contains("Z INF ") || line.starts_with("INF ") {
                return LogLevel::Info;
            }
            if is_stderr {
                let lower = line.to_ascii_lowercase();
                if (lower.contains("error") && !lower.contains("error=\"\""))
                    || lower.contains("fatal")
                    || (lower.contains("failed") && !lower.contains("hard_fail=false"))
                {
                    return LogLevel::Error;
                }
            }
            LogLevel::Info
        }
        ServiceId::Supergateway | ServiceId::OAuthProxy => {
            if !is_stderr {
                return LogLevel::Info;
            }
            let lower = line.to_ascii_lowercase();
            if (lower.contains("warn") || lower.contains("wrn"))
                && !lower.contains("err")
                && !lower.contains("failed")
            {
                LogLevel::Warn
            } else {
                LogLevel::Error
            }
        }
    }
}

fn format_local_hms() -> String {
    #[cfg(unix)]
    {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as libc::time_t;
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        let ok = unsafe { !libc::localtime_r(&secs, &mut tm).is_null() };
        if ok {
            return format!("{:02}:{:02}:{:02}", tm.tm_hour, tm.tm_min, tm.tm_sec);
        }
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::SYSTEMTIME;
        use windows_sys::Win32::System::SystemInformation::GetLocalTime;
        let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
        unsafe { GetLocalTime(&mut st) };
        return format!("{:02}:{:02}:{:02}", st.wHour, st.wMinute, st.wSecond);
    }
    #[allow(unreachable_code)]
    {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let h = (secs / 3600) % 24;
        let m = (secs / 60) % 60;
        let s = secs % 60;
        format!("{h:02}:{m:02}:{s:02}")
    }
}

fn append_log(inner: &Arc<Mutex<StackInner>>, service: ServiceId, is_err: bool, line: String) {
    let level = classify_log_level(service, is_err, &line);
    let mut g = inner.lock().unwrap();
    if g.logs.len() >= MAX_LOGS {
        g.logs.pop_front();
    }
    g.log_seq += 1;
    g.logs.push_back(LogEntry {
        timestamp: format_local_hms(),
        service,
        line,
        level,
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

/// Load the persisted internal API key, generating and storing one
/// (0600) only when the file is missing or blank. Mirrors the passcode
/// rule in `OAuthStore::load_or_init`: any non-empty trimmed content
/// is accepted as-is, so hand-seeded keys keep working. Persisting
/// (instead of rotating on every construction) keeps external
/// consumers of the file — e.g. a local MCP client configured with
/// the key — valid across restarts.
fn load_or_create_internal_key(path: &Path) -> Result<String, String> {
    // Hardened loader (Ep4, from Ep2b/Ep2c audits): reject symlinks
    // (never follow or chmod through a link), require a regular file,
    // read through the opened handle with a hard byte bound, reject
    // non-UTF-8 / interior whitespace or control characters, and
    // self-heal loose permissions via fchmod on the handle.
    const MAX_KEY_FILE_BYTES: u64 = 4096;
    let generate = |path: &Path| -> Result<String, String> {
        let fresh = generate_hex_key();
        write_secret_file(path, &format!("{fresh}\n"))
            .map_err(|e| format!("write internal key {}: {e}", path.display()))?;
        Ok(fresh)
    };
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return generate(path),
        Err(e) => return Err(format!("stat internal key {}: {e}", path.display())),
    };
    if meta.file_type().is_symlink() {
        return Err(format!(
            "internal key {} is a symlink; refusing to follow it",
            path.display()
        ));
    }
    if !meta.is_file() {
        return Err(format!(
            "internal key {} is not a regular file",
            path.display()
        ));
    }
    let mut file =
        fs::File::open(path).map_err(|e| format!("open internal key {}: {e}", path.display()))?;
    let handle_meta = file
        .metadata()
        .map_err(|e| format!("stat internal key {}: {e}", path.display()))?;
    if !handle_meta.is_file() {
        return Err(format!(
            "internal key {} is not a regular file",
            path.display()
        ));
    }
    let mut buf = Vec::new();
    {
        use std::io::Read as _;
        file.by_ref()
            .take(MAX_KEY_FILE_BYTES + 1)
            .read_to_end(&mut buf)
            .map_err(|e| format!("read internal key {}: {e}", path.display()))?;
    }
    if buf.len() as u64 > MAX_KEY_FILE_BYTES {
        return Err(format!(
            "internal key file {} exceeds {} bytes limit",
            path.display(),
            MAX_KEY_FILE_BYTES
        ));
    }
    let existing = String::from_utf8(buf)
        .map_err(|e| format!("internal key {} is not valid UTF-8: {e}", path.display()))?;
    let trimmed = existing.trim();
    if trimmed.is_empty() {
        return generate(path);
    }
    if !trimmed.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(format!(
            "internal key {} contains non-printable or whitespace characters",
            path.display()
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if handle_meta.permissions().mode() & 0o077 != 0 {
            file.set_permissions(fs::Permissions::from_mode(0o600))
                .map_err(|e| format!("chmod internal key {}: {e}", path.display()))?;
        }
        // Unconditional post-read verify: a file loosened during the
        // read window must not be returned as a 0600 key.
        let after = file
            .metadata()
            .map_err(|e| format!("stat internal key {}: {e}", path.display()))?;
        if after.permissions().mode() & 0o777 != 0o600 {
            return Err(format!(
                "internal key {} permissions {:o} could not be tightened to 0600",
                path.display(),
                after.permissions().mode() & 0o777
            ));
        }
    }
    Ok(trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_controller(dir: &Path) -> StackController {
        let _ = std::fs::remove_dir_all(dir);
        let store = OAuthStore::load_or_init(dir).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        StackController {
            inner: Arc::new(Mutex::new(StackInner {
                supergateway_state: ServiceState::Stopped,
                oauth_state: ServiceState::Stopped,
                tunnel_state: ServiceState::Stopped,
                supergateway_proc: None,
                external_oauth_proc: None,
                builtin_oauth_handle: None,
                tunnel_proc: None,
                tunnel_url: None,
                route_paths: vec!["/mcp".into()],
                oauth_mode_enabled: true,
                allow_unauthenticated_tunnel: false,
                internal_api_key: "k".into(),
                internal_key_path: dir.join("k"),
                wsl_staged_key_path: Some("/tmp/test-wsl.key".into()),
                logs: VecDeque::new(),
                log_seq: 0,
            })),
            runtime: Arc::new(runtime),
            oauth_store: Arc::new(Mutex::new(store)),
            wake: Arc::new(|| {}),
        }
    }

    #[test]
    fn test_internal_key_load_or_create_persists_across_calls() {
        let dir = std::env::temp_dir().join(format!("sg-tray-key-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join(".internal-api-key");

        let first = load_or_create_internal_key(&path).unwrap();
        assert_eq!(first.len(), 64);
        assert!(first.chars().all(|c| c.is_ascii_hexdigit()));

        let second = load_or_create_internal_key(&path).unwrap();
        assert_eq!(
            first, second,
            "existing key file must be reused, not rotated"
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_internal_key_load_or_create_respects_existing_value() {
        let dir =
            std::env::temp_dir().join(format!("sg-tray-key-seed-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(".internal-api-key");
        std::fs::write(&path, "seeded-key-value\n").unwrap();

        assert_eq!(
            load_or_create_internal_key(&path).unwrap(),
            "seeded-key-value"
        );
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "seeded-key-value\n",
            "existing key file must be left byte-identical"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_internal_key_load_or_create_replaces_blank_file() {
        let dir =
            std::env::temp_dir().join(format!("sg-tray-key-blank-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(".internal-api-key");
        std::fs::write(&path, "  \n").unwrap();

        let key = load_or_create_internal_key(&path).unwrap();
        assert_eq!(key.len(), 64);
        assert_eq!(load_or_create_internal_key(&path).unwrap(), key);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_internal_key_existing_file_is_chmodded_0600() {
        let dir =
            std::env::temp_dir().join(format!("sg-tray-key-chmod-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(".internal-api-key");
        std::fs::write(&path, "seeded-key-value\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
            assert_eq!(
                load_or_create_internal_key(&path).unwrap(),
                "seeded-key-value"
            );
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "loaded key file must be tightened to 0600");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_internal_key_oversized_file_is_rejected() {
        let dir = std::env::temp_dir().join(format!("sg-tray-key-big-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(".internal-api-key");
        std::fs::write(&path, "a".repeat(8192)).unwrap();
        assert!(
            load_or_create_internal_key(&path).is_err(),
            "oversized key file must be rejected, not read unbounded"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_internal_key_io_error_is_not_silently_rotated() {
        let dir =
            std::env::temp_dir().join(format!("sg-tray-key-ioerr-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join(".internal-api-key");
        std::fs::create_dir_all(&path).unwrap(); // a directory where the file should be
        assert!(
            load_or_create_internal_key(&path).is_err(),
            "IO errors must propagate instead of silently generating a new key"
        );
        assert!(
            path.is_dir(),
            "error path must not overwrite/rotate anything"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn test_internal_key_symlink_is_rejected_without_touching_target() {
        let dir =
            std::env::temp_dir().join(format!("sg-tray-key-symlink-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("target-key");
        std::fs::write(&target, "seeded-key-value\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o644)).unwrap();
        }
        let path = dir.join(".internal-api-key");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, &path).unwrap();

        assert!(
            load_or_create_internal_key(&path).is_err(),
            "symlinked key file must be rejected, never followed"
        );
        assert_eq!(
            std::fs::read_to_string(&target).unwrap(),
            "seeded-key-value\n",
            "symlink target content must be untouched"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&target).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o644, "symlink target permissions must be untouched");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn test_internal_key_dangling_symlink_is_rejected_not_generated() {
        let dir =
            std::env::temp_dir().join(format!("sg-tray-key-dangle-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(".internal-api-key");
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.join("does-not-exist"), &path).unwrap();

        assert!(
            load_or_create_internal_key(&path).is_err(),
            "dangling symlink must fail closed, not trigger generation"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_internal_key_non_utf8_is_rejected_without_rotation() {
        let dir =
            std::env::temp_dir().join(format!("sg-tray-key-utf8-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(".internal-api-key");
        std::fs::write(&path, [0xff_u8, 0xfe, 0x41]).unwrap();

        assert!(load_or_create_internal_key(&path).is_err());
        assert_eq!(
            std::fs::read(&path).unwrap(),
            vec![0xff_u8, 0xfe, 0x41],
            "invalid key file must be left byte-identical"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_internal_key_interior_whitespace_is_rejected() {
        let dir = std::env::temp_dir().join(format!("sg-tray-key-ws-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(".internal-api-key");
        std::fs::write(&path, "seeded key with spaces\n").unwrap();

        assert!(
            load_or_create_internal_key(&path).is_err(),
            "interior whitespace/control chars in key must be rejected"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_internal_key_bom_prefixed_is_rejected() {
        let dir = std::env::temp_dir().join(format!("sg-tray-key-bom-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(".internal-api-key");
        std::fs::write(&path, "\u{feff}seeded-key-value\n").unwrap();

        assert!(
            load_or_create_internal_key(&path).is_err(),
            "non-printable-ASCII key content (BOM) must be rejected"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_tunnel_args_quick_mode_uses_url() {
        let cfg = AppConfig::default();
        let args = tunnel_args(&cfg, 8002);
        assert_eq!(
            args,
            vec![
                "tunnel",
                "--no-autoupdate",
                "--url",
                "http://127.0.0.1:8002"
            ]
        );
    }

    #[test]
    fn test_tunnel_args_named_mode_uses_token_file() {
        let cfg = AppConfig {
            tunnel_token_file: Some(PathBuf::from("/span/secrets/cf-token")),
            ..Default::default()
        };
        let args = tunnel_args(&cfg, 8002);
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
    fn test_tunnel_args_preserves_extra_args_at_end() {
        let cfg = AppConfig {
            extra_tunnel_args: vec!["--protocol".to_string(), "http2".to_string()],
            ..Default::default()
        };
        let args = tunnel_args(&cfg, 8000);
        assert_eq!(args.last().map(String::as_str), Some("http2"));
        assert!(args.contains(&"http://127.0.0.1:8000".to_string()));
    }

    #[test]
    fn test_extract_trycloudflare_url() {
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

    #[test]
    fn test_build_external_oauth_env() {
        let cfg = AppConfig {
            supergateway_port: 8111,
            oauth_port: 8112,
            ..Default::default()
        };
        let env = build_external_oauth_env(&cfg, Path::new("/tmp/key"), Path::new("/tmp/pass"));
        assert!(env.contains(&(
            "SUPERGATEWAY_UPSTREAM_URL".into(),
            "http://127.0.0.1:8111".into()
        )));
        assert!(env.contains(&("SUPERGATEWAY_LISTEN_HOST".into(), "127.0.0.1".into())));
        assert!(env.contains(&("SUPERGATEWAY_LISTEN_PORT".into(), "8112".into())));
        assert!(env.contains(&("SUPERGATEWAY_INTERNAL_KEY_FILE".into(), "/tmp/key".into())));
        assert!(env.contains(&("SUPERGATEWAY_PASSCODE_FILE".into(), "/tmp/pass".into())));
    }

    #[test]
    fn test_stopping_oauth_stops_tunnel_when_unauth_disallowed() {
        let dir = std::env::temp_dir().join(format!("sg-tray-stack-test-{}", std::process::id()));
        let ctrl = test_controller(&dir);
        {
            let mut g = ctrl.inner.lock().unwrap();
            g.supergateway_state = ServiceState::Running;
            g.oauth_state = ServiceState::Running;
            g.tunnel_state = ServiceState::Running;
            g.tunnel_url = Some("https://demo.trycloudflare.com".into());
        }

        ctrl.stop_service(ServiceId::OAuthProxy);
        let snap = ctrl.snapshot();
        assert_eq!(snap.oauth_proxy, ServiceState::Stopped);
        assert_eq!(snap.tunnel, ServiceState::Stopped);
        assert_eq!(snap.tunnel_url, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_external_oauth_wsl_env_paths_translated_and_passcode_rotated() {
        let dir = std::env::temp_dir().join(format!("sg-tray-ext-test-{}", std::process::id()));
        let ctrl = test_controller(&dir);
        let ext_pass = dir.join("ext-pass.txt");
        write_secret_file(&ext_pass, "InitialPass123\n").unwrap();

        let cfg = AppConfig {
            oauth_mode: OAuthMode::External {
                command: "echo test".into(),
            },
            external_oauth_passcode_file: Some(ext_pass.clone()),
            ..Default::default()
        };
        assert_eq!(ctrl.passcode(&cfg).as_deref(), Some("InitialPass123"));
        let rotated = ctrl.regenerate_passcode(&cfg).unwrap();
        assert_ne!(rotated, "InitialPass123");
        assert_eq!(ctrl.passcode(&cfg).as_deref(), Some(rotated.as_str()));

        let wsl_target = ResolvedTarget::Wsl {
            distro: "Ubuntu".into(),
            mirrored_networking: true,
        };
        let (k, p) = ctrl
            .external_oauth_paths(&cfg, &wsl_target, &TargetEnv::Wsl("Ubuntu".into()))
            .unwrap();
        assert!(k.to_string_lossy().starts_with('/'));
        assert!(!p.to_string_lossy().contains('\\'));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_classify_log_level_cloudflared_and_supergateway() {
        assert_eq!(
            classify_log_level(
                ServiceId::Tunnel,
                true,
                "2026-12-12T12:52:46Z INF Requesting new quick Tunnel on trycloudflare.com..."
            ),
            LogLevel::Info
        );
        assert_eq!(
            classify_log_level(
                ServiceId::Tunnel,
                true,
                "2026-12-12T12:52:56Z INF precheck complete hard_fail=false status=pass"
            ),
            LogLevel::Info
        );
        assert_eq!(
            classify_log_level(
                ServiceId::Tunnel,
                true,
                "2026-12-12T12:52:50Z WRN Retrying connection in up to 2s"
            ),
            LogLevel::Warn
        );
        assert_eq!(
            classify_log_level(
                ServiceId::Tunnel,
                true,
                "2026-12-12T12:52:50Z ERR Connection terminated connIndex=0"
            ),
            LogLevel::Error
        );
        assert_eq!(
            classify_log_level(ServiceId::Supergateway, true, "npm warn exec"),
            LogLevel::Warn
        );
        assert_eq!(
            classify_log_level(ServiceId::Supergateway, true, "Error: EADDRINUSE"),
            LogLevel::Error
        );
    }
}
