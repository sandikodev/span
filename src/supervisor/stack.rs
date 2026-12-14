use crate::config::AppConfig;
use crate::platform::ResolvedTarget;
use crate::platform::preflight::{PreflightReport, TargetEnv};
use crate::supervisor::process::{CommandSpec, ManagedProcess};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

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

pub(super) struct StackInner {
    pub(super) supergateway_state: ServiceState,
    pub(super) tunnel_state: ServiceState,
    pub(super) supergateway_proc: Option<ManagedProcess>,
    pub(super) tunnel_proc: Option<ManagedProcess>,
    pub(super) tunnel_url: Option<String>,
    pub(super) route_paths: Vec<String>,
    pub(super) logs: VecDeque<LogEntry>,
    pub(super) log_seq: u64,
}

pub struct StackController {
    pub(super) inner: Arc<Mutex<StackInner>>,
    pub(super) wake: Arc<dyn Fn() + Send + Sync>,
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

    fn start_tunnel(
        &self,
        cfg: &AppConfig,
        target: &ResolvedTarget,
        _preflight: &PreflightReport,
    ) -> Result<(), String> {
        for a in &cfg.extra_tunnel_args {
            let key = a.split('=').next().unwrap_or(a.as_str());
            if matches!(key, "--url" | "--token-file") {
                return Err(format!(
                    "extra_tunnel_args must not override {key}: the tunnel endpoint is set by Span from tunnel config"
                ));
            }
        }
        let provider = crate::supervisor::tunnel::provider_by_name(&cfg.tunnel_provider)?;
        let spec = crate::supervisor::tunnel::TunnelSpec {
            local_port: cfg.supergateway_port,
            token_file: cfg.tunnel_token_file.clone(),
            hostname: cfg.tunnel_hostname.clone(),
            extra_args: cfg.extra_tunnel_args.clone(),
        };

        self.stop_service(ServiceId::Tunnel);

        let tunnel_target = TargetEnv::from(target);

        let named_mode = spec.token_file.is_some();
        let args = provider.build_args(&spec);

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

        let provider_log = Arc::clone(&provider);
        let proc = ManagedProcess::spawn(
            CommandSpec {
                target: tunnel_target,
                program: provider.binary().to_string(),
                args,
                env: vec![],
            },
            move |is_err, line| {
                if let Some(url) = provider_log.extract_url(&line) {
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

    pub(super) fn push_log(&self, service: ServiceId, is_err: bool, line: String) {
        append_log(&self.inner, service, is_err, line);
        (self.wake)();
    }
}

impl Drop for StackController {
    fn drop(&mut self) {
        self.stop_all();
    }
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

pub(super) fn append_log(
    inner: &Arc<Mutex<StackInner>>,
    service: ServiceId,
    is_err: bool,
    line: String,
) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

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
    fn test_start_tunnel_rejects_endpoint_override_in_extra_args() {
        let dir =
            std::env::temp_dir().join(format!("span-tunnel-override-test-{}", std::process::id()));
        let controller = test_controller(&dir);
        let cfg = AppConfig {
            extra_tunnel_args: vec!["--url".to_string(), "http://127.0.0.1:9999".to_string()],
            ..Default::default()
        };
        let report = crate::platform::preflight::PreflightReport {
            endpoints: Vec::new(),
            items: Vec::new(),
        };
        let err = controller
            .start_tunnel(
                &cfg,
                &crate::platform::detect::ResolvedTarget::UnixNative,
                &report,
            )
            .unwrap_err();
        assert!(err.contains("must not override --url"), "got: {err}");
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
