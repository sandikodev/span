//! DependencyProvider: locate or managed-install the external runtime
//! components Span supervises (a JS runtime, supergateway, cloudflared).
//!
//! Resolution order respects the user's existing environment first
//! (system PATH), then Span-managed installs downloaded on demand
//! (pinned versions, checksum-verified) into the user data dir — no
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
use crate::platform::detect::{ResolvedTarget, resolve_binary_in_target};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const NODE_VERSION: &str = "22.21.0";
pub const CLOUDFLARED_VERSION: &str = "2026.12.0";
pub const SUPERGATEWAY_VERSION: &str = "4.4.0";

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

/// Directories prepended to PATH so managed components resolve.
pub fn path_prepend_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![managed_bin_dir()];
    if cfg!(windows) {
        dirs.push(supergateway_prefix());
    } else {
        dirs.push(supergateway_prefix().join("bin"));
    }
    dirs.push(node_bin_dir());
    dirs.into_iter().filter(|d| d.is_dir()).collect()
}

/// Prepend managed component dirs to this process's PATH (idempotent
/// enough for startup: duplicates are harmless). Children inherit it,
/// and the shell PATH prefix used for detection preserves the tail.
pub fn ensure_managed_path() {
    let prepend = path_prepend_dirs();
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
pub fn classify_source(path: &Path, managed_root: &Path, home: &Path) -> &'static str {
    if path.starts_with(managed_root) {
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

fn probe_version(program: &Path) -> Option<String> {
    let out = Command::new(program).arg("--version").output().ok()?;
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
                source: classify_source(&path, &managed_root(), &home).to_string(),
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

/// Detect all required components for the OS Span runs on.
pub fn detect_components() -> Vec<ComponentStatus> {
    let target = current_target();
    let js = resolve_binary_in_target(&target, "bun")
        .or_else(|| resolve_binary_in_target(&target, "node"));
    vec![
        status_for("node-or-bun", js),
        status_for(
            "supergateway",
            resolve_binary_in_target(&target, "supergateway"),
        ),
        status_for(
            "cloudflared",
            resolve_binary_in_target(&target, "cloudflared"),
        ),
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
    progress(&format!("node: downloading {artifact}"));
    download(&format!("{base}/{artifact}"), &archive, "Node.js")?;
    verify_sha256(&archive, &expected, &artifact)?;
    progress("node: extracting");
    extract_archive(&archive, &managed_root())?;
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

fn install_supergateway<F: FnMut(&str)>(progress: &mut F) -> Result<(), String> {
    let prefix = supergateway_prefix();
    fs::create_dir_all(&prefix).map_err(|e| format!("mkdir {}: {e}", prefix.display()))?;
    let node_bin = node_bin_dir();
    let npm = npm_in_dir(&node_bin);
    if !npm.exists() {
        return Err(format!(
            "npm not found at {}; Node.js managed install incomplete",
            npm.display()
        ));
    }
    progress(&format!(
        "supergateway: installing supergateway@{SUPERGATEWAY_VERSION} (npm, prefix {})",
        prefix.display()
    ));
    let path_var = {
        let existing = std::env::var_os("PATH").unwrap_or_default();
        let mut parts = vec![node_bin.clone()];
        parts.extend(std::env::split_paths(&existing));
        std::env::join_paths(parts).unwrap_or(existing)
    };
    let pkg = format!("supergateway@{SUPERGATEWAY_VERSION}");
    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/C", &npm.to_string_lossy(), "install", "-g", "--prefix"]);
        c.arg(&prefix);
        c.arg(&pkg);
        c
    } else {
        let mut c = Command::new(&npm);
        c.args(["install", "-g", "--prefix"]);
        c.arg(&prefix);
        c.arg(&pkg);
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
    progress("supergateway: installed");
    Ok(())
}

/// Install every missing required component (managed, checksum-verified).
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
        if missing("node-or-bun") {
            install_node(&mut progress)?;
            installed.push("node".to_string());
        }
        install_supergateway(&mut progress)?;
        installed.push("supergateway".to_string());
    }
    ensure_managed_path();
    Ok(installed)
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
    fn classify_source_by_path() {
        let managed = Path::new("/data/span/runtimes");
        let home = Path::new("/home/user");
        assert_eq!(
            classify_source(
                Path::new("/data/span/runtimes/bin/cloudflared"),
                managed,
                home
            ),
            "managed"
        );
        assert_eq!(
            classify_source(
                Path::new("/home/user/.local/bin/supergateway"),
                managed,
                home
            ),
            "user-local"
        );
        assert_eq!(
            classify_source(Path::new("/usr/local/bin/supergateway"), managed, home),
            "system"
        );
    }
}
