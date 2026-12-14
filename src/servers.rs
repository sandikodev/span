//! `servers.json` handling: parse/validate the file supergateway
//! consumes, plus the starter file Span generates on first run.

use crate::config::default_app_dir;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerEndpoint {
    pub name: String,
    pub route_path: String,
    pub transport: String,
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
