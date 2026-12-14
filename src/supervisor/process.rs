use crate::platform::SHELL_PATH_PREFIX;
use crate::platform::preflight::{TargetEnv, shell_join};
use std::io::{BufRead, BufReader};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
#[cfg(unix)]
use std::time::Instant;

#[derive(Debug, Clone)]
pub struct CommandSpec {
    pub target: TargetEnv,
    pub program: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

#[cfg(windows)]
struct WinJob(isize);

#[cfg(windows)]
impl WinJob {
    fn assign_child(child: &Child) -> Option<Self> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        };
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return None;
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok_set = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&raw const info).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            let ok_assign = AssignProcessToJobObject(job, child.as_raw_handle() as _);
            if ok_set == 0 || ok_assign == 0 {
                CloseHandle(job);
                return None;
            }
            Some(Self(job as isize))
        }
    }
}

#[cfg(windows)]
impl Drop for WinJob {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::CloseHandle;
        unsafe {
            CloseHandle(self.0 as _);
        }
    }
}

pub struct ManagedProcess {
    #[cfg(windows)]
    win_job: Option<WinJob>,
    stdin: Option<ChildStdin>,
    child: Arc<Mutex<Option<Child>>>,
    exited: Arc<AtomicBool>,
    exit_summary: Arc<Mutex<Option<String>>>,
}

impl ManagedProcess {
    pub fn spawn<F, E>(spec: CommandSpec, on_line: F, on_exit: E) -> Result<Self, String>
    where
        F: Fn(bool, String) + Send + Sync + 'static,
        E: Fn(Option<i32>) + Send + Sync + 'static,
    {
        let mut cmd = match &spec.target {
            TargetEnv::WindowsNative => {
                let resolved = crate::platform::detect::resolve_program_on_path(&spec.program);
                // Fail loud instead of delegating to Windows' cwd-
                // inclusive CreateProcess search when the program is
                // not actually on PATH (or in a managed dir).
                if !resolved.is_absolute() {
                    return Err(format!(
                        "program not found in PATH: {} (install it manually or use a bundled release archive)",
                        spec.program
                    ));
                }
                let mut c = crate::platform::detect::command_for_program(&resolved);
                c.args(&spec.args);
                for (k, v) in &spec.env {
                    c.env(k, v);
                }
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    c.creation_flags(0x0800_0000);
                }
                c
            }
            TargetEnv::UnixNative => {
                let arg_refs: Vec<&str> = spec.args.iter().map(String::as_str).collect();
                let quoted = shell_join(&spec.program, &arg_refs);
                let script = format!("{SHELL_PATH_PREFIX}; exec {quoted}");
                let mut c = Command::new("bash");
                c.args(["-lc", &script]);
                for (k, v) in &spec.env {
                    c.env(k, v);
                }
                #[cfg(unix)]
                {
                    use std::os::unix::process::CommandExt;
                    unsafe {
                        c.pre_exec(|| {
                            libc::setsid();
                            Ok(())
                        });
                    }
                }
                c
            }
        };

        // Keep stdin open: `supergateway` listens for stdin EOF/close to shut down.
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Failed to spawn {}: {e}", spec.program))?;

        #[cfg(windows)]
        let win_job = WinJob::assign_child(&child);

        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let child_arc = Arc::new(Mutex::new(Some(child)));
        let exited = Arc::new(AtomicBool::new(false));
        let exit_summary = Arc::new(Mutex::new(None));
        let cb = Arc::new(on_line);

        if let Some(out) = stdout {
            let cb_out = Arc::clone(&cb);
            thread::spawn(move || {
                let reader = BufReader::new(out);
                for line in reader.lines().map_while(Result::ok) {
                    cb_out(false, line);
                }
            });
        }

        if let Some(err) = stderr {
            let cb_err = Arc::clone(&cb);
            thread::spawn(move || {
                let reader = BufReader::new(err);
                for line in reader.lines().map_while(Result::ok) {
                    cb_err(true, line);
                }
            });
        }

        {
            let child_watch = Arc::clone(&child_arc);
            let exited_watch = Arc::clone(&exited);
            let summary_watch = Arc::clone(&exit_summary);
            thread::spawn(move || {
                loop {
                    thread::sleep(Duration::from_millis(120));
                    let mut guard = child_watch.lock().unwrap();
                    let Some(ch) = guard.as_mut() else {
                        break;
                    };
                    match ch.try_wait() {
                        Ok(Some(status)) => {
                            let code = status.code();
                            *summary_watch.lock().unwrap() = Some(format!("exited ({status})"));
                            exited_watch.store(true, Ordering::Release);
                            *guard = None;
                            drop(guard);
                            on_exit(code);
                            break;
                        }
                        Ok(None) => {}
                        Err(_) => {
                            exited_watch.store(true, Ordering::Release);
                            *guard = None;
                            drop(guard);
                            on_exit(None);
                            break;
                        }
                    }
                }
            });
        }

        Ok(Self {
            #[cfg(windows)]
            win_job,
            stdin,
            child: child_arc,
            exited,
            exit_summary,
        })
    }

    pub fn is_exited(&self) -> bool {
        self.exited.load(Ordering::Acquire)
    }

    pub fn exit_summary(&self) -> Option<String> {
        self.exit_summary.lock().unwrap().clone()
    }

    pub fn stop(&mut self) {
        // Closing stdin first gives `supergateway` an immediate clean shutdown signal.
        drop(self.stdin.take());

        let pid_opt = {
            let guard = self.child.lock().unwrap();
            guard.as_ref().map(Child::id)
        };

        if let Some(pid) = pid_opt {
            #[cfg(unix)]
            {
                unsafe {
                    libc::kill(-(pid as i32), libc::SIGTERM);
                }
                let deadline = Instant::now() + Duration::from_millis(800);
                while Instant::now() < deadline && !self.is_exited() {
                    thread::sleep(Duration::from_millis(25));
                }
                if !self.is_exited() {
                    unsafe {
                        libc::kill(-(pid as i32), libc::SIGKILL);
                    }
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

        #[cfg(windows)]
        {
            self.win_job.take();
        }

        let mut guard = self.child.lock().unwrap();
        if let Some(mut ch) = guard.take() {
            let _ = ch.kill();
            let _ = ch.wait();
        }
        self.exited.store(true, Ordering::Release);
    }
}

impl Drop for ManagedProcess {
    fn drop(&mut self) {
        if !self.is_exited() {
            self.stop();
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn test_unix_process_group_cleanup_no_orphan() {
        let marker = format!("sg-tray-orphan-test-{}", std::process::id());
        let pid_file = std::env::temp_dir().join(&marker);
        let cmd = format!("sleep 60 & echo $! > {}; wait", pid_file.display());
        let spec = CommandSpec {
            target: TargetEnv::UnixNative,
            program: "sh".into(),
            args: vec!["-c".into(), cmd],
            env: vec![],
        };
        let mut proc = ManagedProcess::spawn(spec, |_, _| {}, |_| {}).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut child_pid: Option<i32> = None;
        while Instant::now() < deadline {
            if let Ok(txt) = std::fs::read_to_string(&pid_file)
                && let Ok(p) = txt.trim().parse::<i32>()
            {
                child_pid = Some(p);
                break;
            }
            thread::sleep(Duration::from_millis(30));
        }
        let cpid = child_pid.expect("child pid should be recorded");
        proc.stop();
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline && crate::state::pid_alive(cpid as u32) {
            thread::sleep(Duration::from_millis(25));
        }
        let alive = crate::state::pid_alive(cpid as u32);
        let _ = std::fs::remove_file(&pid_file);
        assert!(!alive, "descendant sleep process {cpid} survived stop()");
    }

    #[cfg(unix)]
    #[test]
    fn test_managed_process_keeps_stdin_open_until_stop() {
        let spec = CommandSpec {
            target: TargetEnv::UnixNative,
            program: "sh".into(),
            args: vec!["-c".into(), "cat >/dev/null".into()],
            env: vec![],
        };
        let mut proc = ManagedProcess::spawn(spec, |_, _| {}, |_| {}).unwrap();
        thread::sleep(Duration::from_millis(250));
        assert!(
            !proc.is_exited(),
            "process waiting on stdin should stay alive while ManagedProcess owns stdin"
        );
        proc.stop();
        assert!(proc.is_exited());
    }
}
