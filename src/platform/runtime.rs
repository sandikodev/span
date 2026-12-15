//! Runtime detection: locate the external components Span
//! supervises (a JS runtime, supergateway, cloudflared).
//!
//! Resolution order respects the user's existing environment first
//! (system PATH), then Span-bundled runtimes shipped beside the
//! executable in release archives (`runtimes/`, version-pinned at
//! packaging time — see README "Bundled runtimes"), then legacy
//! Span-managed dirs from earlier versions. Span never downloads
//! components at runtime anymore; `span setup` is report-only.

use crate::config::default_app_dir;
pub use crate::platform::detect::node_entry_for_shim;
use crate::platform::detect::{ResolvedTarget, resolve_binary_in_target, resolve_in_dirs};
use crate::platform::preflight::node_major;
use serde::Serialize;
use std::path::{Path, PathBuf};

// Packaging pins: runtimes.json (repo root) is the packaging
// source of truth; these consts mirror it for detector display.
pub const NODE_VERSION: &str = "22.21.0";
pub const CLOUDFLARED_VERSION: &str = "2026.12.0";
pub const SUPERGATEWAY_VERSION: &str = "4.4.0";
/// SRI integrity (sha512, base64) of supergateway-4.4.0.tgz from the
/// npm registry, pinned in source so a compromised registry response
/// cannot silently substitute a different tarball.
pub const SUPERGATEWAY_TARBALL_SHA512_B64: &str =
    "KTCBdUq8W4EHA2Ll8L96XtngpaLqdc1V70BH11dkUD4EcT63hlv/NBjSSyxshH8QxC03vpSufT8rCTSNV3B9uQ==";

/// Root for Span-managed component installs:
/// `<data_local>/span/runtimes` (fallback: config dir `runtimes/`).
pub fn managed_root() -> PathBuf {
    dirs::data_local_dir()
        .map(|d| d.join("span").join("runtimes"))
        .unwrap_or_else(|| default_app_dir().join("runtimes"))
}

pub fn managed_bin_dir() -> PathBuf {
    managed_root().join("bin")
}

/// Bundled runtimes shipped beside the executable in portable/bundled
/// release archives (`<exe-dir>/runtimes/`). Highest precedence:
/// a bundled archive is self-contained and version-pinned by build.
/// Bundled-layout candidates for a given executable directory:
/// portable archives put `runtimes/` beside the exe, while the
/// Windows MSI installs `bin/span.exe` with `runtimes/` one level
/// up (`Program Files\Span\runtimes\`). Both are probed.
fn bundled_candidates(exe_dir: &Path) -> Vec<PathBuf> {
    vec![
        exe_dir.join("runtimes"),
        exe_dir.join("..").join("runtimes"),
    ]
}

/// Existing bundled runtime roots beside this executable (see
/// `bundled_candidates`). Empty when no bundled layout is present.
pub fn bundled_roots() -> Vec<PathBuf> {
    let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.to_path_buf()))
    else {
        return Vec::new();
    };
    bundled_candidates(&exe_dir)
        .into_iter()
        .filter(|p| p.is_dir())
        .collect()
}

/// Primary bundled root (first existing, else the portable-archive
/// location). Prefer `bundled_roots()` for detection.
pub fn bundled_root() -> PathBuf {
    if let Some(first) = bundled_roots().into_iter().next() {
        return first;
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join("runtimes")))
        .unwrap_or_else(|| managed_root().join("bundled"))
}

pub fn supergateway_prefix() -> PathBuf {
    managed_root().join("supergateway")
}

fn node_archive_stem(os: &str, arch: &str) -> Option<String> {
    let plat = match (os, arch) {
        ("linux", "x86_64") => "linux-x64",
        ("linux", "aarch64") => "linux-arm64",
        ("macos", "x86_64") => "darwin-x64",
        ("macos", "aarch64") => "darwin-arm64",
        ("windows", "x86_64") => "win-x64",
        ("windows", "aarch64") => "win-arm64",
        _ => return None,
    };
    Some(format!("node-v{NODE_VERSION}-{plat}"))
}

/// Directory of the extracted managed Node distribution.
pub fn node_install_dir() -> PathBuf {
    let stem = node_archive_stem(std::env::consts::OS, std::env::consts::ARCH)
        .unwrap_or_else(|| format!("node-v{NODE_VERSION}"));
    managed_root().join(stem)
}

pub fn node_bin_dir() -> PathBuf {
    if cfg!(windows) {
        node_install_dir()
    } else {
        node_install_dir().join("bin")
    }
}

fn supergateway_bin_dir_under(root: &Path) -> PathBuf {
    if cfg!(windows) {
        root.to_path_buf()
    } else {
        root.join("bin")
    }
}

fn node_bin_dir_under(root: &Path) -> PathBuf {
    let stem = node_archive_stem(std::env::consts::OS, std::env::consts::ARCH)
        .unwrap_or_else(|| format!("node-v{NODE_VERSION}"));
    let install = root.join(stem);
    if cfg!(windows) {
        install
    } else {
        install.join("bin")
    }
}

/// Directories to prepend so that only components missing from the
/// system PATH resolve to bundled/managed copies. Existing system
/// installs are never shadowed (respect-user-installs): a component
/// already found keeps winning. Order per component: bundled
/// (portable archive) before managed (span setup download). Dirs are
/// returned regardless of current existence so a later in-process
/// install becomes resolvable without mutating PATH again.
fn prepend_dirs_for(
    found_cloudflared: bool,
    found_supergateway: bool,
    found_node: bool,
) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut roots: Vec<PathBuf> = bundled_roots();
    roots.push(managed_root());
    for root in &roots {
        if !found_cloudflared {
            dirs.push(root.join("bin"));
        }
        if !found_supergateway {
            dirs.push(supergateway_bin_dir_under(&root.join("supergateway")));
        }
        if !found_node {
            dirs.push(node_bin_dir_under(root));
        }
    }
    dirs
}

/// All candidate prepend dirs (bundled + managed), regardless of
/// what is already on PATH. Kept for diagnostics/tests.
pub fn path_prepend_dirs() -> Vec<PathBuf> {
    prepend_dirs_for(false, false, false)
}

/// Prepend managed/bundled dirs for components missing from PATH.
/// Called only at process entry (cli::run / gui::run) before worker
/// threads spawn — that is what makes the env mutation sound.
pub fn ensure_managed_path() {
    let target = current_target();
    let found_cloudflared = resolve_binary_in_target(&target, "cloudflared").is_some();
    let found_supergateway = resolve_binary_in_target(&target, "supergateway").is_some();
    // Version-aware: only Node >= 20 counts as found; an older Node
    // does not satisfy the floor, so managed/bundled dirs prepend.
    let found_node = system_node_major().is_some_and(|major| major >= 20);
    let prepend = prepend_dirs_for(found_cloudflared, found_supergateway, found_node);
    if prepend.is_empty() {
        return;
    }
    let existing = std::env::var_os("PATH").unwrap_or_default();
    let mut parts: Vec<PathBuf> = prepend;
    parts.extend(std::env::split_paths(&existing));
    if let Ok(joined) = std::env::join_paths(parts) {
        // SAFETY: called only at process entry (cli::run / gui::run)
        // before any worker threads are spawned, so no other thread
        // can be reading the environment concurrently.
        unsafe { std::env::set_var("PATH", joined) };
    }
}

pub fn classify_source(
    path: &Path,
    managed_root: &Path,
    bundled_roots: &[PathBuf],
    home: &Path,
) -> &'static str {
    if bundled_roots.iter().any(|root| path.starts_with(root)) {
        "bundled"
    } else if path.starts_with(managed_root) {
        "managed"
    } else if path.starts_with(home.join(".local").join("bin")) {
        "user-local"
    } else {
        "system"
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ComponentStatus {
    pub name: String,
    pub found: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub source: String,
}

fn current_target() -> ResolvedTarget {
    if cfg!(windows) {
        ResolvedTarget::WindowsNative
    } else {
        ResolvedTarget::UnixNative
    }
}

/// Major version of a Node binary at `program`, probed live.
pub fn node_major_of(program: &Path) -> Option<u64> {
    let version = probe_version(program)?;
    node_major(&version)
}

fn system_node_major() -> Option<u64> {
    let path = resolve_binary_in_target(&current_target(), "node")?;
    let version = probe_version(Path::new(&path))?;
    node_major(&version)
}

fn probe_version(program: &Path) -> Option<String> {
    let out = crate::platform::detect::command_for_program(program)
        .arg("--version")
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let first = text.lines().next()?.trim();
    if first.is_empty() {
        None
    } else {
        Some(first.to_string())
    }
}

fn status_for(name: &str, resolved: Option<String>) -> ComponentStatus {
    match resolved {
        Some(path_str) => {
            let path = PathBuf::from(&path_str);
            let home = dirs::home_dir().unwrap_or_default();
            ComponentStatus {
                name: name.to_string(),
                found: true,
                version: probe_version(&path),
                source: classify_source(&path, &managed_root(), &bundled_roots(), &home)
                    .to_string(),
                path: Some(path_str),
            }
        }
        None => ComponentStatus {
            name: name.to_string(),
            found: false,
            path: None,
            version: None,
            source: "missing".to_string(),
        },
    }
}

pub(crate) fn managed_candidate(name: &str) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    for root in bundled_roots() {
        match name {
            "cloudflared" => dirs.push(root.join("bin")),
            "supergateway" => {
                dirs.push(supergateway_bin_dir_under(&root.join("supergateway")));
                dirs.push(root.clone());
            }
            "node" => dirs.push(node_bin_dir_under(&root)),
            _ => {}
        }
    }
    match name {
        "cloudflared" => dirs.push(managed_bin_dir()),
        "supergateway" => {
            dirs.push(supergateway_bin_dir_under(&supergateway_prefix()));
            dirs.push(supergateway_prefix());
        }
        "node" => dirs.push(node_bin_dir()),
        _ => {}
    }
    let found = resolve_in_dirs(name, &dirs);
    // Only accept hits INSIDE the supplied dirs: resolve_in_dirs
    // falls back to the bare name when nothing matches, and a bare
    // file in cwd must never be mistaken for a managed candidate.
    let inside = found
        .parent()
        .is_some_and(|parent| dirs.iter().any(|d| parent == d));
    if inside && found.is_file() {
        Some(found)
    } else {
        None
    }
}

fn resolve_or_managed(target: &ResolvedTarget, name: &str) -> Option<String> {
    resolve_binary_in_target(target, name)
        .or_else(|| managed_candidate(name).map(|p| p.to_string_lossy().into_owned()))
}

/// Detect all required components for the OS Span runs on. Managed /
/// bundled installs are found even when this process's PATH was not
/// prepended (e.g. detection from a GUI worker thread right after an
/// install completed), via explicit candidate paths.
pub fn detect_components() -> Vec<ComponentStatus> {
    let target = current_target();
    let js = resolve_or_managed(&target, "bun").or_else(|| resolve_or_managed(&target, "node"));
    vec![
        status_for("node-or-bun", js),
        status_for("supergateway", resolve_or_managed(&target, "supergateway")),
        status_for("cloudflared", resolve_or_managed(&target, "cloudflared")),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn pinned_versions_match_runtimes_json() {
        let text = include_str!("../../runtimes.json");
        let v: serde_json::Value = serde_json::from_str(text).unwrap();
        assert_eq!(v["node_version"], NODE_VERSION);
        assert_eq!(v["supergateway_version"], SUPERGATEWAY_VERSION);
        assert_eq!(
            v["supergateway_tarball_sha512_b64"],
            SUPERGATEWAY_TARBALL_SHA512_B64
        );
        assert_eq!(v["cloudflared_version"], CLOUDFLARED_VERSION);
        for key in [
            "cloudflared_linux_amd64_sha256",
            "cloudflared_windows_amd64_sha256",
        ] {
            let h = v[key].as_str().expect("sha256 pin present");
            assert_eq!(h.len(), 64, "{key} must be a sha256 hex digest");
            assert!(h.chars().all(|c| c.is_ascii_hexdigit()), "{key}: {h}");
        }
    }

    #[test]
    fn prepend_dirs_only_for_missing_components() {
        // Everything found on the system: no managed/bundled dirs are
        // prepended, so existing installs are never shadowed.
        assert!(prepend_dirs_for(true, true, true).is_empty());

        // Only cloudflared missing: exactly its managed bin dir.
        let dirs = prepend_dirs_for(false, true, true);
        assert_eq!(dirs.len(), 1);
        assert!(dirs[0].ends_with("bin"), "got: {}", dirs[0].display());

        // Node missing also pulls in the node bin dir for supergateway.
        let dirs = prepend_dirs_for(true, false, false);
        assert!(
            dirs.iter()
                .any(|d| d.to_string_lossy().contains("node-v22.21.0")),
            "node dir must be prepended when node is missing: {dirs:?}"
        );
    }

    #[test]
    fn node_entry_for_shim_finds_js_entry_in_npm_layouts() {
        let dir = std::env::temp_dir().join(format!("span-shim-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        // Windows npm layout: <prefix>/supergateway.cmd +
        // <prefix>/node_modules/supergateway/dist/index.js
        let entry = dir
            .join("node_modules")
            .join("supergateway")
            .join("dist")
            .join("index.js");
        fs::create_dir_all(entry.parent().unwrap()).unwrap();
        fs::write(&entry, "// entry\n").unwrap();
        let shim = dir.join("supergateway.cmd");
        fs::write(&shim, "@echo off\r\n").unwrap();
        assert_eq!(node_entry_for_shim(&shim), Some(entry.clone()));

        // Unix prefix layout: <prefix>/bin/supergateway +
        // <prefix>/lib/node_modules/supergateway/dist/index.js
        let bin = dir.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let unix_shim = bin.join("supergateway");
        fs::write(&unix_shim, "#!/usr/bin/env node\n").unwrap();
        let unix_entry = dir
            .join("lib")
            .join("node_modules")
            .join("supergateway")
            .join("dist")
            .join("index.js");
        fs::create_dir_all(unix_entry.parent().unwrap()).unwrap();
        fs::write(&unix_entry, "// entry\n").unwrap();
        assert_eq!(node_entry_for_shim(&unix_shim), Some(unix_entry));

        assert_eq!(
            node_entry_for_shim(Path::new("/nonexistent/supergateway.cmd")),
            None
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bundled_candidates_cover_portable_and_msi_layouts() {
        let candidates = bundled_candidates(Path::new("/opt/span/bin"));
        assert!(candidates.contains(&PathBuf::from("/opt/span/bin/runtimes")));
        assert!(candidates.contains(&PathBuf::from("/opt/span/bin/../runtimes")));
    }

    #[cfg(unix)]
    #[test]
    fn classify_source_by_path() {
        let managed = Path::new("/data/span/runtimes");
        let bundled = vec![Path::new("/opt/span/runtimes").to_path_buf()];
        let home = Path::new("/home/user");
        assert_eq!(
            classify_source(
                Path::new("/opt/span/runtimes/bin/cloudflared"),
                managed,
                &bundled,
                home
            ),
            "bundled"
        );
        // MSI layout: exe in bin/, runtimes one level up.
        let msi_roots = vec![PathBuf::from("/opt/span/bin/../runtimes")];
        assert_eq!(
            classify_source(
                Path::new("/opt/span/bin/../runtimes/bin/cloudflared"),
                managed,
                &msi_roots,
                home
            ),
            "bundled"
        );
        assert_eq!(
            classify_source(
                Path::new("/data/span/runtimes/bin/cloudflared"),
                managed,
                &bundled,
                home
            ),
            "managed"
        );
        assert_eq!(
            classify_source(
                Path::new("/home/user/.local/bin/supergateway"),
                managed,
                &bundled,
                home
            ),
            "user-local"
        );
        assert_eq!(
            classify_source(
                Path::new("/usr/local/bin/supergateway"),
                managed,
                &bundled,
                home
            ),
            "system"
        );
    }
}
