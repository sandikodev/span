use crate::platform::preflight::{TargetEnv, shell_join};
use crate::platform::wsl_shell_path_prefix;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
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

pub struct ManagedProcess {
    target: TargetEnv,
    wsl_pid_file: Option<String>,
    child: Arc<Mutex<Option<Child>>>,
    exited: Arc<AtomicBool>,
    exit_summary: Arc<Mutex<Option<String>>>,
}

impl ManagedProcess {
    pub fn spawn<F, E>(
        spec: CommandSpec,
        on_line: F,
        on_exit: E,
    ) -> Result<Self, String>
    where
        F: Fn(bool, String) + Send + Sync + 'static,
        E: Fn(Option<i32>) + Send + Sync + 'static,
    {
        let mut wsl_pid_file = None;
        let mut cmd = match &spec.target {
            TargetEnv::WindowsNative => {
                let mut c = Command::new(&spec.program);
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
                let script = format!("{}; exec {quoted}", wsl_shell_path_prefix());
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
            TargetEnv::Wsl(distro) => {
                let tag = format!(
                    "/tmp/sg-tray-{}-{}.pid",
                    std::process::id(),
                    rand::random::<u32>()
                );
                wsl_pid_file = Some(tag.clone());
                let arg_refs: Vec<&str> = spec.args.iter().map(String::as_str).collect();
                let quoted = shell_join(&spec.program, &arg_refs);
                let mut exports = String::new();
                for (k, v) in &spec.env {
                    exports.push_str(&format!(
                        "export {}={}; ",
                        k,
                        crate::platform::preflight::shell_quote(v)
                    ));
                }
                let script = format!(
                    "{}; {exports}echo $$ > {tag}; exec {quoted}",
                    wsl_shell_path_prefix()
                );
                let mut c = Command::new("wsl.exe");
                c.args(["-d", distro, "--", "bash", "-lc", &script]);
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    c.creation_flags(0x0800_0000);
                }
                c
            }
        };

        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Failed to spawn {}: {e}", spec.program))?;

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
                            *summary_watch.lock().unwrap() =
                                Some(format!("exited ({status})"));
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
            target: spec.target,
            wsl_pid_file,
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
        if let (TargetEnv::Wsl(distro), Some(pid_file)) = (&self.target, &self.wsl_pid_file) {
            let script = format!(
                "if [ -f {pid_file} ]; then p=$(cat {pid_file}); kill -TERM -$p -$p 2>/dev/null || true; pkill -TERM -P $p 2>/dev/null || true; kill -TERM $p 2>/dev/null || true; sleep 0.3; pkill -KILL -P $p 2>/dev/null || true; kill -KILL $p 2>/dev/null || true; rm -f {pid_file}; fi"
            );
            let mut c = Command::new("wsl.exe");
            c.args(["-d", distro, "--", "bash", "-lc", &script]);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                c.creation_flags(0x0800_0000);
            }
            let _ = c.output();
        }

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

#[cfg(test)]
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
        thread::sleep(Duration::from_millis(100));
        let alive = unsafe { libc::kill(cpid, 0) } == 0;
        let _ = std::fs::remove_file(&pid_file);
        assert!(!alive, "descendant sleep process {cpid} survived stop()");
    }
}
