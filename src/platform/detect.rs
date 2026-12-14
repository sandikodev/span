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
    Wsl {
        distro: String,
        mirrored_networking: bool,
    },
}

impl ResolvedTarget {
    pub fn label(&self) -> String {
        match self {
            Self::WindowsNative => "Windows (Native)".to_string(),
            Self::UnixNative => unix_native_label(),
            Self::Wsl {
                distro,
                mirrored_networking,
            } => {
                let net = if *mirrored_networking {
                    "mirrored"
                } else {
                    "NAT"
                };
                format!("WSL: {distro} ({net})")
            }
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
    target: &ResolvedTarget,
    item: &str,
    is_url: bool,
) -> Result<(), String> {
    let trimmed = item.trim();
    if trimmed.is_empty() {
        return Err("Nothing to open.".to_string());
    }

    if cfg!(target_os = "windows") {
        let arg = if !is_url
            && let ResolvedTarget::Wsl { distro, .. } = target
            && trimmed.starts_with('/')
        {
            format!(r"\\wsl.localhost\{distro}{}", trimmed.replace('/', r"\"))
        } else {
            trimmed.to_string()
        };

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

pub fn parse_wsl_list_utf16(bytes: &[u8]) -> Vec<String> {
    if bytes.is_empty() {
        return Vec::new();
    }
    let text = if bytes.len() >= 2
        && bytes.len().is_multiple_of(2)
        && (bytes.starts_with(&[0xFF, 0xFE]) || bytes.contains(&0))
    {
        let start = if bytes.starts_with(&[0xFF, 0xFE]) {
            2
        } else {
            0
        };
        let (chunks, _) = bytes[start..].as_chunks::<2>();
        let units: Vec<u16> = chunks.iter().map(|c| u16::from_le_bytes(*c)).collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    };

    text.lines()
        .map(|l| l.trim().trim_start_matches('\u{feff}').trim())
        .filter(|l| !l.is_empty())
        .map(ToString::to_string)
        .collect()
}

pub fn parse_wslconfig_mirrored(ini: &str) -> bool {
    let mut in_wsl2 = false;
    for raw_line in ini.lines() {
        let line = raw_line.split(['#', ';']).next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_wsl2 = line[1..line.len() - 1].trim().eq_ignore_ascii_case("wsl2");
            continue;
        }
        if in_wsl2
            && let Some((k, v)) = line.split_once('=')
            && k.trim().eq_ignore_ascii_case("networkingMode")
        {
            return v.trim().eq_ignore_ascii_case("mirrored");
        }
    }
    false
}

pub fn detect_wsl_distros() -> Vec<String> {
    if !cfg!(target_os = "windows") {
        return Vec::new();
    }
    let mut cmd = Command::new("wsl.exe");
    cmd.args(["-l", "-q"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    match cmd.output() {
        Ok(out) if out.status.success() => parse_wsl_list_utf16(&out.stdout),
        _ => Vec::new(),
    }
}

pub fn is_wsl_mirrored_on_windows() -> bool {
    if !cfg!(target_os = "windows") {
        return false;
    }
    let Some(home) = env::var_os("USERPROFILE") else {
        return false;
    };
    let path = Path::new(&home).join(".wslconfig");
    fs::read_to_string(path)
        .map(|raw| parse_wslconfig_mirrored(&raw))
        .unwrap_or(false)
}

pub fn pick_auto_target<F>(targets: &[ResolvedTarget], has_supergateway: F) -> ResolvedTarget
where
    F: Fn(&ResolvedTarget) -> bool,
{
    if let Some(wsl) = targets
        .iter()
        .find(|t| matches!(t, ResolvedTarget::Wsl { .. }) && has_supergateway(t))
    {
        return wsl.clone();
    }
    if let Some(native) = targets.iter().find(|t| {
        matches!(
            t,
            ResolvedTarget::WindowsNative | ResolvedTarget::UnixNative
        ) && has_supergateway(t)
    }) {
        return native.clone();
    }
    targets
        .iter()
        .find(|t| matches!(t, ResolvedTarget::Wsl { .. }))
        .cloned()
        .unwrap_or_else(|| targets[0].clone())
}

pub fn detect_environment(pref: &TargetPreference) -> EnvironmentScan {
    if !cfg!(target_os = "windows") {
        return EnvironmentScan {
            available_targets: vec![ResolvedTarget::UnixNative],
            recommended: ResolvedTarget::UnixNative,
        };
    }

    let mut targets = Vec::new();
    let distros = detect_wsl_distros();
    let mirrored = is_wsl_mirrored_on_windows();
    for distro in &distros {
        targets.push(ResolvedTarget::Wsl {
            distro: distro.clone(),
            mirrored_networking: mirrored,
        });
    }
    targets.push(ResolvedTarget::WindowsNative);

    let recommended = match pref {
        TargetPreference::Native => ResolvedTarget::WindowsNative,
        TargetPreference::Wsl(Some(name)) => targets
            .iter()
            .find(|t| matches!(t, ResolvedTarget::Wsl { distro, .. } if distro == name))
            .cloned()
            .unwrap_or_else(|| targets[0].clone()),
        TargetPreference::Wsl(None) => targets
            .iter()
            .find(|t| matches!(t, ResolvedTarget::Wsl { .. }))
            .cloned()
            .unwrap_or(ResolvedTarget::WindowsNative),
        TargetPreference::Auto => {
            pick_auto_target(&targets, |t| has_binary_in_target(t, "supergateway"))
        }
    };

    EnvironmentScan {
        available_targets: targets,
        recommended,
    }
}

pub fn wsl_shell_path_prefix() -> &'static str {
    "export PATH=\"$HOME/.local/bin:$HOME/.bun/bin:$HOME/.cargo/bin:$HOME/.local/share/fnm/aliases/default/bin:$HOME/.nvm/versions/node/$(ls -1 $HOME/.nvm/versions/node 2>/dev/null | sort -V | tail -n1)/bin:/usr/local/bin:$PATH\""
}

/// Resolve a binary on the selected target and return the path it resolves to.
///
/// Uses the same PATH prefix as the supervisor's shell invocations so detection
/// matches what Span will actually launch (`~/.bun/bin`, `~/.local/bin`, nvm,
/// fnm, Homebrew, and the inherited `PATH`).
/// Resolve a program name against explicit PATH dirs, honoring
/// Windows PATHEXT-style extensions (.exe/.cmd/.bat). This matters
/// for npm shims: `supergateway` on Windows is a `supergateway.cmd`
/// file, and CreateProcess will not execute the extensionless JS
/// entry directly — while `where.exe` happily reports it found.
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
            let node = {
                let p = resolve_program_on_path("node");
                // A parentless bare fallback is not a usable hit:
                // probing it could execute a cwd-planted ./node.
                let usable = p.is_absolute()
                    && p.is_file()
                    && crate::platform::runtime::node_major_of(&p).is_some_and(|major| major >= 20);
                if usable {
                    p
                } else if let Some(c) = crate::platform::runtime::managed_candidate("node") {
                    c
                } else {
                    p
                }
            };
            let mut cmd = Command::new(node);
            cmd.arg(entry);
            return cmd;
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
    let script = format!("{}; command -v {quoted_bin}", wsl_shell_path_prefix());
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
        ResolvedTarget::Wsl { distro, .. } => {
            let mut cmd = Command::new("wsl.exe");
            cmd.args(["-d", distro, "--", "bash", "-lc", &script]);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000);
            }
            cmd.output()
        }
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

pub fn windows_path_to_wsl(path: &Path) -> String {
    let s = path.to_string_lossy();
    let bytes = s.as_bytes();
    if bytes.len() >= 3 && bytes[1] == b':' && (bytes[2] == b'\\' || bytes[2] == b'/') {
        let drive = (bytes[0] as char).to_ascii_lowercase();
        let rest = s[3..].replace('\\', "/");
        return format!("/mnt/{drive}/{rest}");
    }
    if let Some(stripped) = s
        .strip_prefix(r"\\wsl.localhost\")
        .or_else(|| s.strip_prefix(r"\\wsl$\"))
        && let Some((_distro, rest)) = stripped.split_once('\\')
    {
        return format!("/{}", rest.replace('\\', "/"));
    }
    s.replace('\\', "/")
}

pub fn check_loopback_port_free(port: u16) -> bool {
    TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], port))).is_ok()
}

pub fn check_tcp_reachable(port: u16, timeout: Duration) -> bool {
    TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), timeout).is_ok()
}

pub fn parse_upstream_urls(raw_servers_json: &str) -> Vec<(String, u16)> {
    let cleaned = crate::config::strip_jsonc_comments_and_trailing_commas(raw_servers_json);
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
    fn test_parse_wsl_list_utf16_handles_bom_nulls_and_blank_lines() {
        let mut raw = vec![0xFFu8, 0xFE];
        for unit in "Ubuntu\r\n\r\nUbuntu-24.04\r\n".encode_utf16() {
            raw.extend_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(
            parse_wsl_list_utf16(&raw),
            vec!["Ubuntu".to_string(), "Ubuntu-24.04".to_string()]
        );
    }

    #[test]
    fn test_parse_wslconfig_mirrored() {
        let mirrored = "[wsl2]\nmemory=4GB\nnetworkingMode=mirrored\n";
        assert!(parse_wslconfig_mirrored(mirrored));
        let nat = "[wsl2]\nnetworkingMode=nat\n";
        assert!(!parse_wslconfig_mirrored(nat));
        assert!(!parse_wslconfig_mirrored(
            "[experimental]\nnetworkingMode=mirrored\n"
        ));
    }

    #[test]
    fn test_windows_path_to_wsl() {
        assert_eq!(
            windows_path_to_wsl(Path::new(r"C:\Users\demo\servers.json")),
            "/mnt/c/Users/demo/servers.json"
        );
        assert_eq!(
            windows_path_to_wsl(Path::new(r"\\wsl.localhost\Ubuntu\home\demo\servers.json")),
            "/home/demo/servers.json"
        );
    }

    #[test]
    fn test_auto_target_skips_utility_distro_without_supergateway() {
        let targets = vec![
            ResolvedTarget::Wsl {
                distro: "docker-desktop".into(),
                mirrored_networking: true,
            },
            ResolvedTarget::Wsl {
                distro: "Ubuntu".into(),
                mirrored_networking: true,
            },
            ResolvedTarget::WindowsNative,
        ];
        let picked = pick_auto_target(
            &targets,
            |t| matches!(t, ResolvedTarget::Wsl { distro, .. } if distro == "Ubuntu"),
        );
        assert_eq!(
            picked,
            ResolvedTarget::Wsl {
                distro: "Ubuntu".into(),
                mirrored_networking: true
            }
        );
    }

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
