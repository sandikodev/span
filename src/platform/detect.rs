use crate::config::TargetPreference;
use std::env;
use std::fs;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedTarget {
    WindowsNative,
    UnixNative,
}

impl ResolvedTarget {
    pub fn label(&self) -> String {
        match self {
            Self::WindowsNative => "Windows (Native)".to_string(),
            Self::UnixNative => unix_native_label(),
        }
    }
}

pub fn detect_wsl_distro_from_runtime(
    env_distro: Option<&str>,
    has_interop: bool,
    proc_version: &str,
) -> Option<String> {
    if let Some(name) = env_distro.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(name.to_string());
    }
    let lower = proc_version.to_ascii_lowercase();
    if has_interop || lower.contains("microsoft") || lower.contains("wsl") {
        return Some("WSL".to_string());
    }
    None
}

pub fn detect_running_in_wsl_distro() -> Option<String> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let env_distro = env::var("WSL_DISTRO_NAME").ok();
    let has_interop = Path::new("/proc/sys/fs/binfmt_misc/WSLInterop").exists();
    let proc_version = fs::read_to_string("/proc/version").unwrap_or_default();
    detect_wsl_distro_from_runtime(env_distro.as_deref(), has_interop, &proc_version)
}

fn unix_native_label() -> String {
    if cfg!(target_os = "macos") {
        return "macOS (Native)".to_string();
    }
    match detect_running_in_wsl_distro() {
        Some(distro) if distro == "WSL" => "Linux (WSL)".to_string(),
        Some(distro) => format!("Linux (WSL · {distro})"),
        None => "Linux (Native)".to_string(),
    }
}

pub fn open_external_target(
    _target: &ResolvedTarget,
    item: &str,
    is_url: bool,
) -> Result<(), String> {
    let trimmed = item.trim();
    if trimmed.is_empty() {
        return Err("Nothing to open.".to_string());
    }

    if cfg!(target_os = "windows") {
        let arg = trimmed.to_string();

        let mut cmd = if is_url {
            let mut c = Command::new("rundll32.exe");
            c.args(["url.dll,FileProtocolHandler", &arg]);
            c
        } else {
            let mut c = Command::new("explorer.exe");
            c.arg(&arg);
            c
        };
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        cmd.spawn()
            .map(|_| ())
            .map_err(|e| format!("Failed to open {arg}: {e}"))
    } else if cfg!(target_os = "macos") {
        Command::new("open")
            .arg(trimmed)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Failed to open {trimmed}: {e}"))
    } else if is_url && detect_running_in_wsl_distro().is_some() {
        let try_bins: &[(&str, &[&str])] = &[
            ("wslview", &[trimmed]),
            ("rundll32.exe", &["url.dll,FileProtocolHandler", trimmed]),
            ("xdg-open", &[trimmed]),
        ];
        let mut last_err = String::new();
        for (prog, args) in try_bins {
            match Command::new(prog).args(*args).spawn() {
                Ok(_) => return Ok(()),
                Err(e) => last_err = format!("{prog}: {e}"),
            }
        }
        Err(format!("Failed to open {trimmed}: {last_err}"))
    } else {
        Command::new("xdg-open")
            .arg(trimmed)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Failed to open {trimmed}: {e}"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvironmentScan {
    pub available_targets: Vec<ResolvedTarget>,
    pub recommended: ResolvedTarget,
}

pub fn detect_environment(_pref: &TargetPreference) -> EnvironmentScan {
    // Native-only since the simplify pass: Span runs as a native
    // binary on the host OS (a Linux binary inside WSL still counts
    // as UnixNative). Legacy `target = wsl` preferences deserialize
    // but are ignored here.
    let recommended = if cfg!(target_os = "windows") {
        ResolvedTarget::WindowsNative
    } else {
        ResolvedTarget::UnixNative
    };
    EnvironmentScan {
        available_targets: vec![recommended.clone()],
        recommended,
    }
}

/// PATH prefix prepended to login-shell invocations so detection
/// matches what a user's interactive shell would find (`~/.bun/bin`,
/// nvm/fnm installs, Homebrew, ...).
pub const SHELL_PATH_PREFIX: &str = "export PATH=\"$HOME/.local/bin:$HOME/.bun/bin:$HOME/.cargo/bin:$HOME/.local/share/fnm/aliases/default/bin:$HOME/.nvm/versions/node/$(ls -1 $HOME/.nvm/versions/node 2>/dev/null | sort -V | tail -n1)/bin:/usr/local/bin:$PATH\"";

pub fn resolve_in_dirs(program: &str, dirs: &[PathBuf]) -> PathBuf {
    let as_is = PathBuf::from(program);
    if program.contains('/') || program.contains('\\') {
        return as_is;
    }
    // Windows: .exe/.cmd/.bat BEFORE the bare name — npm shims ship
    // both an extensionless JS entry (not CreateProcess-able) and a
    // .cmd wrapper; the wrapper must win.
    let exts: &[&str] = if cfg!(windows) {
        &[".exe", ".cmd", ".bat", ""]
    } else {
        &[""]
    };
    for dir in dirs {
        for ext in exts {
            let candidate = dir.join(format!("{program}{ext}"));
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    as_is
}

/// Resolve a program name against the inherited PATH (see
/// `resolve_in_dirs`). Unknown names fall back to the bare program
/// so the OS error path stays the familiar "not found".
pub fn resolve_program_on_path(program: &str) -> PathBuf {
    let dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|v| std::env::split_paths(&v).collect())
        .unwrap_or_default();
    resolve_in_dirs(program, &dirs)
}

/// Build a Command for a resolved program path. Windows cannot
/// CreateProcess a `.cmd`/`.bat` shim directly (npm installs
/// `supergateway` that way), so those are wrapped in `cmd /C`.
/// Locate the JS entry point behind an npm shim:
/// `<prefix>/supergateway.cmd` -> `<prefix>/node_modules/supergateway/dist/index.js`
/// (Windows) or `<prefix>/bin/supergateway` ->
/// `<prefix>/lib/node_modules/supergateway/dist/index.js` (Unix).
/// Spawning `node <entry>` directly bypasses cmd.exe reparsing of
/// arguments entirely (BatBadBut-class quoting bugs).
pub fn node_entry_for_shim(shim: &Path) -> Option<PathBuf> {
    let stem = shim.file_stem()?.to_str()?.to_string();
    let parent = shim.parent()?;
    let mut candidates = vec![
        parent
            .join("node_modules")
            .join(&stem)
            .join("dist")
            .join("index.js"),
    ];
    if let Some(gp) = parent.parent() {
        candidates.push(
            gp.join("lib")
                .join("node_modules")
                .join(&stem)
                .join("dist")
                .join("index.js"),
        );
        candidates.push(
            gp.join("node_modules")
                .join(&stem)
                .join("dist")
                .join("index.js"),
        );
    }
    candidates.into_iter().find(|c| c.is_file())
}

pub fn command_for_program(program: &Path) -> Command {
    let is_batch = program
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
        .unwrap_or(false);
    if cfg!(windows) && is_batch {
        if let Some(entry) = node_entry_for_shim(program) {
            let p = resolve_program_on_path("node");
            // A parentless bare fallback is not a usable hit:
            // probing it could execute a cwd-planted ./node.
            let usable = p.is_absolute()
                && p.is_file()
                && crate::platform::runtime::node_major_of(&p).is_some_and(|major| major >= 20);
            let node = if usable {
                Some(p)
            } else {
                crate::platform::runtime::managed_candidate("node")
            };
            if let Some(node) = node {
                let mut cmd = Command::new(node);
                cmd.arg(entry);
                return cmd;
            }
            // No usable absolute Node: fall through to the cmd shim
            // path below instead of spawning a bare `node` name.
        }
        let mut cmd = Command::new("cmd");
        cmd.arg("/C");
        cmd.arg(program);
        cmd
    } else {
        Command::new(program)
    }
}

pub fn resolve_binary_in_target(target: &ResolvedTarget, bin: &str) -> Option<String> {
    let quoted_bin = crate::platform::preflight::shell_quote(bin);
    let script = format!("{SHELL_PATH_PREFIX}; command -v {quoted_bin}");
    let output = match target {
        ResolvedTarget::WindowsNative => {
            let mut cmd = Command::new("where.exe");
            cmd.arg(bin);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000);
            }
            cmd.output()
        }
        ResolvedTarget::UnixNative => Command::new("bash").args(["-lc", &script]).output(),
    };

    let output = output.ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(ToString::to_string)
}

pub fn has_binary_in_target(target: &ResolvedTarget, bin: &str) -> bool {
    resolve_binary_in_target(target, bin).is_some()
}

pub fn check_loopback_port_free(port: u16) -> bool {
    TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], port))).is_ok()
}

pub fn check_tcp_reachable(port: u16, timeout: Duration) -> bool {
    TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), timeout).is_ok()
}

pub fn parse_upstream_urls(raw_servers_json: &str) -> Vec<(String, u16)> {
    let cleaned = crate::servers::strip_jsonc_comments_and_trailing_commas(raw_servers_json);
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&cleaned) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    collect_urls(&val, &mut out);
    out
}

fn collect_urls(val: &serde_json::Value, out: &mut Vec<(String, u16)>) {
    match val {
        serde_json::Value::Object(map) => {
            if let Some(url) = map.get("url").and_then(serde_json::Value::as_str)
                && let Some(port) = extract_local_port(url)
            {
                out.push((url.to_string(), port));
            }
            for v in map.values() {
                collect_urls(v, out);
            }
        }
        serde_json::Value::Array(arr) => {
            for v in arr {
                collect_urls(v, out);
            }
        }
        _ => {}
    }
}

fn extract_local_port(url: &str) -> Option<u16> {
    let rest = url
        .strip_prefix("http://127.0.0.1:")
        .or_else(|| url.strip_prefix("http://localhost:"))?;
    let port_str = rest.split(['/', '?', '#']).next()?;
    port_str.parse::<u16>().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_resolve_in_dirs_ignores_cwd_bare_file() {
        // A bare-name file sitting in the process cwd must never win
        // over an explicit PATH dir hit (planted-binary regression).
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_file(&self.0);
            }
        }
        let cwd_file = Path::new("span-probe-binary-xyz");
        fs::write(cwd_file, "planted").unwrap();
        let _cwd_guard = Cleanup(cwd_file.to_path_buf());
        let dir =
            std::env::temp_dir().join(format!("span-resolve-cwd-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let real = dir.join("span-probe-binary-xyz");
        fs::write(&real, "real").unwrap();
        let found = resolve_in_dirs("span-probe-binary-xyz", std::slice::from_ref(&dir));
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(found, real, "dirs hit must beat cwd bare file");
    }

    #[test]
    fn test_resolve_in_dirs_prefers_cmd_shim_on_windows_layout() {
        let dir = std::env::temp_dir().join(format!("span-resolve-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("supergateway.cmd"), "@echo off\r\n").unwrap();
        fs::write(dir.join("supergateway"), "#!/usr/bin/env node\n").unwrap();
        let found = resolve_in_dirs("supergateway", std::slice::from_ref(&dir));
        // On Windows the .cmd shim must win; elsewhere the bare
        // extensionless entry is the executable.
        if cfg!(windows) {
            assert!(
                found.ends_with("supergateway.cmd"),
                "got: {}",
                found.display()
            );
        } else {
            assert!(found.ends_with("supergateway"), "got: {}", found.display());
        }
        assert_eq!(
            resolve_in_dirs("definitely-missing-binary-xyz", std::slice::from_ref(&dir)),
            PathBuf::from("definitely-missing-binary-xyz")
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_detect_wsl_distro_from_runtime() {
        assert_eq!(
            detect_wsl_distro_from_runtime(Some("Ubuntu-24.04"), false, ""),
            Some("Ubuntu-24.04".to_string())
        );
        assert_eq!(
            detect_wsl_distro_from_runtime(None, true, "Linux version 6.6.0"),
            Some("WSL".to_string())
        );
        assert_eq!(
            detect_wsl_distro_from_runtime(None, false, "Linux 6.18.58-microsoft-standard-WSL2"),
            Some("WSL".to_string())
        );
        assert_eq!(
            detect_wsl_distro_from_runtime(None, false, "Linux 6.8.0-generic"),
            None
        );
    }
}
