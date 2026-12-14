//! Supergateway service: spawned natively (`supergateway --config
//! ... --host 127.0.0.1 --port <n>` plus user extra args). Span
//! does not wrap it in any proxy.

use super::stack::{ServiceId, ServiceState, StackController, append_log};
use crate::config::AppConfig;
use crate::platform::ResolvedTarget;
use crate::platform::detect::check_tcp_reachable;
use crate::platform::preflight::TargetEnv;
use crate::supervisor::process::{CommandSpec, ManagedProcess};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

/// Span pins --config/--host/--port itself; user extra args must
/// not silently override the loopback binding.
fn validate_extra_args(args: &[String]) -> Result<(), String> {
    for a in args {
        let key = a.split('=').next().unwrap_or(a.as_str());
        if matches!(key, "--host" | "--port" | "--config") {
            return Err(format!(
                "supergateway_extra_args must not override {key}: Span pins --config/--host/--port itself"
            ));
        }
    }
    Ok(())
}

impl StackController {
    pub(super) fn start_supergateway(
        &self,
        cfg: &AppConfig,
        target: &ResolvedTarget,
    ) -> Result<(), String> {
        validate_extra_args(&cfg.supergateway_extra_args)?;
        self.stop_service(ServiceId::Supergateway);
        let target_env = TargetEnv::from(target);
        let cfg_arg = cfg.config_path.to_string_lossy().into_owned();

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
                true,
                "Warning: no supergateway API key configured (--apiKey/--apiKeyFile); anyone who can reach the tunnel URL can use your MCP servers.".into(),
            );
        }
        (self.wake)();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::validate_extra_args;

    #[test]
    fn extra_args_cannot_override_pinned_flags() {
        for bad in [
            "--host",
            "--host=0.0.0.0",
            "--port",
            "--port=9000",
            "--config",
            "--config=/tmp/x",
        ] {
            assert!(
                validate_extra_args(&[bad.to_string()]).is_err(),
                "{bad} must be rejected"
            );
        }
        for ok in ["--apiKeyFile", "/tmp/keys", "--cors", "--apiKey=secret"] {
            assert!(
                validate_extra_args(&[ok.to_string()]).is_ok(),
                "{ok} must be allowed"
            );
        }
    }
}
