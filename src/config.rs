use serde::{Deserialize, Serialize};
use serde_json::Value;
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
        self.supergateway_extra_args.iter().any(|a| {
            a == "--apiKey"
                || a == "--apiKeyFile"
                || a.starts_with("--apiKey=")
                || a.starts_with("--apiKeyFile=")
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerEndpoint {
    pub name: String,
    pub route_path: String,
    pub transport: String,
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
        ensure_demo_dir(&demo_dir())?;
        let os_hint = if cfg!(windows) { "windows" } else { "linux" };
        let content = starter_servers_json(os_hint);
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

/// Create the per-user demo directory owner-only (0700 on Unix),
/// refusing to follow a planted symlink at the path.
pub fn ensure_demo_dir(demo: &Path) -> Result<(), String> {
    match fs::symlink_metadata(demo) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(format!(
                "demo dir {} is a symlink; refusing to follow it",
                demo.display()
            ));
        }
        Ok(meta) if meta.is_dir() => return Ok(()),
        Ok(_) => {
            return Err(format!(
                "demo path {} exists but is not a directory",
                demo.display()
            ));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("stat demo dir {}: {e}", demo.display())),
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(demo)
            .map_err(|e| format!("mkdir demo dir {}: {e}", demo.display()))?;
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(demo).map_err(|e| format!("mkdir demo dir {}: {e}", demo.display()))?;
    }
    Ok(())
}

pub fn write_secret_file(path: &Path, content: &str) -> std::io::Result<()> {
    // Atomic secret write (Ep6, from deep-sweep mediums): refuse to
    // follow a symlink at the final path, create the temp file with
    // 0600 from the start (no umask-readable window), fsync, then
    // rename over the destination. Mirrors the state-file pattern in
    // src/state.rs.
    if let Ok(meta) = fs::symlink_metadata(path)
        && meta.file_type().is_symlink()
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("refusing to follow symlink at {}", path.display()),
        ));
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "secret".to_string());
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = path.with_file_name(format!(".{file_name}.tmp-{}-{nanos}", std::process::id()));
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let write_result = (|| -> std::io::Result<()> {
        let mut file = opts.open(&tmp)?;
        use std::io::Write as _;
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)
    })();
    if write_result.is_err() {
        let _ = fs::remove_file(&tmp);
    } else {
        // Best-effort parent-directory durability for the rename
        // (unix): without it a power loss can lose the new file.
        #[cfg(unix)]
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
            && let Ok(dir) = fs::File::open(parent)
        {
            let _ = dir.sync_all();
        }
    }
    write_result
}

pub fn strip_jsonc_comments_and_trailing_commas(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut no_comments = String::with_capacity(raw.len());
    let mut i = 0;
    let mut in_string = false;
    let mut escape = false;

    while i < bytes.len() {
        let ch = bytes[i] as char;
        if in_string {
            let next_char = raw[i..].chars().next().unwrap();
            no_comments.push(next_char);
            if escape {
                escape = false;
            } else if next_char == '\\' {
                escape = true;
            } else if next_char == '"' {
                in_string = false;
            }
            i += next_char.len_utf8();
            continue;
        }

        if ch == '"' {
            in_string = true;
            no_comments.push(ch);
            i += 1;
        } else if ch == '/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else if ch == '/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
        } else {
            let next_char = raw[i..].chars().next().unwrap();
            no_comments.push(next_char);
            i += next_char.len_utf8();
        }
    }

    // Remove trailing commas before } or ] outside strings.
    let nb = no_comments.as_bytes();
    let mut out = String::with_capacity(no_comments.len());
    let mut j = 0;
    in_string = false;
    escape = false;

    while j < nb.len() {
        let ch = nb[j] as char;
        if in_string {
            let next_char = no_comments[j..].chars().next().unwrap();
            out.push(next_char);
            if escape {
                escape = false;
            } else if next_char == '\\' {
                escape = true;
            } else if next_char == '"' {
                in_string = false;
            }
            j += next_char.len_utf8();
            continue;
        }
        if ch == '"' {
            in_string = true;
            out.push(ch);
            j += 1;
        } else if ch == ',' {
            let mut k = j + 1;
            while k < nb.len() && (nb[k] as char).is_ascii_whitespace() {
                k += 1;
            }
            if k < nb.len() && (nb[k] == b'}' || nb[k] == b']') {
                j += 1;
                continue;
            }
            out.push(',');
            j += 1;
        } else {
            let next_char = no_comments[j..].chars().next().unwrap();
            out.push(next_char);
            j += next_char.len_utf8();
        }
    }
    out
}

fn normalize_route_segment(path: &str) -> String {
    let trimmed = path.trim();
    let with_slash = if trimmed.starts_with('/') {
        trimmed.to_string()
    } else {
        format!("/{trimmed}")
    };
    let clean = with_slash.trim_end_matches('/');
    if clean.is_empty() {
        "/".to_string()
    } else {
        clean.to_string()
    }
}

pub fn parse_servers_json(raw: &str) -> Result<Vec<ServerEndpoint>, String> {
    let cleaned = strip_jsonc_comments_and_trailing_commas(raw);
    let root: Value =
        serde_json::from_str(&cleaned).map_err(|e| format!("Invalid JSON/JSONC: {e}"))?;
    let obj = root
        .as_object()
        .ok_or_else(|| "Config root must be a JSON object".to_string())?;

    let top_transport = obj.get("outputTransport").and_then(Value::as_str);
    let top_mcp_path = obj.get("streamableHttpPath").and_then(Value::as_str);
    let top_sse_path = obj.get("ssePath").and_then(Value::as_str);
    let top_msg_path = obj.get("messagePath").and_then(Value::as_str);

    let servers = obj
        .get("mcpServers")
        .and_then(Value::as_object)
        .ok_or_else(|| "Config must contain an \"mcpServers\" object".to_string())?;

    let mut endpoints = Vec::new();
    for (name, val) in servers {
        let Some(entry) = val.as_object() else {
            return Err(format!("Entry \"mcpServers.{name}\" must be an object"));
        };
        if entry.get("disabled").and_then(Value::as_bool) == Some(true)
            || entry.get("enabled").and_then(Value::as_bool) == Some(false)
        {
            continue;
        }

        let is_combined = entry.get("mcpServers").is_some();
        let is_url = !is_combined && entry.get("url").is_some();
        let transport = entry
            .get("outputTransport")
            .and_then(Value::as_str)
            .or(top_transport)
            .unwrap_or(if is_url { "stdio" } else { "sse" });

        let base_path = match entry.get("path").and_then(Value::as_str) {
            Some(p) => normalize_route_segment(p),
            None => format!("/{name}"),
        };
        let prefix = if base_path == "/" {
            ""
        } else {
            base_path.as_str()
        };

        let route_path = match transport {
            "streamableHttp" => {
                let p = entry
                    .get("streamableHttpPath")
                    .and_then(Value::as_str)
                    .or(top_mcp_path)
                    .unwrap_or("/mcp");
                format!("{prefix}{}", normalize_route_segment(p))
            }
            "sse" => {
                let p = entry
                    .get("ssePath")
                    .and_then(Value::as_str)
                    .or(top_sse_path)
                    .unwrap_or("/sse");
                format!("{prefix}{}", normalize_route_segment(p))
            }
            "ws" => {
                let p = entry
                    .get("messagePath")
                    .and_then(Value::as_str)
                    .or(top_msg_path)
                    .unwrap_or("/message");
                format!("{prefix}{}", normalize_route_segment(p))
            }
            "stdio" => "(stdio)".to_string(),
            other => {
                return Err(format!(
                    "Unsupported outputTransport \"{other}\" on \"{name}\""
                ));
            }
        };

        endpoints.push(ServerEndpoint {
            name: name.clone(),
            route_path,
            transport: transport.to_string(),
        });
    }

    if endpoints.is_empty() {
        return Err("No enabled servers found in \"mcpServers\"".to_string());
    }
    Ok(endpoints)
}

/// Per-user demo directory exposed by the starter filesystem server.
/// Lives under the Span data dir (not a shared location like /tmp or
/// a public users folder) so another local user cannot pre-plant it.
pub fn demo_dir() -> PathBuf {
    dirs::data_local_dir()
        .map(|d| d.join("span").join("demo"))
        .unwrap_or_else(|| default_app_dir().join("demo"))
}

pub fn starter_servers_json(_os_hint: &str) -> String {
    // The entry "path" is the HTTP route prefix and must stay "/";
    // the exposed folder belongs only in the server args.
    let demo_str = demo_dir().to_string_lossy().into_owned();
    let demo_json =
        serde_json::to_string(&demo_str).unwrap_or_else(|_| "\"/tmp/span-demo\"".to_string());
    let example_cmd = format!(
        "    \"filesystem\": {{\n      \"path\": \"/\",\n      \"command\": \"npx\",\n      \"args\": [\"-y\", \"@modelcontextprotocol/server-filesystem\", {demo_json}]\n    }}"
    );
    let mut out = String::from("{\n");
    out.push_str("  \"port\": 8000,\n");
    out.push_str("  \"host\": \"127.0.0.1\",\n");
    out.push_str("  \"outputTransport\": \"streamableHttp\",\n");
    out.push_str("  \"stateful\": true,\n");
    out.push_str("  \"healthEndpoint\": [\"/healthz\"],\n");
    out.push_str("  \"mcpServers\": {\n");
    out.push_str(&example_cmd);
    out.push_str("\n  }\n}\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_write_secret_file_atomic_0600_and_no_leftovers() {
        let dir = std::env::temp_dir().join(format!("span-secret-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("nested").join("secret.txt");

        write_secret_file(&path, "alpha\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "alpha\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }

        write_secret_file(&path, "beta\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "beta\n");
        let leftovers: Vec<String> = fs::read_dir(dir.join("nested"))
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| name != "secret.txt")
            .collect();
        assert!(
            leftovers.is_empty(),
            "temp files left behind: {leftovers:?}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn test_write_secret_file_rejects_symlink_without_touching_target() {
        let dir =
            std::env::temp_dir().join(format!("span-secret-symlink-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let target = dir.join("target.txt");
        fs::write(&target, "original\n").unwrap();
        let path = dir.join("secret-link");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, &path).unwrap();

        assert!(
            write_secret_file(&path, "replaced\n").is_err(),
            "writing through a symlink must be rejected"
        );
        assert_eq!(fs::read_to_string(&target).unwrap(), "original\n");
        let _ = fs::remove_dir_all(&dir);
    }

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
        cfg.supergateway_extra_args = vec!["--apiKeyFile=/tmp/keys".into()];
        assert!(cfg.has_native_supergateway_auth());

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

    #[test]
    fn test_parse_single_and_multi_entry_jsonc_servers() {
        let single = r#"{
          // single combined root entry
          "outputTransport": "streamableHttp",
          "mcpServers": {
            "host": {
              "path": "/",
              "streamableHttpPath": "/mcp",
              "mcpServers": {
                "a": { "command": "echo", "args": ["//not-a-comment"], },
              },
            },
          },
        }"#;
        let parsed_single = parse_servers_json(single).unwrap();
        assert_eq!(parsed_single.len(), 1);
        assert_eq!(parsed_single[0].route_path, "/mcp");
        assert_eq!(parsed_single[0].transport, "streamableHttp");

        let multi = r#"{
          /* multi entry */
          "outputTransport": "streamableHttp",
          "mcpServers": {
            "git": { "command": "uvx", "args": ["mcp-server-git"] },
            "fs": { "command": "npx", "args": ["fs"], "outputTransport": "sse" },
            "off": { "command": "true", "disabled": true }
          }
        }"#;
        let parsed_multi = parse_servers_json(multi).unwrap();
        assert_eq!(parsed_multi.len(), 2);
        let git = parsed_multi.iter().find(|e| e.name == "git").unwrap();
        let fs_e = parsed_multi.iter().find(|e| e.name == "fs").unwrap();
        assert_eq!(git.route_path, "/git/mcp");
        assert_eq!(fs_e.route_path, "/fs/sse");
    }

    #[test]
    fn test_parse_servers_json_rejects_empty_or_invalid() {
        assert!(parse_servers_json("{}").is_err());
        assert!(parse_servers_json("{\"mcpServers\":{}}").is_err());
        assert!(parse_servers_json("not json").is_err());
    }

    #[test]
    fn test_ensure_demo_dir_rejects_symlink_and_creates_0700() {
        let dir = std::env::temp_dir().join(format!("span-demo-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        // Symlinked demo path: refused, target untouched.
        #[cfg(unix)]
        {
            let target = dir.join("real-demo");
            fs::create_dir_all(&target).unwrap();
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).unwrap();
            let target_mode_before = fs::metadata(&target).unwrap().permissions().mode() & 0o777;
            let link = dir.join("demo-link");
            std::os::unix::fs::symlink(&target, &link).unwrap();
            assert!(ensure_demo_dir(&link).is_err());
            assert_eq!(
                fs::metadata(&target).unwrap().permissions().mode() & 0o777,
                target_mode_before,
                "target mode must be untouched by rejected symlink create"
            );
        }

        // Normal path: created 0700 on unix.
        let demo = dir.join("demo");
        ensure_demo_dir(&demo).unwrap();
        assert!(demo.is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&demo).unwrap().permissions().mode() & 0o777,
                0o700
            );
        }
        // Idempotent second call.
        ensure_demo_dir(&demo).unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_starter_windows_demo_dir_is_narrow() {
        let win = starter_servers_json("windows");
        // The entry "path" is the HTTP route prefix (must stay "/");
        // the exposed folder belongs in the server args only.
        assert!(
            win.contains("\"path\": \"/\""),
            "route path must stay / so the endpoint is /mcp, got: {win}"
        );
        assert!(
            win.contains("demo"),
            "windows starter args must point at the per-user demo dir, got: {win}"
        );
        assert!(
            !win.contains("Public"),
            "demo dir must be per-user, not a shared location, got: {win}"
        );
        let linux = starter_servers_json("linux");
        assert!(
            linux.contains("demo") && linux.contains("\"path\": \"/\""),
            "linux starter: demo dir in args, route stays /, got: {linux}"
        );
    }

    #[test]
    fn test_starter_servers_json_valid() {
        let raw = starter_servers_json("linux");
        assert!(!raw.contains("Sandikodev"));
        assert!(!raw.contains("/home/dev"));
        let parsed = parse_servers_json(&raw).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].route_path, "/mcp");
    }

    #[test]
    fn test_parse_servers_json_preserves_utf8_in_strings() {
        let raw = r#"{
          // Unicode in description & name should not be mangled
          "outputTransport": "streamableHttp",
          "mcpServers": {
            "café-🚀": {
              "path": "/cafe",
              "command": "echo",
              "args": ["halo — dunia 日本語",],
            }
          }
        }"#;
        let cleaned = strip_jsonc_comments_and_trailing_commas(raw);
        assert!(cleaned.contains("café-🚀"));
        assert!(cleaned.contains("halo — dunia 日本語"));
        let parsed = parse_servers_json(raw).unwrap();
        assert_eq!(parsed[0].name, "café-🚀");
        assert_eq!(parsed[0].route_path, "/cafe/mcp");
    }
}
