use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "distro", rename_all = "snake_case")]
pub enum TargetPreference {
    #[default]
    Auto,
    Native,
    /// Legacy only: WSL targets were removed in the simplify pass.
    /// Kept so pre-existing config files still deserialize; always
    /// treated as a native target now.
    Wsl(Option<String>),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub target: TargetPreference,
    pub supergateway_port: u16,
    pub config_path: PathBuf,
    pub extra_tunnel_args: Vec<String>,
    /// Tunnel provider name. "cloudflared" is the only supported
    /// provider today; an unknown name fails loudly at start.
    pub tunnel_provider: String,
    /// Extra args appended verbatim to the supergateway command line
    /// (e.g. `--apiKeyFile <path>` for supergateway-native auth).
    pub supergateway_extra_args: Vec<String>,
    /// Named-tunnel mode: when set, cloudflared runs with
    /// `--token-file <path>` instead of a quick-tunnel `--url`.
    /// The token itself lives only in that file (keep it 0600),
    /// never in config.toml.
    pub tunnel_token_file: Option<PathBuf>,
    /// Public hostname of the named tunnel, for display in
    /// `span status` (the connector URL users share).
    pub tunnel_hostname: Option<String>,
    /// Path this config was loaded from (set by `load_from`, skipped
    /// in serde). `save()` writes back here so a GUI launched with
    /// `--config <custom>` never silently writes the default path.
    #[serde(skip)]
    pub source_path: Option<PathBuf>,
}

impl PartialEq for AppConfig {
    fn eq(&self, other: &Self) -> bool {
        self.target == other.target
            && self.supergateway_port == other.supergateway_port
            && self.config_path == other.config_path
            && self.extra_tunnel_args == other.extra_tunnel_args
            && self.tunnel_provider == other.tunnel_provider
            && self.supergateway_extra_args == other.supergateway_extra_args
            && self.tunnel_token_file == other.tunnel_token_file
            && self.tunnel_hostname == other.tunnel_hostname
    }
}
impl Eq for AppConfig {}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            target: TargetPreference::Auto,
            supergateway_port: 8000,
            config_path: default_servers_json_path(),
            extra_tunnel_args: Vec::new(),
            tunnel_provider: "cloudflared".to_string(),
            supergateway_extra_args: Vec::new(),
            tunnel_token_file: None,
            tunnel_hostname: None,
            source_path: None,
        }
    }
}

impl AppConfig {
    /// True when user-supplied supergateway args carry a native API
    /// key gate (`--apiKey` / `--apiKeyFile`, also `=` forms). Without
    /// it, the public tunnel reaches supergateway unauthenticated.
    pub fn has_native_supergateway_auth(&self) -> bool {
        let args = &self.supergateway_extra_args;
        args.iter().enumerate().any(|(i, a)| {
            let next_nonempty = || args.get(i + 1).is_some_and(|v| !v.is_empty());
            if let Some(v) = a.strip_prefix("--apiKey=") {
                !v.is_empty()
            } else if let Some(v) = a.strip_prefix("--apiKeyFile=") {
                !v.is_empty() && Path::new(v).is_file()
            } else if a == "--apiKey" {
                next_nonempty()
            } else if a == "--apiKeyFile" {
                args.get(i + 1)
                    .is_some_and(|v| !v.is_empty() && Path::new(v).is_file())
            } else {
                false
            }
        })
    }
}

pub fn default_app_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("span")
}

pub fn default_servers_json_path() -> PathBuf {
    default_app_dir().join("servers.json")
}

pub fn default_config_toml_path() -> PathBuf {
    default_app_dir().join("config.toml")
}

/// Runtime state written by the supervisor (PID, service state, tunnel URL).
pub fn state_dir() -> PathBuf {
    default_app_dir().join("state")
}

/// Supervisor and service logs.
pub fn logs_dir() -> PathBuf {
    default_app_dir().join("logs")
}

/// Named profiles (future: one per device or use case).
pub fn profiles_dir() -> PathBuf {
    default_app_dir().join("profiles")
}

impl AppConfig {
    pub fn load_or_default() -> Self {
        let path = default_config_toml_path();
        Self::load_from(&path).unwrap_or_default()
    }

    pub fn load_from(path: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
        let mut cfg: Self =
            toml::from_str(&text).map_err(|e| format!("parse {}: {e}", path.display()))?;
        cfg.source_path = Some(path.to_path_buf());
        Ok(cfg)
    }

    pub fn save(&self) -> Result<(), String> {
        let path = self
            .source_path
            .clone()
            .unwrap_or_else(default_config_toml_path);
        self.save_to(&path)
    }

    /// Write the default configuration to `path` only when no file is
    /// present there. Returns true when a new file was written; an
    /// existing file (including a dangling symlink) is left untouched.
    pub fn write_default_config_if_missing(path: &Path) -> Result<bool, String> {
        match fs::symlink_metadata(path) {
            Ok(_) => Ok(false),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent)
                        .map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
                }
                let encoded = toml::to_string_pretty(&Self::default())
                    .map_err(|e| format!("serialize config: {e}"))?;
                let mut opts = fs::OpenOptions::new();
                opts.write(true).create_new(true);
                match opts.open(path) {
                    Ok(mut file) => {
                        use std::io::Write as _;
                        match file.write_all(encoded.as_bytes()) {
                            Ok(()) => Ok(true),
                            Err(e) => {
                                // Never leave a partial config behind:
                                // a later init would report "exists".
                                drop(file);
                                let cleanup_note = match fs::remove_file(path) {
                                    Ok(()) => String::new(),
                                    Err(rm_err) => format!(
                                        "; partial file could not be removed ({rm_err}) — delete it manually before retrying"
                                    ),
                                };
                                Err(format!("write {}: {e}{cleanup_note}", path.display()))
                            }
                        }
                    }
                    // Lost a race with another creator: never clobber.
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
                    Err(e) => Err(format!("write {}: {e}", path.display())),
                }
            }
            Err(e) => Err(format!("stat {}: {e}", path.display())),
        }
    }

    /// Write the starter servers.json to `path` only when missing.
    /// Returns true when written. Uses create_new so a racing creator
    /// (or a planted symlink) is never clobbered/followed.
    pub fn write_starter_servers_if_missing(path: &Path) -> Result<bool, String> {
        if path.symlink_metadata().is_ok() {
            return Ok(false);
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
        }
        // The starter exposes the per-user demo dir; create it
        // owner-only so the filesystem server has a valid target.
        crate::servers::ensure_demo_dir(&crate::servers::demo_dir())?;
        let os_hint = if cfg!(windows) { "windows" } else { "linux" };
        let content = crate::servers::starter_servers_json(os_hint);
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        match opts.open(path) {
            Ok(mut file) => {
                use std::io::Write as _;
                match file.write_all(content.as_bytes()) {
                    Ok(()) => Ok(true),
                    Err(e) => {
                        drop(file);
                        let cleanup_note = match fs::remove_file(path) {
                            Ok(()) => String::new(),
                            Err(rm_err) => format!(
                                "; partial file could not be removed ({rm_err}) — delete it manually before retrying"
                            ),
                        };
                        Err(format!("write {}: {e}{cleanup_note}", path.display()))
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
            Err(e) => Err(format!("write {}: {e}", path.display())),
        }
    }

    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
        }
        let encoded = toml::to_string_pretty(self).map_err(|e| format!("serialize config: {e}"))?;
        fs::write(path, encoded).map_err(|e| format!("write {}: {e}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_config_roundtrip_toml() {
        let dir = std::env::temp_dir().join(format!("sg-tray-cfg-{}", std::process::id()));
        let path = dir.join("config.toml");
        let cfg = AppConfig {
            target: TargetPreference::Wsl(Some("Ubuntu".to_string())),
            supergateway_port: 8100,
            config_path: PathBuf::from("/tmp/servers.json"),
            extra_tunnel_args: vec!["--protocol".into(), "http2".into()],
            tunnel_provider: "cloudflared".to_string(),
            supergateway_extra_args: vec!["--apiKeyFile".into(), "/tmp/keys.txt".into()],
            tunnel_token_file: None,
            tunnel_hostname: None,
            source_path: None,
        };
        cfg.save_to(&path).unwrap();
        let loaded = AppConfig::load_from(&path).unwrap();
        assert_eq!(cfg, loaded);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_native_auth_detection_and_legacy_oauth_keys_ignored() {
        let mut cfg = AppConfig::default();
        assert!(!cfg.has_native_supergateway_auth());
        // Empty values and dangling flags do not count as auth.
        cfg.supergateway_extra_args = vec!["--apiKey=".into()];
        assert!(!cfg.has_native_supergateway_auth());
        cfg.supergateway_extra_args = vec!["--apiKeyFile".into()];
        assert!(!cfg.has_native_supergateway_auth());
        cfg.supergateway_extra_args = vec!["--apiKeyFile=/nonexistent/keys".into()];
        assert!(!cfg.has_native_supergateway_auth());
        cfg.supergateway_extra_args = vec!["--apiKey".into(), "secret".into()];
        assert!(cfg.has_native_supergateway_auth());
        // --apiKeyFile counts only when the file actually exists.
        let key_dir = std::env::temp_dir().join(format!("sg-tray-authkey-{}", std::process::id()));
        let _ = fs::remove_dir_all(&key_dir);
        fs::create_dir_all(&key_dir).unwrap();
        let key_file = key_dir.join("keys.txt");
        fs::write(&key_file, "k\n").unwrap();
        cfg.supergateway_extra_args = vec![format!("--apiKeyFile={}", key_file.display())];
        assert!(cfg.has_native_supergateway_auth());
        let _ = fs::remove_dir_all(&key_dir);

        // Legacy pre-simplify keys (oauth_mode/oauth_port/...) in an
        // existing user config must be ignored, not brick loading.
        let dir = std::env::temp_dir().join(format!("sg-tray-legacy-cfg-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        fs::write(
            &path,
            "oauth_port = 8002\noauth_mode = \"built_in\"\nallow_unauthenticated_tunnel = false\nsupergateway_port = 9000\n",
        )
        .unwrap();
        let loaded = AppConfig::load_from(&path).unwrap();
        assert_eq!(loaded.supergateway_port, 9000);
        let _ = fs::remove_dir_all(&dir);
    }
}
