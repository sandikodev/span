//! DependencyProvider: locate or managed-install the external runtime
//! components Span supervises (a JS runtime, supergateway, cloudflared).
//!
//! Resolution order respects the user's existing environment first
//! (system PATH), then Span-managed installs downloaded on demand
//! (pinned versions, integrity-checked) into the user data dir — no
//! system package manager, no administrator rights. Supergateway's
//! npm global prefix and cloudflared's single binary both land under
//! `managed_root()`; `ensure_managed_path()` prepends those dirs to
//! this process's PATH so detection, preflight, and child spawns all
//! see managed components exactly like system ones.
//!
//! Scope v1: components for the OS Span itself runs on. When the
//! supervisor targets WSL, components must exist inside the distro
//! (install there with the usual npm/bun tooling); the managed
//! download targets the native OS.

use crate::config::default_app_dir;
pub use crate::platform::detect::node_entry_for_shim;
use crate::platform::detect::{ResolvedTarget, resolve_binary_in_target, resolve_in_dirs};
use crate::platform::preflight::node_major;
use base64::Engine as _;
use serde::Serialize;
use sha2::{Digest, Sha256, Sha512};
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::Command;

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
pub fn bundled_root() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join("runtimes")))
        .unwrap_or_else(|| managed_root().join("bundled"))
}

fn bundled_present() -> bool {
    bundled_root().is_dir()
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

pub fn node_artifact(os: &str, arch: &str) -> Option<String> {
    let stem = node_archive_stem(os, arch)?;
    let ext = if os == "windows" {
        "zip"
    } else if os == "linux" {
        "tar.xz"
    } else {
        "tar.gz"
    };
    Some(format!("{stem}.{ext}"))
}

pub fn cloudflared_asset(os: &str, arch: &str) -> Option<String> {
    let asset = match (os, arch) {
        ("linux", "x86_64") => "cloudflared-linux-amd64",
        ("linux", "aarch64") => "cloudflared-linux-arm64",
        ("windows", "x86_64") => "cloudflared-windows-amd64.exe",
        ("windows", "aarch64") => "cloudflared-windows-amd64.exe",
        ("macos", "x86_64") => "cloudflared-darwin-amd64.tgz",
        ("macos", "aarch64") => "cloudflared-darwin-arm64.tgz",
        _ => return None,
    };
    Some(asset.to_string())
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
    let mut roots: Vec<PathBuf> = Vec::new();
    if bundled_present() {
        roots.push(bundled_root());
    }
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

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn sha256_file_hex(path: &Path) -> Result<String, String> {
    let mut file = fs::File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("read {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// Pick the expected SHA-256 for `filename` from a SHASUMS256.txt body.
pub fn parse_shasums_line(text: &str, filename: &str) -> Option<String> {
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        if let (Some(hash), Some(name)) = (parts.next(), parts.next())
            && name == filename
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

/// Classify where a resolved component came from.
pub fn classify_source(
    path: &Path,
    managed_root: &Path,
    bundled_root: &Path,
    home: &Path,
) -> &'static str {
    if path.starts_with(bundled_root) {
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
                source: classify_source(&path, &managed_root(), &bundled_root(), &home).to_string(),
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
    let dirs: Vec<PathBuf> = match name {
        "cloudflared" => vec![bundled_root().join("bin"), managed_bin_dir()],
        "supergateway" => vec![
            supergateway_bin_dir_under(&bundled_root().join("supergateway")),
            supergateway_bin_dir_under(&supergateway_prefix()),
            bundled_root(),
            supergateway_prefix(),
        ],
        "node" => vec![node_bin_dir_under(&bundled_root()), node_bin_dir()],
        _ => Vec::new(),
    };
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

fn run_curl(args: &[&str], what: &str) -> Result<std::process::Output, String> {
    Command::new("curl")
        .args(args)
        .output()
        .map_err(|e| format!("run curl for {what}: {e} (curl is required for managed installs)"))
}

fn download(url: &str, dest: &Path, what: &str) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
    }
    let out = run_curl(&["-fsSL", "-o", &dest.to_string_lossy(), url], what)?;
    if !out.status.success() {
        return Err(format!(
            "download {what} from {url} failed (curl exit {:?})",
            out.status.code()
        ));
    }
    Ok(())
}

fn download_text(url: &str, what: &str) -> Result<String, String> {
    let out = run_curl(&["-fsSL", url], what)?;
    if !out.status.success() {
        return Err(format!(
            "download {what} from {url} failed (curl exit {:?})",
            out.status.code()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn verify_sha256(path: &Path, expected_hex: &str, what: &str) -> Result<(), String> {
    let actual = sha256_file_hex(path)?;
    if actual.eq_ignore_ascii_case(expected_hex) {
        Ok(())
    } else {
        let _ = fs::remove_file(path);
        Err(format!(
            "checksum mismatch for {what}: expected {expected_hex}, got {actual} (file removed)"
        ))
    }
}

fn extract_archive(archive: &Path, dest: &Path) -> Result<(), String> {
    fs::create_dir_all(dest).map_err(|e| format!("mkdir {}: {e}", dest.display()))?;
    let out = Command::new("tar")
        .args([
            "-xf",
            &archive.to_string_lossy(),
            "-C",
            &dest.to_string_lossy(),
        ])
        .output()
        .map_err(|e| format!("run tar: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "extract {} failed: {}",
            archive.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

fn install_cloudflared<F: FnMut(&str)>(progress: &mut F) -> Result<(), String> {
    let asset =
        cloudflared_asset(std::env::consts::OS, std::env::consts::ARCH).ok_or_else(|| {
            format!(
                "no cloudflared asset for {}/{}; install it manually",
                std::env::consts::OS,
                std::env::consts::ARCH
            )
        })?;
    progress(&format!(
        "cloudflared: fetching release metadata {CLOUDFLARED_VERSION}"
    ));
    let api_url = format!(
        "https://api.github.com/repos/cloudflare/cloudflared/releases/tags/{CLOUDFLARED_VERSION}"
    );
    let meta_text = download_text(&api_url, "cloudflared release metadata")?;
    let meta: serde_json::Value = serde_json::from_str(&meta_text)
        .map_err(|e| format!("parse cloudflared release metadata: {e}"))?;
    let entry = meta
        .get("assets")
        .and_then(|a| a.as_array())
        .and_then(|arr| {
            arr.iter()
                .find(|a| a.get("name").and_then(|n| n.as_str()) == Some(asset.as_str()))
        })
        .ok_or_else(|| format!("asset {asset} not found in cloudflared {CLOUDFLARED_VERSION}"))?;
    let expected = entry
        .get("digest")
        .and_then(|d| d.as_str())
        .and_then(|d| d.strip_prefix("sha256:"))
        .ok_or_else(|| {
            format!("asset {asset} carries no sha256 digest; refusing unverified install")
        })?
        .to_string();
    let url = entry
        .get("browser_download_url")
        .and_then(|u| u.as_str())
        .ok_or_else(|| format!("asset {asset} has no download URL"))?
        .to_string();

    let downloads = managed_root().join("downloads");
    let archive = downloads.join(&asset);
    progress(&format!("cloudflared: downloading {asset}"));
    download(&url, &archive, "cloudflared")?;
    verify_sha256(&archive, &expected, &asset)?;

    let bin_name = if cfg!(windows) {
        "cloudflared.exe"
    } else {
        "cloudflared"
    };
    let dest = managed_bin_dir().join(bin_name);
    fs::create_dir_all(managed_bin_dir())
        .map_err(|e| format!("mkdir {}: {e}", managed_bin_dir().display()))?;
    if asset.ends_with(".tgz") {
        let extract_dir = downloads.join(format!("extract-{}", std::process::id()));
        extract_archive(&archive, &extract_dir)?;
        let inner = extract_dir.join("cloudflared");
        fs::copy(&inner, &dest).map_err(|e| format!("install cloudflared binary: {e}"))?;
        let _ = fs::remove_dir_all(&extract_dir);
    } else {
        fs::copy(&archive, &dest).map_err(|e| format!("install cloudflared binary: {e}"))?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dest, fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("chmod cloudflared: {e}"))?;
    }
    let _ = fs::remove_file(&archive);
    progress(&format!("cloudflared: installed to {}", dest.display()));
    Ok(())
}

fn install_node<F: FnMut(&str)>(progress: &mut F) -> Result<(), String> {
    let artifact =
        node_artifact(std::env::consts::OS, std::env::consts::ARCH).ok_or_else(|| {
            format!(
                "no Node.js artifact for {}/{}; install Node.js >= 20 manually",
                std::env::consts::OS,
                std::env::consts::ARCH
            )
        })?;
    let base = format!("https://nodejs.org/dist/v{NODE_VERSION}");
    progress(&format!("node: fetching checksums v{NODE_VERSION}"));
    let shasums = download_text(&format!("{base}/SHASUMS256.txt"), "Node.js checksums")?;
    let expected = parse_shasums_line(&shasums, &artifact)
        .ok_or_else(|| format!("{artifact} not found in Node.js SHASUMS256.txt"))?;
    let archive = managed_root().join("downloads").join(&artifact);
    let node_exe = node_bin_dir().join(if cfg!(windows) { "node.exe" } else { "node" });
    if node_exe.is_file() {
        progress("node: managed Node.js already present, skipping download");
        return Ok(());
    }
    progress(&format!("node: downloading {artifact}"));
    download(&format!("{base}/{artifact}"), &archive, "Node.js")?;
    verify_sha256(&archive, &expected, &artifact)?;
    progress("node: extracting to staging");
    let staging = managed_root().join(format!(".node-extract-{}", std::process::id()));
    let _ = fs::remove_dir_all(&staging);
    extract_archive(&archive, &staging)?;
    let extracted = staging.join(
        node_archive_stem(std::env::consts::OS, std::env::consts::ARCH)
            .unwrap_or_else(|| format!("node-v{NODE_VERSION}")),
    );
    let dest = node_install_dir();
    if dest.exists() {
        fs::remove_dir_all(&dest)
            .map_err(|e| format!("remove partial node dir {}: {e}", dest.display()))?;
    }
    fs::rename(&extracted, &dest).map_err(|e| {
        format!(
            "install extracted node {} -> {}: {e}",
            extracted.display(),
            dest.display()
        )
    })?;
    let _ = fs::remove_dir_all(&staging);
    let _ = fs::remove_file(&archive);
    progress(&format!(
        "node: installed under {}",
        node_install_dir().display()
    ));
    Ok(())
}

fn npm_in_dir(bin_dir: &Path) -> PathBuf {
    if cfg!(windows) {
        bin_dir.join("npm.cmd")
    } else {
        bin_dir.join("npm")
    }
}

fn sha512_b64_file(path: &Path) -> Result<String, String> {
    let mut file = fs::File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    let mut hasher = Sha512::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("read {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(base64::engine::general_purpose::STANDARD.encode(hasher.finalize()))
}

fn collect_tree_packages(dir: &Path, out: &mut Vec<(String, String)>, depth: u32) {
    if depth > 4 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        // Never follow symlinked dirs: a crafted tree with a loop
        // back to an ancestor must not walk forever or read outside
        // the install prefix.
        if entry.file_type().is_ok_and(|ft| ft.is_symlink()) {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            if entry.file_name() == ".bin" {
                continue;
            }
            collect_tree_packages(&path, out, depth + 1);
        } else if entry.file_name() == "package.json"
            && fs::metadata(&path)
                .map(|m| m.len() <= 65536)
                .unwrap_or(false)
            && let Ok(text) = fs::read_to_string(&path)
            && let Ok(value) = serde_json::from_str::<serde_json::Value>(&text)
        {
            let name = value.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let version = value.get("version").and_then(|v| v.as_str()).unwrap_or("");
            if !name.is_empty() {
                out.push((name.to_string(), version.to_string()));
            }
        }
    }
}

/// Record the resolved dependency tree actually installed (names +
/// versions). The supergateway tarball itself is integrity-pinned;
/// its npm-resolved dependencies are recorded here for audit rather
/// than pinned ahead of time.
fn write_tree_manifest(prefix: &Path) -> Result<usize, String> {
    let mut packages: Vec<(String, String)> = Vec::new();
    for root in [
        prefix.join("lib").join("node_modules"),
        prefix.join("node_modules"),
    ] {
        if root.is_dir() {
            collect_tree_packages(&root, &mut packages, 0);
        }
    }
    packages.sort();
    packages.dedup();
    let doc = serde_json::json!({
        "supergateway": SUPERGATEWAY_VERSION,
        "tarball_sha512": SUPERGATEWAY_TARBALL_SHA512_B64,
        "packages": packages
            .iter()
            .map(|(name, version)| serde_json::json!({ "name": name, "version": version }))
            .collect::<Vec<_>>(),
    });
    let manifest = managed_root().join("supergateway-tree.json");
    let tmp = managed_root().join(format!(
        ".supergateway-tree.json.tmp-{}",
        std::process::id()
    ));
    let write_res = (|| -> Result<(), String> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(|e| format!("create tree manifest {}: {e}", tmp.display()))?;
        use std::io::Write as _;
        file.write_all(
            serde_json::to_string_pretty(&doc)
                .unwrap_or_default()
                .as_bytes(),
        )
        .map_err(|e| format!("write tree manifest {}: {e}", tmp.display()))?;
        file.sync_all()
            .map_err(|e| format!("sync tree manifest {}: {e}", tmp.display()))?;
        drop(file);
        fs::rename(&tmp, &manifest)
            .map_err(|e| format!("install tree manifest {}: {e}", manifest.display()))
    })();
    if write_res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    write_res?;
    Ok(packages.len())
}

fn install_supergateway<F: FnMut(&str)>(progress: &mut F) -> Result<(), String> {
    let prefix = supergateway_prefix();
    fs::create_dir_all(&prefix).map_err(|e| format!("mkdir {}: {e}", prefix.display()))?;
    // Resolve npm: managed Node first, then the sibling npm of a
    // system Node that already satisfies the version floor.
    let managed_npm = npm_in_dir(&node_bin_dir());
    let (npm, node_bin_for_path) = if managed_npm.exists() {
        (managed_npm, node_bin_dir())
    } else if let Some(sys_node) = resolve_binary_in_target(&current_target(), "node") {
        let dir = Path::new(&sys_node)
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_default();
        (npm_in_dir(&dir), dir)
    } else {
        return Err(
            "npm not found (no managed Node and no system Node); run `span setup --install-missing`"
                .to_string(),
        );
    };
    let npm_cli = if cfg!(windows) {
        node_bin_for_path
            .join("node_modules")
            .join("npm")
            .join("bin")
            .join("npm-cli.js")
    } else {
        node_bin_for_path
            .parent()
            .map(|p| {
                p.join("lib")
                    .join("node_modules")
                    .join("npm")
                    .join("bin")
                    .join("npm-cli.js")
            })
            .unwrap_or_default()
    };
    if !npm.exists() && !npm_cli.is_file() {
        return Err(format!(
            "npm not found at {} (nor npm-cli.js at {}); Node.js install incomplete",
            npm.display(),
            npm_cli.display()
        ));
    }
    // Integrity-pinned tarball: the expected sha512 is a source
    // constant, so a compromised registry response cannot silently
    // substitute a different package. Dependencies are resolved by
    // npm at install time and recorded in supergateway-tree.json.
    let tarball = managed_root()
        .join("downloads")
        .join(format!("supergateway-{SUPERGATEWAY_VERSION}.tgz"));
    progress(&format!(
        "supergateway: downloading supergateway@{SUPERGATEWAY_VERSION} tarball (integrity-pinned)"
    ));
    download(
        &format!(
            "https://registry.npmjs.org/supergateway/-/supergateway-{SUPERGATEWAY_VERSION}.tgz"
        ),
        &tarball,
        "supergateway tarball",
    )?;
    let actual = sha512_b64_file(&tarball)?;
    if actual != SUPERGATEWAY_TARBALL_SHA512_B64 {
        let _ = fs::remove_file(&tarball);
        return Err(format!(
            "supergateway tarball integrity mismatch: expected sha512-{SUPERGATEWAY_TARBALL_SHA512_B64}, got sha512-{actual} (file removed)"
        ));
    }
    progress(&format!(
        "supergateway: installing from verified tarball (prefix {})",
        prefix.display()
    ));
    let path_var = {
        let existing = std::env::var_os("PATH").unwrap_or_default();
        let mut parts = vec![node_bin_for_path.clone()];
        parts.extend(std::env::split_paths(&existing));
        std::env::join_paths(parts).unwrap_or(existing)
    };
    let tarball_str = tarball.to_string_lossy().into_owned();
    let mut cmd = if cfg!(windows) && npm_cli.is_file() {
        // Spawn node against npm-cli.js directly: no cmd.exe reparse
        // of prefix/tarball arguments (BatBadBut-safe).
        let mut c = Command::new(node_bin_for_path.join("node.exe"));
        c.arg(&npm_cli);
        c.args(["install", "-g", "--ignore-scripts", "--prefix"]);
        c.arg(&prefix);
        c.arg(&tarball_str);
        c
    } else if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args([
            "/C",
            &npm.to_string_lossy(),
            "install",
            "-g",
            "--ignore-scripts",
            "--prefix",
        ]);
        c.arg(&prefix);
        c.arg(&tarball_str);
        c
    } else {
        let mut c = Command::new(&npm);
        c.args(["install", "-g", "--ignore-scripts", "--prefix"]);
        c.arg(&prefix);
        c.arg(&tarball_str);
        c
    };
    cmd.env("PATH", path_var);
    let out = cmd
        .output()
        .map_err(|e| format!("run npm install supergateway: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "npm install supergateway failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let _ = fs::remove_file(&tarball);
    match write_tree_manifest(&prefix) {
        Ok(count) => progress(&format!(
            "supergateway: dependency tree recorded ({count} packages)"
        )),
        Err(e) => progress(&format!("supergateway: warning: {e}")),
    }
    progress("supergateway: installed");
    Ok(())
}

/// True when the currently resolvable Node cannot run the managed
/// supergateway install (npm shims are Node scripts): Node missing,
/// unparsable, or below the >= 20 floor. Bun does not substitute —
/// the pinned Node tarball is what npm/supergateway shims execute on.
pub fn needs_managed_node(node_major: Option<u64>) -> bool {
    !matches!(node_major, Some(major) if major >= 20)
}

fn system_node_major() -> Option<u64> {
    let path = resolve_binary_in_target(&current_target(), "node")?;
    let version = probe_version(Path::new(&path))?;
    node_major(&version)
}

/// Install every missing required component (managed, integrity-checked:
/// Node/cloudflared digests verified, supergateway tarball pinned,
/// npm-resolved deps recorded in supergateway-tree.json).
/// Returns the names of components installed by this call.
pub fn install_missing<F: FnMut(&str)>(mut progress: F) -> Result<Vec<String>, String> {
    let mut installed = Vec::new();
    let statuses = detect_components();
    let missing = |name: &str| statuses.iter().any(|st| st.name == name && !st.found);
    if missing("cloudflared") {
        install_cloudflared(&mut progress)?;
        installed.push("cloudflared".to_string());
    }
    if missing("supergateway") {
        // Version-aware gate: an old Node (<20) satisfies detection
        // for display, but npm/supergateway shims need Node >= 20 —
        // install the pinned Node in that case (and when absent).
        if needs_managed_node(system_node_major()) {
            install_node(&mut progress)?;
            installed.push("node".to_string());
        }
        install_supergateway(&mut progress)?;
        installed.push("supergateway".to_string());
    }
    // NOTE: no PATH mutation here — install_missing may run on a GUI
    // worker thread, where set_var would race. Detection falls back
    // to explicit managed/bundled candidate paths, and spawns pick
    // the components up from the next process start (startup prepend
    // already included these dirs unconditionally).
    Ok(installed)
}

/// Paths `span uninstall` would remove: managed runtimes always,
/// plus the whole Span config dir (state, tokens, passcodes, keys)
/// only when purging.
pub fn uninstall_plan(managed: &Path, config_dir: &Path, purge: bool) -> Vec<PathBuf> {
    let mut plan = vec![managed.to_path_buf()];
    if purge {
        plan.push(config_dir.to_path_buf());
    }
    plan
}

/// Total size of regular files under `path` (symlinks not followed).
pub fn dir_size_bytes(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if meta.is_dir() {
        fs::read_dir(path)
            .map(|entries| {
                entries
                    .filter_map(|e| e.ok())
                    .map(|e| dir_size_bytes(&e.path()))
                    .sum()
            })
            .unwrap_or(0)
    } else if meta.is_file() {
        meta.len()
    } else {
        0
    }
}

/// Remove Span-managed data. Without purge: only the managed
/// runtimes root. With purge: also the entire config dir.
pub fn remove_span_data(purge: bool) -> Result<Vec<PathBuf>, String> {
    let plan = uninstall_plan(&managed_root(), &default_app_dir(), purge);
    for path in &plan {
        if path.symlink_metadata().is_ok() {
            fs::remove_dir_all(path).map_err(|e| format!("remove {}: {e}", path.display()))?;
        }
    }
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn node_artifact_mapping() {
        assert_eq!(
            node_artifact("linux", "x86_64").as_deref(),
            Some("node-v22.21.0-linux-x64.tar.xz")
        );
        assert_eq!(
            node_artifact("linux", "aarch64").as_deref(),
            Some("node-v22.21.0-linux-arm64.tar.xz")
        );
        assert_eq!(
            node_artifact("macos", "aarch64").as_deref(),
            Some("node-v22.21.0-darwin-arm64.tar.gz")
        );
        assert_eq!(
            node_artifact("windows", "x86_64").as_deref(),
            Some("node-v22.21.0-win-x64.zip")
        );
        assert_eq!(node_artifact("freebsd", "x86_64"), None);
    }

    #[test]
    fn cloudflared_asset_mapping() {
        assert_eq!(
            cloudflared_asset("linux", "x86_64").as_deref(),
            Some("cloudflared-linux-amd64")
        );
        assert_eq!(
            cloudflared_asset("windows", "x86_64").as_deref(),
            Some("cloudflared-windows-amd64.exe")
        );
        assert_eq!(
            cloudflared_asset("macos", "aarch64").as_deref(),
            Some("cloudflared-darwin-arm64.tgz")
        );
        assert_eq!(cloudflared_asset("freebsd", "x86_64"), None);
    }

    #[test]
    fn parse_shasums_finds_exact_file() {
        let linux_hash = "a".repeat(64);
        let win_hash = "b".repeat(64);
        let text = format!(
            "{linux_hash}  node-v22.21.0-linux-x64.tar.xz\n{win_hash}  node-v22.21.0-win-x64.zip\n"
        );
        assert_eq!(
            parse_shasums_line(&text, "node-v22.21.0-win-x64.zip").as_deref(),
            Some(win_hash.as_str())
        );
        assert_eq!(
            parse_shasums_line(&text, "node-v22.21.0-darwin-arm64.tar.gz"),
            None
        );
        // Short garbage hashes are not accepted as checksums.
        assert_eq!(
            parse_shasums_line(
                "xyz  node-v22.21.0-win-x64.zip\n",
                "node-v22.21.0-win-x64.zip"
            ),
            None
        );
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
    fn needs_managed_node_version_gate() {
        assert!(needs_managed_node(None));
        assert!(needs_managed_node(Some(18)));
        assert!(needs_managed_node(Some(19)));
        assert!(!needs_managed_node(Some(20)));
        assert!(!needs_managed_node(Some(22)));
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

    #[cfg(unix)]
    #[test]
    fn collect_tree_packages_skips_symlinked_dirs() {
        let dir = std::env::temp_dir().join(format!("span-tree-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let pkg = dir.join("node_modules").join("demo-pkg");
        fs::create_dir_all(&pkg).unwrap();
        fs::write(
            pkg.join("package.json"),
            r#"{"name":"demo-pkg","version":"1.2.3"}"#,
        )
        .unwrap();
        // Symlink loop back to the tree root must not be followed.
        std::os::unix::fs::symlink(&dir, dir.join("loop")).unwrap();
        let mut out = Vec::new();
        collect_tree_packages(&dir.join("node_modules"), &mut out, 0);
        assert_eq!(out, vec![("demo-pkg".to_string(), "1.2.3".to_string())]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn classify_source_by_path() {
        let managed = Path::new("/data/span/runtimes");
        let bundled = Path::new("/opt/span/runtimes");
        let home = Path::new("/home/user");
        assert_eq!(
            classify_source(
                Path::new("/opt/span/runtimes/bin/cloudflared"),
                managed,
                bundled,
                home
            ),
            "bundled"
        );
        assert_eq!(
            classify_source(
                Path::new("/data/span/runtimes/bin/cloudflared"),
                managed,
                bundled,
                home
            ),
            "managed"
        );
        assert_eq!(
            classify_source(
                Path::new("/home/user/.local/bin/supergateway"),
                managed,
                bundled,
                home
            ),
            "user-local"
        );
        assert_eq!(
            classify_source(
                Path::new("/usr/local/bin/supergateway"),
                managed,
                bundled,
                home
            ),
            "system"
        );
    }
}
