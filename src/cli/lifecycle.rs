//! Stack lifecycle commands: `start`, `stop`, `restart`, `logs`.
//!
//! `start` detaches a `span supervise` child (its own session on Unix, no
//! console window on Windows) and waits until it publishes state. All
//! parent/child coordination happens through `state/` files, never through
//! signals, so the same code path works on both platforms and from scripts.

use super::{Cli, CliError, EXIT_OK};
use crate::output::{self, Mode};
use crate::state::{
    Presence, ServiceEntry, StackState, clear_state, ensure_dirs, inspect, pid_alive, request_stop,
    stack_log_path,
};
use serde::Serialize;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const START_TIMEOUT_DEFAULT: u64 = 90;
const STOP_TIMEOUT: Duration = Duration::from_secs(30);

fn start_timeout() -> Duration {
    let secs = std::env::var("SPAN_START_TIMEOUT")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|secs| *secs > 0)
        .map(|secs| secs.min(3600))
        .unwrap_or(START_TIMEOUT_DEFAULT);
    Duration::from_secs(secs)
}

#[derive(Serialize)]
struct StartReport<'a> {
    supervisor_pid: u32,
    target: &'a str,
    services: &'a [ServiceEntry],
    tunnel_url: Option<&'a str>,
    log_path: &'a str,
}

pub fn start(cli: &Cli, foreground: bool) -> Result<u8, CliError> {
    if foreground {
        return super::supervise::run(cli);
    }

    let (presence, existing) = inspect().map_err(CliError::failure)?;
    match presence {
        Presence::Running => {
            let pid = existing.map(|state| state.supervisor_pid).unwrap_or(0);
            return Err(CliError::failure(format!(
                "span supervisor is already running (pid {pid}); use `span status` or `span stop`"
            )));
        }
        Presence::Stale => {
            // Never leave a dead supervisor's file in the way of a fresh start.
            clear_state();
        }
        Presence::Absent => {}
    }

    ensure_dirs().map_err(CliError::failure)?;
    let log_path = stack_log_path();
    let stdout = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .map_err(|e| CliError::failure(format!("open {}: {e}", log_path.display())))?;
    let stderr = stdout
        .try_clone()
        .map_err(|e| CliError::failure(format!("open {}: {e}", log_path.display())))?;

    let exe = std::env::current_exe()
        .map_err(|e| CliError::failure(format!("locate current executable: {e}")))?;
    let mut command = Command::new(&exe);
    command.arg("supervise");
    if let Some(config) = &cli.config {
        command.arg("--config").arg(config);
    }
    if let Some(servers) = &cli.servers {
        command.arg("--servers").arg(servers);
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(stderr));

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            command.pre_exec(|| {
                // Own session: `span stop --force` can kill the whole tree and
                // the supervisor survives terminal hang-ups.
                libc::setsid();
                Ok(())
            });
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(DETACHED_PROCESS | CREATE_NO_WINDOW);
    }

    let mut child = command
        .spawn()
        .map_err(|e| CliError::failure(format!("spawn supervisor: {e}")))?;
    let pid = child.id();

    let deadline = Instant::now() + start_timeout();
    let mut failure: Option<String> = None;
    let state = loop {
        match StackState::read() {
            Ok(Some(state)) if state.supervisor_pid == pid && state.supervisor_alive() => {
                break Some(state);
            }
            Ok(_) => {}
            Err(err) => {
                failure = Some(err);
                break None;
            }
        }
        if let Ok(Some(status)) = child.try_wait() {
            failure = Some(format!(
                "supervisor exited during startup ({})",
                status
                    .code()
                    .map(|code| format!("exit code {code}"))
                    .unwrap_or_else(|| "terminated by signal".to_string())
            ));
            break None;
        }
        if Instant::now() >= deadline {
            failure = Some(format!(
                "supervisor did not become ready within {}s",
                start_timeout().as_secs()
            ));
            break None;
        }
        thread::sleep(Duration::from_millis(150));
    };

    let Some(state) = state else {
        let reason = failure.unwrap_or_else(|| "unknown startup failure".to_string());
        return Err(CliError::failure(format!(
            "{reason}\n--- {} (tail) ---\n{}",
            log_path.display(),
            tail(&log_path, 15)
        )));
    };

    if cli.mode().is_json() {
        output::print_json(
            "start",
            &StartReport {
                supervisor_pid: state.supervisor_pid,
                target: &state.target,
                services: &state.services,
                tunnel_url: state.tunnel_url.as_deref(),
                log_path: &state.log_path,
            },
        );
    } else {
        println!(
            "span: stack started (supervisor pid {}, target {})",
            state.supervisor_pid, state.target
        );
        render_services(&state.services);
        println!("logs: {}  ·  follow with `span logs -f`", state.log_path);
    }
    Ok(EXIT_OK)
}

fn render_services(services: &[ServiceEntry]) {
    let width = services.iter().map(|s| s.id.len()).max().unwrap_or(0);
    for service in services {
        let detail = service
            .detail
            .as_deref()
            .map(|detail| format!(" — {detail}"))
            .unwrap_or_default();
        println!(
            "  {:<width$}  {}{detail}",
            service.id,
            service.state,
            width = width
        );
    }
}

/// Stop a running supervisor. Returns whether anything was stopped.
fn stop_running(force: bool, mode: Mode) -> Result<bool, CliError> {
    let (presence, state) = inspect().map_err(CliError::failure)?;
    match presence {
        Presence::Absent => Ok(false),
        Presence::Stale => {
            let pid = state.as_ref().map(|s| s.supervisor_pid).unwrap_or(0);
            clear_state();
            if !mode.is_json() {
                eprintln!("span: removed stale state (supervisor pid {pid} is no longer running)");
            }
            Ok(true)
        }
        Presence::Running => {
            let pid = state
                .as_ref()
                .map(|s| s.supervisor_pid)
                .ok_or_else(|| CliError::failure("running supervisor has no pid in state"))?;
            request_stop().map_err(CliError::failure)?;

            let deadline = Instant::now() + STOP_TIMEOUT;
            while Instant::now() < deadline {
                let state_gone = matches!(StackState::read(), Ok(None));
                if state_gone && !pid_alive(pid) {
                    break;
                }
                thread::sleep(Duration::from_millis(150));
            }

            if pid_alive(pid) {
                if !force {
                    return Err(CliError::failure(format!(
                        "supervisor pid {pid} did not stop within {}s; retry with `span stop --force`",
                        STOP_TIMEOUT.as_secs()
                    )));
                }
                kill_tree(pid);
                thread::sleep(Duration::from_millis(300));
            }
            clear_state();
            Ok(true)
        }
    }
}

pub fn stop(cli: &Cli, force: bool) -> Result<u8, CliError> {
    let stopped = stop_running(force, cli.mode())?;
    if !stopped {
        return Err(CliError::failure("no span supervisor is running"));
    }
    if cli.mode().is_json() {
        output::print_json("stop", &serde_json::json!({ "stopped": true }));
    } else {
        println!("span: stack stopped");
    }
    Ok(EXIT_OK)
}

pub fn restart(cli: &Cli, force: bool) -> Result<u8, CliError> {
    let stopped = stop_running(force, Mode::Human)?;
    if stopped && !cli.mode().is_json() {
        println!("span: stopped the previous supervisor");
    }
    start(cli, false)
}

pub fn logs(cli: &Cli, lines: usize, follow: bool) -> Result<u8, CliError> {
    let path = stack_log_path();
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(CliError::failure(format!(
                "no logs yet ({} does not exist); start the stack with `span start`",
                path.display()
            )));
        }
        Err(err) => {
            return Err(CliError::failure(format!("read {}: {err}", path.display())));
        }
    };

    let all: Vec<&str> = text.lines().collect();
    let start_at = all.len().saturating_sub(lines);
    for line in &all[start_at..] {
        emit(cli.mode(), line);
    }

    if !follow {
        return Ok(EXIT_OK);
    }

    // Follow the active file. Rotation (`stack.log.1`) is not followed.
    let mut offset = text.len() as u64;
    let mut pending = String::new();
    loop {
        thread::sleep(Duration::from_millis(250));
        let len = match fs::metadata(&path) {
            Ok(metadata) => metadata.len(),
            Err(_) => continue,
        };
        if len < offset {
            // The supervisor rotated the file; start over from the beginning.
            offset = 0;
            pending.clear();
        }
        if len == offset {
            continue;
        }
        let mut file = match File::open(&path) {
            Ok(file) => file,
            Err(_) => continue,
        };
        if file.seek(SeekFrom::Start(offset)).is_err() {
            continue;
        }
        let mut chunk = Vec::new();
        match file.read_to_end(&mut chunk) {
            Ok(read) => offset += read as u64,
            Err(_) => continue,
        }
        pending.push_str(&String::from_utf8_lossy(&chunk));
        while let Some(index) = pending.find('\n') {
            let line: String = pending.drain(..=index).collect();
            emit(cli.mode(), line.trim_end_matches(['\n', '\r']));
        }
    }
}

fn emit(mode: Mode, line: &str) {
    if mode.is_json() {
        output::print_json_line("logs", &serde_json::json!({ "line": line }));
    } else {
        println!("{line}");
    }
}

/// Last `lines` lines of a file, for startup failure messages.
fn tail(path: &Path, lines: usize) -> String {
    match fs::read_to_string(path) {
        Ok(text) => {
            let all: Vec<&str> = text.lines().collect();
            let start = all.len().saturating_sub(lines);
            all[start..].join("\n")
        }
        Err(err) => format!("(cannot read log: {err})"),
    }
}

fn kill_tree(pid: u32) {
    #[cfg(unix)]
    {
        unsafe {
            // Negative PID targets the whole process group (the supervisor is a
            // session leader, see `start`).
            libc::kill(-(pid as i32), libc::SIGKILL);
            libc::kill(pid as i32, libc::SIGKILL);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new("taskkill.exe")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(0x0800_0000)
            .output();
    }
}

/// Remove leftover state without touching a live supervisor.
pub fn cleanup_stale() -> Result<bool, CliError> {
    match inspect().map_err(CliError::failure)? {
        (Presence::Stale, _) => {
            clear_state();
            Ok(true)
        }
        _ => Ok(false),
    }
}

/// `span tunnel login`: browser sign-in for named tunnels.
pub fn tunnel_login(cli: &Cli) -> Result<u8, CliError> {
    // Resolve like every other spawn: absolute PATH hit or bundled /
    // managed candidate, never a bare name (Windows cwd search).
    let resolved = crate::platform::detect::resolve_program_on_path("cloudflared");
    let prog = if resolved.is_absolute() && resolved.is_file() {
        resolved
    } else if let Some(c) = crate::platform::runtime::managed_candidate("cloudflared") {
        c
    } else {
        return Err(CliError::failure(
            "cloudflared not found in PATH or bundled runtimes (install it manually or use a bundled release archive)",
        ));
    };
    let status = crate::platform::detect::command_for_program(&prog)
        .args(["tunnel", "login"])
        .status()
        .map_err(|e| CliError::failure(format!("run cloudflared tunnel login: {e}")))?;
    if cli.mode().is_json() {
        output::print_json(
            "tunnel",
            &serde_json::json!({ "action": "login", "success": status.success() }),
        );
    }
    if status.success() {
        Ok(EXIT_OK)
    } else {
        Err(CliError::failure(format!(
            "cloudflared tunnel login exited with status {status}"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tail_returns_requested_lines() {
        let path = std::env::temp_dir().join(format!("span-tail-{}.log", std::process::id()));
        fs::write(&path, "a\nb\nc\nd\n").unwrap();
        assert_eq!(tail(&path, 2), "c\nd");
        assert_eq!(tail(&path, 99), "a\nb\nc\nd");
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn tail_handles_missing_file() {
        let path = std::env::temp_dir().join("span-tail-missing.log");
        let _ = fs::remove_file(&path);
        assert!(tail(&path, 3).contains("cannot read log"));
    }
}
