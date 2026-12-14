//! Runtime state shared between the background supervisor and the CLI.
//!
//! A supervisor process owns the stack and publishes its state to
//! `state/stack.json` atomically (write temp file, then rename). The CLI reads
//! that file for `span status`, and stops the supervisor by dropping a
//! `state/stop.request` file that the supervisor polls. This works the same on
//! Unix and Windows, where no portable "graceful terminate" signal exists.
//!
//! A `state/stack.lock` file is held with an OS file lock for the supervisor's
//! lifetime, so two supervisors can never own the same stack, and a stale lock
//! disappears automatically when its process dies.

use crate::config::{logs_dir, state_dir};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

pub const STATE_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceEntry {
    /// `supergateway`, `oauth`, or `tunnel`.
    pub id: String,
    /// `stopped`, `starting`, `running`, or `failed`.
    pub state: String,
    /// Failure reason or extra context, when available.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl ServiceEntry {
    pub fn new(id: impl Into<String>, state: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            state: state.into(),
            detail: None,
        }
    }

    pub fn failed(id: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            state: "failed".to_string(),
            detail: Some(detail.into()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StackState {
    pub schema_version: u32,
    pub supervisor_pid: u32,
    pub supervisor_exe: String,
    pub started_at: u64,
    pub updated_at: u64,
    pub target: String,
    pub log_path: String,
    pub services: Vec<ServiceEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tunnel_url: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub endpoints: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence {
    /// No state file at all.
    Absent,
    /// A live supervisor owns the stack.
    Running,
    /// A state file exists but its supervisor process is gone (crash or kill -9).
    Stale,
}

pub fn stack_state_path() -> PathBuf {
    state_dir().join("stack.json")
}

pub fn stop_request_path() -> PathBuf {
    state_dir().join("stop.request")
}

pub fn lock_path() -> PathBuf {
    state_dir().join("stack.lock")
}

pub fn stack_log_path() -> PathBuf {
    logs_dir().join("stack.log")
}

/// Create the state and log directories with owner-only permissions on Unix.
pub fn ensure_dirs() -> Result<(), String> {
    for dir in [state_dir(), logs_dir()] {
        fs::create_dir_all(&dir).map_err(|e| format!("mkdir {}: {e}", dir.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
        }
    }
    Ok(())
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

impl StackState {
    pub fn write(&self) -> Result<(), String> {
        self.write_to(&stack_state_path())
    }

    pub fn write_to(&self, path: &std::path::Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
        }
        let encoded =
            serde_json::to_vec_pretty(self).map_err(|e| format!("serialize state: {e}"))?;
        let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
        {
            let mut file =
                File::create(&tmp).map_err(|e| format!("create {}: {e}", tmp.display()))?;
            file.write_all(&encoded)
                .map_err(|e| format!("write {}: {e}", tmp.display()))?;
            file.write_all(b"\n")
                .map_err(|e| format!("write {}: {e}", tmp.display()))?;
            file.sync_all()
                .map_err(|e| format!("sync {}: {e}", tmp.display()))?;
        }
        fs::rename(&tmp, path).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("rename {} -> {}: {e}", tmp.display(), path.display())
        })
    }

    pub fn read() -> Result<Option<StackState>, String> {
        Self::read_from(&stack_state_path())
    }

    pub fn read_from(path: &std::path::Path) -> Result<Option<StackState>, String> {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(format!("read {}: {err}", path.display())),
        };
        let state: StackState = serde_json::from_str(&text)
            .map_err(|e| format!("unreadable state in {}: {e}", path.display()))?;
        Ok(Some(state))
    }

    /// Whether the supervisor that wrote this state is still the same process.
    pub fn supervisor_alive(&self) -> bool {
        if !pid_alive(self.supervisor_pid) {
            return false;
        }
        match process_exe(self.supervisor_pid) {
            // The executable path is best-effort (restricted /proc, Windows
            // access rights). Only reject on a definite mismatch.
            Some(exe) => {
                let expected = PathBuf::from(&self.supervisor_exe);
                if expected.as_os_str().is_empty() {
                    true
                } else {
                    same_executable(&exe, &expected)
                }
            }
            None => true,
        }
    }
}

fn same_executable(actual: &std::path::Path, expected: &std::path::Path) -> bool {
    // A running binary replaced on disk shows up in /proc/<pid>/exe
    // with a trailing " (deleted)"; that process is still the same
    // executable for state purposes.
    let actual_str = actual.to_string_lossy();
    let actual_owned;
    let actual = match actual_str.strip_suffix(" (deleted)") {
        Some(stripped) => {
            actual_owned = std::path::PathBuf::from(stripped);
            actual_owned.as_path()
        }
        None => actual,
    };
    if actual == expected {
        return true;
    }
    match (actual.canonicalize(), expected.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        // Filename-only fallback is too weak when the actual path no
        // longer exists (the "(deleted)" case): also require the
        // same parent directory, or any same-named binary anywhere
        // would be accepted as the supervisor identity.
        _ => actual.file_name() == expected.file_name() && actual.parent() == expected.parent(),
    }
}

/// Classify the current state file.
pub fn inspect() -> Result<(Presence, Option<StackState>), String> {
    let Some(state) = StackState::read()? else {
        return Ok((Presence::Absent, None));
    };
    let presence = if state.supervisor_alive() {
        Presence::Running
    } else {
        Presence::Stale
    };
    Ok((presence, Some(state)))
}

/// Remove the state file and any pending stop request.
pub fn clear_state() {
    let _ = fs::remove_file(stack_state_path());
    let _ = fs::remove_file(stop_request_path());
}

/// Ask a running supervisor to shut down gracefully.
pub fn request_stop() -> Result<(), String> {
    ensure_dirs()?;
    let path = stop_request_path();
    fs::write(&path, format!("{}\n", now_unix()))
        .map_err(|e| format!("write {}: {e}", path.display()))
}

pub fn stop_requested() -> bool {
    stop_request_path().exists()
}

/// Exclusive, process-lifetime lock for the supervisor.
///
/// Returns `Ok(None)` when another live supervisor already holds it.
pub struct SupervisorLock {
    file: File,
}

impl SupervisorLock {
    pub fn acquire() -> Result<Option<Self>, String> {
        ensure_dirs()?;
        let path = lock_path();
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&path)
            .map_err(|e| format!("open {}: {e}", path.display()))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self { file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(err)) => Err(format!("lock {}: {err}", path.display())),
        }
    }
}

impl Drop for SupervisorLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

/// Best-effort check that a PID still refers to a live process.
pub fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        let result = unsafe { libc::kill(pid as i32, 0) };
        if result != 0 {
            return std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
        }
        // A zombie still answers `kill(pid, 0)`, but it is not running. This
        // happens when PID 1 does not reap adopted children (common in
        // containers and some service managers), so treat `Z` as dead.
        #[cfg(target_os = "linux")]
        if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat"))
            && let Some((_, tail)) = stat.rsplit_once(')')
            && matches!(tail.trim_start().chars().next(), Some('Z' | 'X' | 'x'))
        {
            return false;
        }
        true
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return false;
            }
            let mut code: u32 = 0;
            let ok = GetExitCodeProcess(handle, &mut code);
            CloseHandle(handle);
            ok != 0 && code == STILL_ACTIVE as u32
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        false
    }
}

/// Resolve the executable behind a PID, when the OS allows it.
pub fn process_exe(pid: u32) -> Option<PathBuf> {
    if pid == 0 {
        return None;
    }
    #[cfg(target_os = "linux")]
    {
        fs::read_link(format!("/proc/{pid}/exe")).ok()
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
        };
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return None;
            }
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len);
            CloseHandle(handle);
            if ok == 0 {
                return None;
            }
            Some(PathBuf::from(String::from_utf16_lossy(
                &buf[..len as usize],
            )))
        }
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        let _ = pid;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(dir: &std::path::Path) -> StackState {
        StackState {
            schema_version: STATE_SCHEMA_VERSION,
            supervisor_pid: std::process::id(),
            supervisor_exe: std::env::current_exe()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            started_at: 1,
            updated_at: 2,
            target: "unix-native".to_string(),
            log_path: dir.join("stack.log").display().to_string(),
            services: vec![ServiceEntry::new("supergateway", "running")],
            tunnel_url: Some("https://example.trycloudflare.com".to_string()),
            endpoints: vec!["https://example.trycloudflare.com/mcp".to_string()],
        }
    }

    #[test]
    fn round_trips_through_atomic_write() {
        let dir = std::env::temp_dir().join(format!("span-state-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("stack.json");
        let state = sample(&dir);
        state.write_to(&path).unwrap();

        let loaded = StackState::read_from(&path).unwrap().unwrap();
        assert_eq!(loaded, state);
        // No temp files left behind.
        let leftovers = fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.path() != path)
            .count();
        assert_eq!(leftovers, 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn same_executable_tolerates_deleted_suffix() {
        use std::path::Path;
        // A supervisor whose binary was replaced on disk shows
        // "/path/span (deleted)" in /proc/<pid>/exe — still running.
        assert!(super::same_executable(
            Path::new("/tmp/span-bin/span (deleted)"),
            Path::new("/tmp/span-bin/span")
        ));
        assert!(super::same_executable(
            Path::new("/tmp/span-bin/span"),
            Path::new("/tmp/span-bin/span")
        ));
        assert!(!super::same_executable(
            Path::new("/tmp/span-bin/other (deleted)"),
            Path::new("/tmp/span-bin/span")
        ));
        // Same filename in a DIFFERENT directory (even with the
        // deleted suffix stripped) is not the same executable.
        assert!(!super::same_executable(
            Path::new("/tmp/other-dir/span (deleted)"),
            Path::new("/tmp/span-bin/span")
        ));
    }

    #[test]
    fn missing_file_is_absent_not_an_error() {
        let path = std::env::temp_dir().join("span-state-does-not-exist.json");
        let _ = fs::remove_file(&path);
        assert!(StackState::read_from(&path).unwrap().is_none());
    }

    #[test]
    fn malformed_state_is_reported_with_path() {
        let dir = std::env::temp_dir().join(format!("span-state-bad-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("stack.json");
        fs::write(&path, "{not json").unwrap();
        let err = StackState::read_from(&path).unwrap_err();
        assert!(err.contains("unreadable state"), "{err}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn dead_pid_marks_state_stale() {
        let dir = std::env::temp_dir().join(format!("span-state-stale-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut state = sample(&dir);
        // PID 0 is never a valid user process.
        state.supervisor_pid = 0;
        assert!(!state.supervisor_alive());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn own_pid_is_alive_and_matches_exe() {
        let dir = std::env::temp_dir().join(format!("span-state-live-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let state = sample(&dir);
        assert!(pid_alive(std::process::id()));
        assert!(state.supervisor_alive());
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn zombie_pid_is_not_alive() {
        // Fork a child that exits immediately without being reaped: it stays a
        // zombie, which still answers `kill(pid, 0)` but must not be reported
        // as a running supervisor.
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0, "fork failed");
        if pid == 0 {
            unsafe { libc::_exit(0) };
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
            let zombie = stat
                .rsplit_once(')')
                .map(|(_, tail)| tail.trim_start().starts_with('Z'))
                .unwrap_or(false);
            if zombie {
                assert!(!pid_alive(pid as u32), "zombie must not count as alive");
                break;
            }
            if std::time::Instant::now() > deadline {
                panic!("child {pid} did not become a zombie: {stat}");
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let mut status = 0;
        unsafe { libc::waitpid(pid, &mut status, 0) };
    }

    #[test]
    fn lock_is_exclusive() {
        // Uses the real state dir; safe because it only locks, never writes.
        ensure_dirs().unwrap();
        let first = SupervisorLock::acquire().unwrap();
        if first.is_none() {
            // A supervisor is running on this machine; can't assert exclusivity.
            return;
        }
        let second = SupervisorLock::acquire().unwrap();
        assert!(
            second.is_none(),
            "second supervisor must not acquire the lock"
        );
        drop(first);
        let third = SupervisorLock::acquire().unwrap();
        assert!(third.is_some(), "lock must be released when dropped");
    }
}
