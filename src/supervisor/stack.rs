use crate::config::AppConfig;
use crate::platform::ResolvedTarget;
use crate::platform::detect::{check_tcp_reachable, windows_path_to_wsl};
use crate::platform::preflight::{PreflightReport, TargetEnv};
use crate::supervisor::process::{CommandSpec, ManagedProcess};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MAX_LOGS: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceId {
    Supergateway,
    Tunnel,
}

impl ServiceId {
    pub fn label(self) -> &'static str {
        match self {
            Self::Supergateway => "Supergateway",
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
    tunnel_state: ServiceState,
    supergateway_proc: Option<ManagedProcess>,
    tunnel_proc: Option<ManagedProcess>,
    tunnel_url: Option<String>,
    route_paths: Vec<String>,
    logs: VecDeque<LogEntry>,
    log_seq: u64,
}

pub struct StackController {
    inner: Arc<Mutex<StackInner>>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl StackController {
    pub fn new(wake: Arc<dyn Fn() + Send + Sync>) -> Result<Self, String> {
        Ok(Self {
            inner: Arc::new(Mutex::new(StackInner {
                supergateway_state: ServiceState::Stopped,
                tunnel_state: ServiceState::Stopped,
                supergateway_proc: None,
                tunnel_proc: None,
                tunnel_url: None,
                route_paths: vec!["/mcp".to_string()],
                logs: VecDeque::with_capacity(MAX_LOGS),
                log_seq: 0,
            })),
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
            tunnel: guard.tunnel_state.clone(),
            tunnel_url: guard.tunnel_url.clone(),
            endpoints,
            logs: guard.logs.iter().cloned().collect(),
            log_seq: guard.log_seq,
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
        if let Err(err) = self.start_service(ServiceId::Tunnel, cfg, target, preflight) {
            self.stop_all();
            return Err(err);
        }
        Ok(())
    }

    pub fn stop_all(&self) {
        self.stop_service(ServiceId::Tunnel);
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
            ServiceId::Tunnel => self.start_tunnel(cfg, target, preflight),
        }
    }

    pub fn stop_service(&self, id: ServiceId) {
        let mut sg_proc = None;
        let mut tunnel_proc = None;

        {
            let mut guard = self.inner.lock().unwrap();
            match id {
                ServiceId::Supergateway => {
                    sg_proc = guard.supergateway_proc.take();
                    guard.supergateway_state = ServiceState::Stopped;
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
        if let Some(mut p) = tunnel_proc {
            p.stop();
        }
        (self.wake)();
    }

    fn start_supergateway(&self, cfg: &AppConfig, target: &ResolvedTarget) -> Result<(), String> {
        self.stop_service(ServiceId::Supergateway);
        let target_env = TargetEnv::from(target);
        let cfg_arg = match target {
            ResolvedTarget::Wsl { .. } => windows_path_to_wsl(&cfg.config_path),
            _ => cfg.config_path.to_string_lossy().into_owned(),
        };

        let mut args = vec![
            "--config".to_string(),
            cfg_arg,
            "--host".to_string(),
            "127.0.0.1".to_string(),
            "--port".to_string(),
            cfg.supergateway_port.to_string(),
        ];
        args.extend(cfg.supergateway_extra_args.iter().cloned());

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
        drop(guard);
        if !cfg.has_native_supergateway_auth() {
            self.push_log(
                ServiceId::Supergateway,
                false,
                "Warning: no supergateway API key configured (--apiKey/--apiKeyFile); anyone who can reach the tunnel URL can use your MCP servers.".into(),
            );
        }
        (self.wake)();
        Ok(())
    }

    fn start_tunnel(
        &self,
        cfg: &AppConfig,
        target: &ResolvedTarget,
        preflight: &PreflightReport,
    ) -> Result<(), String> {
        if cfg.tunnel_provider != "cloudflared" {
            return Err(format!(
                "unknown tunnel provider '{}'; supported providers: cloudflared",
                cfg.tunnel_provider
            ));
        }

        self.stop_service(ServiceId::Tunnel);
        let upstream_port = cfg.supergateway_port;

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
        ServiceId::Supergateway => {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn test_controller(dir: &Path) -> StackController {
        let _ = std::fs::remove_dir_all(dir);
        StackController {
            inner: Arc::new(Mutex::new(StackInner {
                supergateway_state: ServiceState::Stopped,
                tunnel_state: ServiceState::Stopped,
                supergateway_proc: None,
                tunnel_proc: None,
                tunnel_url: None,
                route_paths: vec!["/mcp".into()],
                logs: VecDeque::new(),
                log_seq: 0,
            })),
            wake: Arc::new(|| {}),
        }
    }

    #[test]
    fn test_tunnel_args_quick_mode_uses_url() {
        let cfg = AppConfig::default();
        let args = tunnel_args(&cfg, cfg.supergateway_port);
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
    fn test_tunnel_args_named_mode_uses_token_file() {
        let cfg = AppConfig {
            tunnel_token_file: Some(PathBuf::from("/span/secrets/cf-token")),
            ..Default::default()
        };
        let args = tunnel_args(&cfg, cfg.supergateway_port);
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
    fn test_start_tunnel_rejects_unknown_provider() {
        let dir =
            std::env::temp_dir().join(format!("span-tunnel-provider-test-{}", std::process::id()));
        let controller = test_controller(&dir);
        let cfg = AppConfig {
            tunnel_provider: "ngrok".to_string(),
            ..Default::default()
        };
        let report = crate::platform::preflight::PreflightReport {
            endpoints: Vec::new(),
            items: Vec::new(),
            use_windows_cloudflared_fallback: false,
        };
        let err = controller
            .start_tunnel(
                &cfg,
                &crate::platform::detect::ResolvedTarget::UnixNative,
                &report,
            )
            .unwrap_err();
        assert!(
            err.contains("unknown tunnel provider 'ngrok'"),
            "got: {err}"
        );
        assert!(err.contains("cloudflared"), "got: {err}");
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
