//! The background supervisor: owns the stack, publishes state, tears down on exit.
//!
//! Started by `span start` as a detached child (or in the foreground by
//! `span start --foreground` / `span supervise`). It holds the supervisor file
//! lock, runs the same `StackController` the desktop UI uses, and reacts to
//! three shutdown triggers:
//!
//! * `SIGINT` / `SIGTERM` / `SIGHUP` (Unix) or console control events (Windows),
//! * the `state/stop.request` file that `span stop` writes (works everywhere),
//! * `StackController` dropping on any exit path, which stops the children.

use super::{Cli, CliError, EXIT_OK};
use crate::config::AppConfig;
use crate::platform::detect::detect_environment;
use crate::platform::local_datetime;
use crate::platform::preflight::{OsCommandRunner, run_preflight};
use crate::state::{
    STATE_SCHEMA_VERSION, ServiceEntry, StackState, SupervisorLock, clear_state, ensure_dirs,
    now_unix, stack_log_path, stop_request_path, stop_requested,
};
use crate::supervisor::{ServiceState, StackController, StackSnapshot};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

/// Rotate the log before it grows past this size (checked at startup only).
const MAX_LOG_BYTES: u64 = 8 * 1024 * 1024;

static SHUTDOWN: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
extern "C" fn on_signal(_signal: libc::c_int) {
    SHUTDOWN.store(true, Ordering::SeqCst);
}

#[cfg(unix)]
fn install_signal_handlers() {
    unsafe {
        let handler = on_signal as *const () as libc::sighandler_t;
        libc::signal(libc::SIGINT, handler);
        libc::signal(libc::SIGTERM, handler);
        libc::signal(libc::SIGHUP, handler);
    }
}

#[cfg(windows)]
unsafe extern "system" fn on_console_ctrl(_ctrl_type: u32) -> i32 {
    SHUTDOWN.store(true, Ordering::SeqCst);
    1
}

#[cfg(windows)]
fn install_signal_handlers() {
    use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
    unsafe {
        SetConsoleCtrlHandler(Some(on_console_ctrl), 1);
    }
}

struct LogFile {
    file: File,
}

impl LogFile {
    fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
        }
        rotate_if_large(path);
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|e| format!("open {}: {e}", path.display()))?;
        Ok(Self { file })
    }

    fn line(&mut self, text: &str) {
        let _ = writeln!(self.file, "{text}");
        let _ = self.file.flush();
    }
}

fn rotate_if_large(path: &Path) {
    let too_large = fs::metadata(path)
        .map(|m| m.len() > MAX_LOG_BYTES)
        .unwrap_or(false);
    if !too_large {
        return;
    }
    let rotated = path.with_extension("log.1");
    let _ = fs::remove_file(&rotated);
    let _ = fs::rename(path, rotated);
}

fn state_label(state: &ServiceState) -> (&'static str, Option<String>) {
    match state {
        ServiceState::Stopped => ("stopped", None),
        ServiceState::Starting => ("starting", None),
        ServiceState::Running => ("running", None),
        ServiceState::Failed(err) => ("failed", Some(err.clone())),
    }
}

fn service_entries(snapshot: &StackSnapshot, cfg: &AppConfig) -> Vec<ServiceEntry> {
    fn entry(id: &str, state: &ServiceState) -> ServiceEntry {
        let (label, detail) = state_label(state);
        ServiceEntry {
            id: id.to_string(),
            state: label.to_string(),
            detail,
        }
    }

    let oauth = if matches!(cfg.oauth_mode, crate::config::OAuthMode::Disabled) {
        ServiceEntry::new("oauth", "disabled")
    } else {
        entry("oauth", &snapshot.oauth_proxy)
    };

    vec![
        entry("supergateway", &snapshot.supergateway),
        oauth,
        entry("tunnel", &snapshot.tunnel),
    ]
}

fn build_state(
    started_at: u64,
    target: &str,
    snapshot: &StackSnapshot,
    cfg: &AppConfig,
) -> StackState {
    StackState {
        schema_version: STATE_SCHEMA_VERSION,
        supervisor_pid: std::process::id(),
        supervisor_exe: std::env::current_exe()
            .map(|p| p.display().to_string())
            .unwrap_or_default(),
        started_at,
        updated_at: now_unix(),
        target: target.to_string(),
        log_path: stack_log_path().display().to_string(),
        services: service_entries(snapshot, cfg),
        tunnel_url: snapshot.tunnel_url.clone(),
        endpoints: snapshot.endpoints.clone(),
    }
}

/// Supervisor entry point. Returns only when the stack has been stopped.
pub fn run(cli: &Cli) -> Result<u8, CliError> {
    let cfg = cli.load_config()?;
    ensure_dirs().map_err(CliError::failure)?;

    let log_path = stack_log_path();
    let mut log = LogFile::open(&log_path).map_err(CliError::failure)?;
    let started_at = now_unix();
    log.line(&format!(
        "===== span supervise started {} (pid {}, version {}) =====",
        local_datetime(),
        std::process::id(),
        env!("CARGO_PKG_VERSION")
    ));

    let _lock = match SupervisorLock::acquire().map_err(CliError::failure)? {
        Some(lock) => lock,
        None => {
            log.line("another supervisor already owns this stack; exiting");
            return Err(CliError::failure(
                "another span supervisor is already running (state/stack.lock is held)",
            ));
        }
    };

    // Any request left from a previous run must not stop this one.
    let _ = fs::remove_file(stop_request_path());
    clear_state();
    install_signal_handlers();

    let scan = detect_environment(&cfg.target);
    let target = scan.recommended.clone();
    log.line(&format!("target: {}", target.label()));

    let runner = OsCommandRunner;
    let preflight = run_preflight(&cfg, &target, &runner);
    for item in &preflight.items {
        log.line(&format!(
            "preflight [{}] {}: {}",
            match item.status {
                crate::platform::CheckStatus::Ok => "ok",
                crate::platform::CheckStatus::Warning => "warn",
                crate::platform::CheckStatus::Error => "error",
            },
            item.name,
            item.detail
        ));
        if let Some(remediation) = &item.remediation {
            log.line(&format!("preflight hint: {remediation}"));
        }
    }
    if preflight.has_errors() {
        log.line(
            "startup aborted: preflight checks reported errors; run `span doctor` for details",
        );
        return Err(CliError::failure(format!(
            "preflight checks failed; see {}",
            log_path.display()
        )));
    }

    let controller = StackController::new(Arc::new(|| {}))
        .map_err(|err| CliError::failure(format!("initialize supervisor: {err}")))?;

    if let Err(err) = controller.start_all(&cfg, &target, &preflight) {
        log.line(&format!("startup failed: {err}"));
        controller.stop_all();
        return Err(CliError::failure(format!(
            "failed to start the stack: {err} (see {})",
            log_path.display()
        )));
    }

    let state = build_state(started_at, &target.label(), &controller.snapshot(), &cfg);
    state.write().map_err(CliError::failure)?;
    log.line(&format!(
        "supervisor ready: state written to {}",
        crate::state::stack_state_path().display()
    ));

    let mut last_seq: u64 = 0;
    let mut last_state = state.clone();
    let stopping_reason: &'static str = loop {
        if SHUTDOWN.load(Ordering::SeqCst) {
            break "signal";
        }
        if stop_requested() {
            break "stop request";
        }

        let snapshot = controller.snapshot();

        // `log_seq` is monotonic, so entries are appended exactly once even
        // after the in-memory ring buffer stops growing at MAX_LOGS.
        let first_seq = snapshot.log_seq.saturating_sub(snapshot.logs.len() as u64) + 1;
        for (index, entry) in snapshot.logs.iter().enumerate() {
            let seq = first_seq + index as u64;
            if seq <= last_seq {
                continue;
            }
            log.line(&format!(
                "{} [{}] {} {}",
                local_datetime(),
                entry.service.label(),
                match entry.level {
                    crate::supervisor::LogLevel::Info => "INFO",
                    crate::supervisor::LogLevel::Warn => "WARN",
                    crate::supervisor::LogLevel::Error => "ERROR",
                },
                entry.line
            ));
        }
        last_seq = last_seq.max(snapshot.log_seq);

        let next = build_state(started_at, &target.label(), &snapshot, &cfg);
        if next.services != last_state.services
            || next.tunnel_url != last_state.tunnel_url
            || next.endpoints != last_state.endpoints
        {
            next.write().map_err(CliError::failure)?;
            last_state = next;
        }

        thread::sleep(Duration::from_millis(250));
    };

    log.line(&format!("stopping ({stopping_reason})"));
    controller.stop_all();
    drop(controller);
    clear_state();
    log.line(&format!(
        "===== span supervise stopped {} =====",
        local_datetime()
    ));
    Ok(EXIT_OK)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_labels_map_from_service_state() {
        assert_eq!(state_label(&ServiceState::Running).0, "running");
        assert_eq!(state_label(&ServiceState::Stopped).0, "stopped");
        let failed = state_label(&ServiceState::Failed("boom".into()));
        assert_eq!(failed.0, "failed");
        assert_eq!(failed.1.as_deref(), Some("boom"));
    }

    #[test]
    fn log_rotation_moves_oversized_file() {
        let dir = std::env::temp_dir().join(format!("span-log-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("stack.log");
        // Sparse file above the limit without writing 8 MiB of data.
        let file = File::create(&path).unwrap();
        file.set_len(MAX_LOG_BYTES + 1).unwrap();
        drop(file);
        rotate_if_large(&path);
        assert!(!path.exists());
        assert!(dir.join("stack.log.1").exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
