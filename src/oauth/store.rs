use crate::config::write_secret_file;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const ACCESS_TTL_SECS: u64 = 24 * 60 * 60;
const REFRESH_TTL_SECS: u64 = 30 * 24 * 60 * 60;
pub const MAX_REFRESH_AGE_SECS: u64 = 6 * REFRESH_TTL_SECS;
const CODE_TTL_SECS: u64 = 5 * 60;
pub(crate) const MAX_CLIENTS: usize = 64;
const MAX_CLIENT_REDIRECT_URIS: usize = 16;
const MAX_CLIENT_NAME_CHARS: usize = 128;
pub(crate) const MIN_PASSCODE_CHARS: usize = 8;
const PASSCODE_LOCK_SECS: u64 = 60;
const MAX_PASSCODE_FILE_BYTES: u64 = 4096;

#[derive(Debug, Clone)]
pub struct CsrfBinding {
    pub expires_at: u64,
    pub client_id: String,
    pub redirect_uri: String,
    pub code_challenge: String,
    pub code_challenge_method: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OAuthClient {
    pub client_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret_expires_at: Option<u64>,
    pub client_id_issued_at: u64,
    pub client_name: String,
    pub redirect_uris: Vec<String>,
    pub grant_types: Vec<String>,
    pub response_types: Vec<String>,
    pub token_endpoint_auth_method: String,
}

#[derive(Debug, Clone)]
pub struct PasscodeAttempt {
    pub locked_until: u64,
}

#[derive(Debug, Clone)]
pub struct AuthCodeRecord {
    pub client_id: String,
    pub redirect_uri: String,
    pub scope: String,
    pub code_challenge: String,
    pub expires_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenRecord {
    pub client_id: String,
    pub scope: String,
    pub expires_at: u64,
    #[serde(default)]
    pub issued_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct PersistedState {
    clients: HashMap<String, OAuthClient>,
    access_tokens: HashMap<String, TokenRecord>,
    refresh_tokens: HashMap<String, TokenRecord>,
}

pub struct OAuthStore {
    state_dir: PathBuf,
    passcode: String,
    clients: HashMap<String, OAuthClient>,
    codes: HashMap<String, AuthCodeRecord>,
    csrf: HashMap<String, CsrfBinding>,
    access_tokens: HashMap<String, TokenRecord>,
    refresh_tokens: HashMap<String, TokenRecord>,
    passcode_attempts: HashMap<String, PasscodeAttempt>,
}

impl OAuthStore {
    /// Move a corrupt state file aside (unique name; 0600 attempted,
    /// outcome reported in the error) and build
    /// the loud error. The backup claim in the message is honest: it
    /// reports the rename result instead of asserting success.
    fn corrupt_state_error(state_path: &Path, parse_err: serde_json::Error) -> String {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let backup = state_path.with_extension(format!(
            "json.corrupt-{}-{}-{nanos}",
            now_secs(),
            std::process::id()
        ));
        match fs::rename(state_path, &backup) {
            Ok(()) => {
                let chmod_note = {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        match fs::set_permissions(&backup, fs::Permissions::from_mode(0o600)) {
                            Ok(()) => String::new(),
                            Err(e) => {
                                format!("; backup permissions could not be tightened: {e}")
                            }
                        }
                    }
                    #[cfg(not(unix))]
                    {
                        String::new()
                    }
                };
                format!(
                    "corrupt OAuth state {} (backed up to {}{}; restore it manually to recover clients/tokens): {parse_err}",
                    state_path.display(),
                    backup.display(),
                    chmod_note
                )
            }
            Err(rename_err) => format!(
                "corrupt OAuth state {} (backup to {} FAILED: {rename_err}; original file left in place): {parse_err}",
                state_path.display(),
                backup.display()
            ),
        }
    }

    /// Load the passcode like the internal key (Ep4 pattern): refuse
    /// symlinks, generate only on missing/blank, propagate other IO
    /// errors instead of silently rotating the passcode (which would
    /// leave previously issued tokens unexpectedly valid/invalid).
    /// Intentional divergence from the key loader: passcode content
    /// rules stay trim-only apart from the length floor (hand-written
    /// passphrases with interior spaces/non-ASCII remain accepted);
    /// a non-blank passcode must be at least `MIN_PASSCODE_CHARS`
    /// trimmed characters (`>= 8`). Only the file-handling guarantees
    /// (symlink/bounds/mode) are shared with the key loader. This
    /// floor applies in this built-in loader only.
    fn load_or_generate_passcode(path: &Path) -> Result<String, String> {
        let generate = |path: &Path| -> Result<String, String> {
            let fresh = generate_passcode();
            write_secret_file(path, &format!("{fresh}\n"))
                .map_err(|e| format!("write passcode: {e}"))?;
            Ok(fresh)
        };
        let meta = match fs::symlink_metadata(path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return generate(path),
            Err(e) => return Err(format!("stat passcode {}: {e}", path.display())),
        };
        if meta.file_type().is_symlink() {
            return Err(format!(
                "passcode file {} is a symlink; refusing to follow it",
                path.display()
            ));
        }
        if !meta.is_file() {
            return Err(format!(
                "passcode file {} is not a regular file",
                path.display()
            ));
        }
        let mut file =
            fs::File::open(path).map_err(|e| format!("open passcode {}: {e}", path.display()))?;
        let handle_meta = file
            .metadata()
            .map_err(|e| format!("stat passcode {}: {e}", path.display()))?;
        if !handle_meta.is_file() {
            return Err(format!(
                "passcode file {} is not a regular file",
                path.display()
            ));
        }
        let mut buf = Vec::new();
        {
            use std::io::Read as _;
            file.by_ref()
                .take(MAX_PASSCODE_FILE_BYTES + 1)
                .read_to_end(&mut buf)
                .map_err(|e| format!("read passcode {}: {e}", path.display()))?;
        }
        if buf.len() as u64 > MAX_PASSCODE_FILE_BYTES {
            return Err(format!(
                "passcode file {} exceeds {MAX_PASSCODE_FILE_BYTES} bytes limit",
                path.display()
            ));
        }
        let existing = String::from_utf8(buf)
            .map_err(|e| format!("passcode {} is not valid UTF-8: {e}", path.display()))?;
        let trimmed = existing.trim();
        if trimmed.is_empty() {
            return generate(path);
        }
        // Length floor before any chmod: a too-short file must be
        // left byte- and mode-untouched so the owner can inspect and
        // fix it in place.
        let trimmed_chars = trimmed.chars().count();
        if trimmed_chars < MIN_PASSCODE_CHARS {
            return Err(format!(
                "passcode file {} is too short ({trimmed_chars} chars, minimum {MIN_PASSCODE_CHARS} chars); write a longer passcode keeping the file 0600 or delete the file and restart to generate a new one",
                path.display()
            ));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if handle_meta.permissions().mode() & 0o077 != 0 {
                file.set_permissions(fs::Permissions::from_mode(0o600))
                    .map_err(|e| format!("chmod passcode {}: {e}", path.display()))?;
            }
            // Unconditional post-read verify, same as the key loader:
            // a file loosened (or in any non-0600 mode) during/before
            // the read must not be accepted as a 0600 secret.
            let after = file
                .metadata()
                .map_err(|e| format!("stat passcode {}: {e}", path.display()))?;
            if after.permissions().mode() & 0o777 != 0o600 {
                return Err(format!(
                    "passcode file {} permissions {:o} could not be tightened to 0600",
                    path.display(),
                    after.permissions().mode() & 0o777
                ));
            }
        }
        Ok(trimmed.to_string())
    }

    pub fn load_or_init(state_dir: &Path) -> Result<Self, String> {
        fs::create_dir_all(state_dir)
            .map_err(|e| format!("create oauth dir {}: {e}", state_dir.display()))?;

        // State first: a corrupt state file must fail loudly BEFORE
        // any passcode generation/rotation can happen (Ep6b).
        let state_path = state_dir.join("oauth-state.json");
        let mut persisted: PersistedState = match fs::read_to_string(&state_path) {
            Ok(text) => match serde_json::from_str(&text) {
                Ok(parsed) => parsed,
                Err(parse_err) => {
                    return Err(Self::corrupt_state_error(&state_path, parse_err));
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => PersistedState::default(),
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
                return Err(Self::corrupt_state_error(
                    &state_path,
                    // std::io::Error does not implement serde::de::Error with a
                    // useful display of the kind; surface kind text directly.
                    serde_json::Error::io(e),
                ));
            }
            Err(e) => return Err(format!("read OAuth state {}: {e}", state_path.display())),
        };

        let now = now_secs();
        persisted.access_tokens.retain(|_, v| v.expires_at > now);
        persisted.refresh_tokens.retain(|_, v| v.expires_at > now);
        // Materialize legacy refresh records (pre-Ep3b files have no
        // `issued_at`) with their effective issued time so the absolute
        // lifetime cap has a stable anchor. Refresh records only.
        for record in persisted.refresh_tokens.values_mut() {
            if record.issued_at == 0 {
                let effective = effective_issued_at(record);
                record.issued_at = effective;
            }
        }

        let passcode_path = state_dir.join(".oauth-passcode");
        let passcode = Self::load_or_generate_passcode(&passcode_path)?;

        Ok(Self {
            state_dir: state_dir.to_path_buf(),
            passcode,
            clients: persisted.clients,
            codes: HashMap::new(),
            csrf: HashMap::new(),
            access_tokens: persisted.access_tokens,
            refresh_tokens: persisted.refresh_tokens,
            passcode_attempts: HashMap::new(),
        })
    }

    pub fn passcode(&self) -> &str {
        &self.passcode
    }

    pub fn passcode_file(&self) -> PathBuf {
        self.state_dir.join(".oauth-passcode")
    }

    pub fn regenerate_passcode(&mut self) -> Result<String, String> {
        let fresh = generate_passcode();
        write_secret_file(&self.passcode_file(), &format!("{fresh}\n"))
            .map_err(|e| format!("write passcode: {e}"))?;
        self.passcode = fresh.clone();
        self.codes.clear();
        self.csrf.clear();
        self.access_tokens.clear();
        self.refresh_tokens.clear();
        self.passcode_attempts.clear();
        self.save()?;
        Ok(fresh)
    }

    pub fn register_client(
        &mut self,
        client_name: String,
        redirect_uris: Vec<String>,
        grant_types: Vec<String>,
        response_types: Vec<String>,
        auth_method: String,
    ) -> Result<OAuthClient, String> {
        if redirect_uris.is_empty() {
            return Err("redirect_uris required".into());
        }
        if redirect_uris.len() > MAX_CLIENT_REDIRECT_URIS {
            return Err(format!(
                "too many redirect_uris (max {MAX_CLIENT_REDIRECT_URIS}); registration rejected"
            ));
        }
        if client_name.chars().count() > MAX_CLIENT_NAME_CHARS {
            return Err(format!(
                "client_name too long (max {MAX_CLIENT_NAME_CHARS} chars); registration rejected"
            ));
        }
        for uri in &redirect_uris {
            validate_redirect_uri(uri)?;
        }
        if self.clients.len() >= MAX_CLIENTS {
            return Err(format!(
                "client limit reached (max {MAX_CLIENTS} clients); existing clients are unchanged — remove a stale client from oauth-state.json on this device to register another"
            ));
        }
        let client_id = format!("sg_{}", random_token(16));
        let client_secret = if auth_method == "none" {
            None
        } else {
            Some(random_token(24))
        };
        let client = OAuthClient {
            client_id: client_id.clone(),
            client_secret_expires_at: client_secret.as_ref().map(|_| 0),
            client_secret,
            client_id_issued_at: now_secs(),
            client_name,
            redirect_uris,
            grant_types,
            response_types,
            token_endpoint_auth_method: auth_method,
        };
        self.clients.insert(client_id, client.clone());
        self.save()?;
        Ok(client)
    }

    pub fn get_client(&self, client_id: &str) -> Option<&OAuthClient> {
        self.clients.get(client_id)
    }

    pub fn issue_csrf(
        &mut self,
        client_id: &str,
        redirect_uri: &str,
        code_challenge: &str,
        code_challenge_method: &str,
    ) -> String {
        let now = now_secs();
        self.csrf.retain(|_, b| b.expires_at > now);
        let tok = random_token(16);
        self.csrf.insert(
            tok.clone(),
            CsrfBinding {
                expires_at: now.saturating_add(CODE_TTL_SECS),
                client_id: client_id.to_string(),
                redirect_uri: redirect_uri.to_string(),
                code_challenge: code_challenge.to_string(),
                code_challenge_method: code_challenge_method.to_string(),
            },
        );
        tok
    }

    pub fn consume_csrf(
        &mut self,
        token: &str,
        client_id: &str,
        redirect_uri: &str,
        code_challenge: &str,
        code_challenge_method: &str,
    ) -> bool {
        let now = now_secs();
        self.csrf.remove(token).is_some_and(|b| {
            b.expires_at > now
                && b.client_id == client_id
                && b.redirect_uri == redirect_uri
                && b.code_challenge == code_challenge
                && b.code_challenge_method == code_challenge_method
        })
    }

    pub fn verify_passcode(&self, candidate: &str) -> bool {
        safe_eq(candidate.trim(), &self.passcode)
    }

    /// Whether a passcode attempt is allowed for `key` (the client_id
    /// at the proxy call site; no peer-IP or forwarded-header input).
    /// Attempts are in-memory only and are not persisted. No prune/cap
    /// is applied: keys are recorded only post-CSRF for registered
    /// clients, so cardinality is bounded by the client cap (<= 64)
    /// by construction.
    pub fn passcode_attempt_allowed(&self, key: &str) -> bool {
        match self.passcode_attempts.get(key) {
            None => true,
            Some(attempt) => attempt.locked_until <= now_secs(),
        }
    }

    pub fn record_passcode_failure(&mut self, key: &str) {
        let locked_until = now_secs().saturating_add(PASSCODE_LOCK_SECS);
        self.passcode_attempts
            .insert(key.to_string(), PasscodeAttempt { locked_until });
    }

    pub fn clear_passcode_failures(&mut self, key: &str) {
        self.passcode_attempts.remove(key);
    }

    pub fn issue_code(
        &mut self,
        client_id: String,
        redirect_uri: String,
        scope: String,
        code_challenge: String,
    ) -> String {
        let now = now_secs();
        self.codes.retain(|_, rec| rec.expires_at > now);
        let code = random_token(24);
        self.codes.insert(
            code.clone(),
            AuthCodeRecord {
                client_id,
                redirect_uri,
                scope,
                code_challenge,
                expires_at: now.saturating_add(CODE_TTL_SECS),
            },
        );
        code
    }

    pub fn exchange_code(
        &mut self,
        client_id: &str,
        client_secret: Option<&str>,
        code: &str,
        redirect_uri: &str,
        code_verifier: &str,
    ) -> Result<(String, String, u64, String), (&'static str, &'static str)> {
        self.verify_client_credentials(client_id, client_secret)?;
        let record = self
            .codes
            .remove(code)
            .ok_or(("invalid_grant", "unknown or expired authorization code"))?;
        if record.expires_at <= now_secs()
            || record.client_id != client_id
            || record.redirect_uri != redirect_uri
        {
            return Err(("invalid_grant", "authorization code mismatch or expired"));
        }
        if code_verifier.is_empty() || pkce_s256(code_verifier) != record.code_challenge {
            return Err(("invalid_grant", "PKCE verification failed"));
        }

        let access = random_token(32);
        let refresh = random_token(32);
        let now = now_secs();
        self.access_tokens.insert(
            access.clone(),
            TokenRecord {
                client_id: client_id.to_string(),
                scope: record.scope.clone(),
                expires_at: now.saturating_add(ACCESS_TTL_SECS),
                issued_at: now,
            },
        );
        self.refresh_tokens.insert(
            refresh.clone(),
            TokenRecord {
                client_id: client_id.to_string(),
                scope: record.scope.clone(),
                expires_at: now.saturating_add(REFRESH_TTL_SECS),
                issued_at: now,
            },
        );
        let _ = self.save();
        Ok((access, refresh, ACCESS_TTL_SECS, record.scope))
    }

    pub fn exchange_refresh(
        &mut self,
        client_id: &str,
        client_secret: Option<&str>,
        refresh_token: &str,
    ) -> Result<(String, String, u64, String), (&'static str, &'static str)> {
        self.verify_client_credentials(client_id, client_secret)?;
        let record = self
            .refresh_tokens
            .get(refresh_token)
            .cloned()
            .ok_or(("invalid_grant", "unknown refresh token"))?;
        // Single `now` sample drives the expiry check, the absolute-lifetime
        // cap check, the sliding extension, and the new access token.
        let now = now_secs();
        if record.expires_at <= now || record.client_id != client_id {
            return Err(("invalid_grant", "refresh token expired or client mismatch"));
        }
        let effective = effective_issued_at(&record);
        let deadline = effective.saturating_add(MAX_REFRESH_AGE_SECS);
        if now >= deadline {
            self.refresh_tokens.remove(refresh_token);
            let _ = self.save();
            return Err((
                "invalid_grant",
                "refresh token exceeded maximum lifetime; re-authorize",
            ));
        }
        if let Some(stored) = self.refresh_tokens.get_mut(refresh_token) {
            stored.expires_at = (now.saturating_add(REFRESH_TTL_SECS)).min(deadline);
            stored.issued_at = effective;
        }
        let access = random_token(32);
        let access_expires_at = now.saturating_add(ACCESS_TTL_SECS).min(deadline);
        self.access_tokens.insert(
            access.clone(),
            TokenRecord {
                client_id: client_id.to_string(),
                scope: record.scope.clone(),
                expires_at: access_expires_at,
                issued_at: now,
            },
        );
        let _ = self.save();
        Ok((
            access,
            refresh_token.to_string(),
            access_expires_at.saturating_sub(now),
            record.scope,
        ))
    }

    pub fn validate_access_token(&mut self, token: &str) -> bool {
        let now = now_secs();
        match self.access_tokens.get(token) {
            Some(rec) if rec.expires_at > now => true,
            Some(_) => {
                self.access_tokens.remove(token);
                false
            }
            None => false,
        }
    }

    fn verify_client_credentials(
        &self,
        client_id: &str,
        client_secret: Option<&str>,
    ) -> Result<(), (&'static str, &'static str)> {
        let client = self
            .clients
            .get(client_id)
            .ok_or(("invalid_client", "unknown client_id"))?;
        if let Some(expected) = &client.client_secret {
            let got = client_secret.unwrap_or("");
            if !safe_eq(got, expected) {
                return Err(("invalid_client", "invalid client_secret"));
            }
        }
        Ok(())
    }

    fn save(&self) -> Result<(), String> {
        let payload = PersistedState {
            clients: self.clients.clone(),
            access_tokens: self.access_tokens.clone(),
            refresh_tokens: self.refresh_tokens.clone(),
        };
        let encoded =
            serde_json::to_string_pretty(&payload).map_err(|e| format!("serialize oauth: {e}"))?;
        write_secret_file(&self.state_dir.join("oauth-state.json"), &encoded)
            .map_err(|e| format!("write oauth-state: {e}"))
    }
}

/// Effective issue time of a token record. Legacy records persisted before
/// `issued_at` existed carry `issued_at == 0`; their issue time is derived
/// as `expires_at - REFRESH_TTL_SECS` (saturating), so they keep their
/// remaining sliding window instead of dying at upgrade.
fn effective_issued_at(record: &TokenRecord) -> u64 {
    if record.issued_at == 0 {
        record.expires_at.saturating_sub(REFRESH_TTL_SECS)
    } else {
        record.issued_at
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefreshLifetimeSummary {
    pub total: usize,
    pub legacy_count: usize,
    pub nearest_deadline: Option<u64>,
}

/// Aggregate refresh-token lifetimes only — counts and the nearest absolute
/// deadline (`effective_issued_at + MAX_REFRESH_AGE_SECS`). Never tokens
/// or client ids. `now` is accepted for call-site symmetry; the nearest
/// deadline is a min over all records regardless of `now`.
pub fn summarize_refresh_lifetimes(
    records: &HashMap<String, TokenRecord>,
    _now: u64,
) -> RefreshLifetimeSummary {
    RefreshLifetimeSummary {
        total: records.len(),
        legacy_count: records.values().filter(|r| r.issued_at == 0).count(),
        nearest_deadline: records
            .values()
            .map(|r| effective_issued_at(r).saturating_add(MAX_REFRESH_AGE_SECS))
            .min(),
    }
}

/// Read-only lifetime summary from `<dir>/oauth-state.json`: no pruning, no
/// mutation, no writes. Records read raw from disk still count as legacy
/// when `issued_at == 0` (unlike in-memory records materialized on load).
/// `None` when the file is missing/unparseable or holds no refresh tokens.
pub fn refresh_lifetime_summary_from_dir(dir: &Path) -> Option<RefreshLifetimeSummary> {
    let text = fs::read_to_string(dir.join("oauth-state.json")).ok()?;
    let persisted: PersistedState = serde_json::from_str(&text).ok()?;
    if persisted.refresh_tokens.is_empty() {
        return None;
    }
    Some(summarize_refresh_lifetimes(
        &persisted.refresh_tokens,
        now_secs(),
    ))
}

/// Trimmed character count of `<dir>/.oauth-passcode`, read raw and
/// bounded (`MAX_PASSCODE_FILE_BYTES` + 1 via the opened handle).
/// Length only — the passcode content is never returned. `None` when
/// the file is missing, is a symlink/non-regular file, is oversized,
/// unreadable, or not valid UTF-8 (the loader reports those loudly;
/// doctor simply omits its passcode-length item).
pub(crate) fn passcode_info_from_dir(dir: &Path) -> Option<usize> {
    use std::io::Read as _;
    let path = dir.join(".oauth-passcode");
    let meta = fs::symlink_metadata(&path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    let mut file = fs::File::open(&path).ok()?;
    let handle_meta = file.metadata().ok()?;
    if !handle_meta.is_file() {
        return None;
    }
    let mut buf = Vec::new();
    file.by_ref()
        .take(MAX_PASSCODE_FILE_BYTES + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() as u64 > MAX_PASSCODE_FILE_BYTES {
        return None;
    }
    let text = String::from_utf8(buf).ok()?;
    Some(text.trim().chars().count())
}

/// Registered-client count from a raw read of `<dir>/oauth-state.json`
/// (aggregate only — no client ids or secrets). `None` when the file
/// is missing or unparseable (the load path handles that loudly).
pub(crate) fn client_count_from_dir(dir: &Path) -> Option<usize> {
    let text = fs::read_to_string(dir.join("oauth-state.json")).ok()?;
    let persisted: PersistedState = serde_json::from_str(&text).ok()?;
    Some(persisted.clients.len())
}

pub fn validate_redirect_uri(uri: &str) -> Result<(), String> {
    if uri.is_empty() || uri.len() > 2048 || uri.chars().any(|c| c.is_control()) {
        return Err("redirect_uri contains invalid characters or length".into());
    }
    let Some((scheme, rest)) = uri.split_once("://") else {
        return Err("redirect_uri must include scheme://".into());
    };
    let lower = scheme.to_ascii_lowercase();
    if matches!(lower.as_str(), "javascript" | "data" | "vbscript" | "file") {
        return Err("forbidden redirect_uri scheme".into());
    }
    if lower == "http" {
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        let host = authority
            .strip_prefix('[')
            .and_then(|s| s.split(']').next())
            .unwrap_or_else(|| authority.split(':').next().unwrap_or(""));
        if !matches!(host, "127.0.0.1" | "localhost" | "::1") {
            return Err("http redirect_uri is only allowed for loopback hosts".into());
        }
    } else if lower != "https"
        && (!lower
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
            || rest.is_empty())
    {
        return Err("invalid redirect_uri scheme".into());
    }
    Ok(())
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn random_token(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    rand::thread_rng().fill_bytes(&mut buf);
    URL_SAFE_NO_PAD.encode(buf)
}

pub fn generate_passcode() -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789";
    let mut raw = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut raw);
    raw.iter()
        .map(|b| ALPHABET[(*b as usize) % ALPHABET.len()] as char)
        .collect()
}

pub fn pkce_s256(verifier: &str) -> String {
    let digest = Sha256::digest(verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(digest)
}

pub fn safe_eq(a: &str, b: &str) -> bool {
    let ba = a.as_bytes();
    let bb = b.as_bytes();
    if ba.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ba.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    // Full code-exchange fixture: returns (dir, store, client, access, refresh).
    // `unique` keeps temp dirs apart so tests can run in parallel.
    fn store_with_refresh_token(
        unique: &str,
    ) -> (PathBuf, OAuthStore, OAuthClient, String, String) {
        let dir = std::env::temp_dir().join(format!(
            "sg-tray-oauth-store-refresh-{unique}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let mut store = OAuthStore::load_or_init(&dir).unwrap();
        let client = store
            .register_client(
                "test".into(),
                vec!["https://example.com/cb".into()],
                vec!["authorization_code".into()],
                vec!["code".into()],
                "none".into(),
            )
            .unwrap();
        let verifier = "verifier-secret-value-1234567890";
        let code = store.issue_code(
            client.client_id.clone(),
            "https://example.com/cb".into(),
            "mcp:tools".into(),
            pkce_s256(verifier),
        );
        let (access, refresh, _, _) = store
            .exchange_code(
                &client.client_id,
                None,
                &code,
                "https://example.com/cb",
                verifier,
            )
            .unwrap();
        (dir, store, client, access, refresh)
    }

    #[test]
    fn test_load_or_init_rejects_corrupt_state_with_backup() {
        let dir = std::env::temp_dir().join(format!("sg-tray-corrupt-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let state_path = dir.join("oauth-state.json");
        fs::write(&state_path, "{not json").unwrap();

        let err = match OAuthStore::load_or_init(&dir) {
            Ok(_) => panic!("corrupt oauth state must fail loudly, not silently reset"),
            Err(e) => e,
        };
        assert!(
            err.contains("corrupt"),
            "error must be diagnosable, got: {err}"
        );
        assert!(!state_path.exists(), "corrupt file must be moved aside");
        let backups: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with("oauth-state.json.corrupt-"))
            .collect();
        assert_eq!(backups.len(), 1, "exactly one backup expected: {backups:?}");
        assert_eq!(
            fs::read_to_string(dir.join(&backups[0])).unwrap(),
            "{not json",
            "backup must preserve the corrupt bytes for forensics"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_load_or_init_corrupt_state_does_not_rotate_passcode() {
        let dir =
            std::env::temp_dir().join(format!("sg-tray-corrupt-order-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("oauth-state.json"), "{not json").unwrap();

        assert!(OAuthStore::load_or_init(&dir).is_err());
        assert!(
            !dir.join(".oauth-passcode").exists(),
            "corrupt state must fail before any passcode generation"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_load_or_init_unreadable_passcode_fails_without_rotation() {
        let dir =
            std::env::temp_dir().join(format!("sg-tray-passcode-io-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let passcode_path = dir.join(".oauth-passcode");
        fs::write(&passcode_path, [0xff_u8, 0x41]).unwrap();

        assert!(
            OAuthStore::load_or_init(&dir).is_err(),
            "non-UTF8 passcode must fail loudly instead of rotating silently"
        );
        assert_eq!(
            fs::read(&passcode_path).unwrap(),
            vec![0xff_u8, 0x41],
            "passcode file must be untouched on load failure"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_load_or_init_corrupt_backup_names_are_unique() {
        let dir =
            std::env::temp_dir().join(format!("sg-tray-corrupt-uniq-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let state_path = dir.join("oauth-state.json");

        for _ in 0..2 {
            fs::write(&state_path, "{not json").unwrap();
            assert!(OAuthStore::load_or_init(&dir).is_err());
        }
        let backups: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with("oauth-state.json.corrupt-"))
            .collect();
        assert_eq!(
            backups.len(),
            2,
            "each corrupt load must keep its own backup: {backups:?}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_load_or_generate_passcode_oversized_rejected() {
        let dir =
            std::env::temp_dir().join(format!("sg-tray-passcode-big-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let passcode_path = dir.join(".oauth-passcode");
        fs::write(&passcode_path, "a".repeat(8192)).unwrap();

        assert!(
            OAuthStore::load_or_init(&dir).is_err(),
            "oversized passcode file must be rejected, not read unbounded"
        );
        assert_eq!(fs::read_to_string(&passcode_path).unwrap().len(), 8192);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_load_or_generate_passcode_directory_fails_loud() {
        let dir =
            std::env::temp_dir().join(format!("sg-tray-passcode-dir-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join(".oauth-passcode")).unwrap();

        assert!(
            OAuthStore::load_or_init(&dir).is_err(),
            "directory at passcode path must fail loudly, never regenerate over it"
        );
        assert!(dir.join(".oauth-passcode").is_dir());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_load_or_generate_passcode_mode_is_verified_after_load() {
        let dir =
            std::env::temp_dir().join(format!("sg-tray-passcode-mode-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let passcode_path = dir.join(".oauth-passcode");
        fs::write(&passcode_path, "correct-horse-passcode\n").unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // 0400: owner-only but not exactly 0600 — the loader must
            // verify the exact mode after load, not just skip chmod.
            fs::set_permissions(&passcode_path, fs::Permissions::from_mode(0o400)).unwrap();
            assert!(
                OAuthStore::load_or_init(&dir).is_err(),
                "non-0600 passcode mode must fail the post-load verify"
            );
            // 0644: loose mode is tightened to 0600 and loads fine.
            fs::set_permissions(&passcode_path, fs::Permissions::from_mode(0o644)).unwrap();
            let store = OAuthStore::load_or_init(&dir).unwrap();
            assert_eq!(store.passcode(), "correct-horse-passcode");
            assert_eq!(
                fs::metadata(&passcode_path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_register_client_does_not_evict_at_cap() {
        let dir = std::env::temp_dir().join(format!("sg-tray-dcr-cap-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut store = OAuthStore::load_or_init(&dir).unwrap();
        let first = store
            .register_client(
                "first".into(),
                vec!["https://example.com/cb".into()],
                vec!["authorization_code".into()],
                vec!["code".into()],
                "none".into(),
            )
            .unwrap();
        for i in 1..MAX_CLIENTS {
            store
                .register_client(
                    format!("client-{i}"),
                    vec!["https://example.com/cb".into()],
                    vec!["authorization_code".into()],
                    vec!["code".into()],
                    "none".into(),
                )
                .unwrap();
        }
        let overflow = store.register_client(
            "overflow".into(),
            vec!["https://example.com/cb".into()],
            vec!["authorization_code".into()],
            vec!["code".into()],
            "none".into(),
        );
        assert!(
            overflow.is_err(),
            "registration beyond cap must be rejected"
        );
        assert!(
            store.get_client(&first.client_id).is_some(),
            "oldest legitimate client must NOT be evicted by unauthenticated registrations"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_register_client_bounds_metadata() {
        let dir =
            std::env::temp_dir().join(format!("sg-tray-dcr-bounds-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut store = OAuthStore::load_or_init(&dir).unwrap();
        let many_redirects: Vec<String> = (0..17)
            .map(|i| format!("https://example.com/cb{i}"))
            .collect();
        assert!(
            store
                .register_client(
                    "greedy".into(),
                    many_redirects,
                    vec!["authorization_code".into()],
                    vec!["code".into()],
                    "none".into(),
                )
                .is_err()
        );
        assert!(
            store
                .register_client(
                    "x".repeat(129),
                    vec!["https://example.com/cb".into()],
                    vec!["authorization_code".into()],
                    vec!["code".into()],
                    "none".into(),
                )
                .is_err()
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_passcode_throttle_locks_then_expires() {
        let dir =
            std::env::temp_dir().join(format!("sg-tray-throttle-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut store = OAuthStore::load_or_init(&dir).unwrap();
        assert!(store.passcode_attempt_allowed("1.2.3.4|client"));
        store.record_passcode_failure("1.2.3.4|client");
        assert!(!store.passcode_attempt_allowed("1.2.3.4|client"));
        // Other keys unaffected.
        assert!(store.passcode_attempt_allowed("5.6.7.8|client"));
        // After the lock window passes (backdated), allowed again.
        if let Some(attempt) = store.passcode_attempts.get_mut("1.2.3.4|client") {
            attempt.locked_until = 0;
        }
        assert!(store.passcode_attempt_allowed("1.2.3.4|client"));
        store.clear_passcode_failures("1.2.3.4|client");
        assert!(store.passcode_attempt_allowed("1.2.3.4|client"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_load_or_init_rejects_short_passcode() {
        let dir =
            std::env::temp_dir().join(format!("sg-tray-shortpass-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let passcode_path = dir.join(".oauth-passcode");
        fs::write(&passcode_path, "abc\n").unwrap();
        let err = match OAuthStore::load_or_init(&dir) {
            Ok(_) => panic!("short passcode must fail loudly"),
            Err(e) => e,
        };
        assert!(err.contains("too short"), "got: {err}");
        assert_eq!(fs::read_to_string(&passcode_path).unwrap(), "abc\n");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_regenerate_passcode_revokes_all_active_tokens() {
        let dir = std::env::temp_dir().join(format!("sg-tray-oauth-store-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut store = OAuthStore::load_or_init(&dir).unwrap();
        let initial_pass = store.passcode().to_string();
        assert!(store.verify_passcode(&initial_pass));

        let client = store
            .register_client(
                "test".into(),
                vec!["https://example.com/cb".into()],
                vec!["authorization_code".into()],
                vec!["code".into()],
                "none".into(),
            )
            .unwrap();
        let verifier = "verifier-secret-value-1234567890";
        let code = store.issue_code(
            client.client_id.clone(),
            "https://example.com/cb".into(),
            "mcp:tools".into(),
            pkce_s256(verifier),
        );
        let (access, refresh, _, _) = store
            .exchange_code(
                &client.client_id,
                None,
                &code,
                "https://example.com/cb",
                verifier,
            )
            .unwrap();
        assert!(store.validate_access_token(&access));

        let new_pass = store.regenerate_passcode().unwrap();
        assert_ne!(new_pass, initial_pass);
        assert!(!store.validate_access_token(&access));
        assert!(
            store
                .exchange_refresh(&client.client_id, None, &refresh)
                .is_err()
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_validate_redirect_uri_rejects_crlf_and_unsafe_schemes() {
        assert!(
            validate_redirect_uri("https://chatgpt.com/connector_platform_oauth_redirect").is_ok()
        );
        assert!(validate_redirect_uri("http://127.0.0.1:8080/cb").is_ok());
        assert!(validate_redirect_uri("https://example.com/cb\r\nX-Inject: 1").is_err());
        assert!(validate_redirect_uri("javascript:alert(1)").is_err());
        assert!(validate_redirect_uri("http://evil.example.com/cb").is_err());
    }

    #[test]
    fn test_refresh_access_token_clamped_to_absolute_deadline() {
        let (dir, _store, client, _access, refresh) = store_with_refresh_token("access-clamp");
        let max_age = 6 * REFRESH_TTL_SECS;
        let now = now_secs();
        let issued = now - max_age + 3600;
        reseed_refresh_record(&dir, &refresh, |rec| {
            rec["issued_at"] = issued.into();
            rec["expires_at"] = (now + 86_400).into();
        });
        let mut store = OAuthStore::load_or_init(&dir).unwrap();

        let (new_access, returned, _exp, _scope) = store
            .exchange_refresh(&client.client_id, None, &refresh)
            .expect("refresh one hour before the absolute deadline must succeed");
        assert_eq!(returned, refresh);
        let record = store
            .access_tokens
            .get(&new_access)
            .expect("new access token must be stored");
        let deadline = issued + max_age;
        assert!(
            record.expires_at <= deadline + 5 && record.expires_at > deadline - 5,
            "access expiry {} must clamp to absolute deadline {} (not now+24h {})",
            record.expires_at,
            deadline,
            now + ACCESS_TTL_SECS
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_refresh_expires_in_reports_actual_remaining_near_deadline() {
        let (dir, _store, client, _access, refresh) =
            store_with_refresh_token("expires-in-remaining");
        let max_age = 6 * REFRESH_TTL_SECS;
        let now = now_secs();
        let issued = now - max_age + 60;
        reseed_refresh_record(&dir, &refresh, |rec| {
            rec["issued_at"] = issued.into();
            rec["expires_at"] = (now + 86_400).into();
        });
        let mut store = OAuthStore::load_or_init(&dir).unwrap();

        let (_access, _returned, expires_in, _scope) = store
            .exchange_refresh(&client.client_id, None, &refresh)
            .expect("refresh 60s before the absolute deadline must succeed");
        assert!(
            expires_in <= 65 && expires_in > 50,
            "expires_in must report actual remaining seconds (~60), got {expires_in}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_refresh_extends_expiry() {
        let (dir, mut store, client, access, refresh) = store_with_refresh_token("extends-expiry");
        // Backdate the stored refresh record to expire in 60s, as if this
        // token had already been alive for almost its whole lifetime.
        let backdated = now_secs() + 60;
        store.refresh_tokens.get_mut(&refresh).unwrap().expires_at = backdated;

        let before = now_secs();
        let (new_access, new_refresh, expires_in, scope) = store
            .exchange_refresh(&client.client_id, None, &refresh)
            .unwrap();

        // Persistent linking: same refresh token string, fresh access token
        // carrying the record's scope.
        assert_eq!(new_refresh, refresh);
        assert_ne!(new_access, access);
        assert!(store.validate_access_token(&new_access));
        assert_eq!(expires_in, ACCESS_TTL_SECS);
        assert_eq!(scope, "mcp:tools");

        // Expiry extended to approximately now + REFRESH_TTL_SECS.
        let stored_expiry = store.refresh_tokens.get(&refresh).unwrap().expires_at;
        assert!(
            stored_expiry > backdated,
            "refresh expiry must be extended past backdated {backdated}, got {stored_expiry}"
        );
        assert!(
            stored_expiry >= before + REFRESH_TTL_SECS - 5,
            "refresh expiry {stored_expiry} must be >= now+REFRESH_TTL_SECS (minus tolerance)"
        );
        assert!(
            stored_expiry <= now_secs() + REFRESH_TTL_SECS + 5,
            "refresh expiry {stored_expiry} must be <= now+REFRESH_TTL_SECS (plus tolerance)"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_refresh_expired_still_rejected() {
        let (dir, mut store, client, _access, refresh) =
            store_with_refresh_token("expired-still-rejected");
        store.refresh_tokens.get_mut(&refresh).unwrap().expires_at = now_secs() - 1;
        assert!(
            store
                .exchange_refresh(&client.client_id, None, &refresh)
                .is_err()
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_refresh_unknown_still_rejected() {
        let (dir, mut store, client, _access, _refresh) =
            store_with_refresh_token("unknown-still-rejected");
        assert!(
            store
                .exchange_refresh(&client.client_id, None, "garbage-token-not-issued")
                .is_err()
        );
        let _ = fs::remove_dir_all(&dir);
    }

    // Rewrite one persisted refresh record in oauth-state.json via raw JSON
    // so time-travel cases compile against the pre-Ep3b TokenRecord (unknown
    // `issued_at` is ignored on base) and fail by assertion, not by compile.
    fn reseed_refresh_record<F>(dir: &Path, refresh: &str, mutate: F)
    where
        F: Fn(&mut serde_json::Value),
    {
        let path = dir.join("oauth-state.json");
        let text = fs::read_to_string(&path).unwrap();
        let mut value: serde_json::Value = serde_json::from_str(&text).unwrap();
        let record = value
            .get_mut("refresh_tokens")
            .and_then(|tokens| tokens.get_mut(refresh))
            .expect("refresh record present in persisted state");
        mutate(record);
        let encoded = serde_json::to_string_pretty(&value).unwrap();
        fs::write(&path, encoded).unwrap();
    }

    fn persisted_refresh_issued_at(dir: &Path, refresh: &str) -> Option<u64> {
        let text = fs::read_to_string(dir.join("oauth-state.json")).unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        value
            .get("refresh_tokens")?
            .get(refresh)?
            .get("issued_at")?
            .as_u64()
    }

    #[test]
    fn test_refresh_rejects_beyond_maximum_lifetime() {
        let (dir, _store, client, _access, refresh) =
            store_with_refresh_token("cap-reject-beyond-max");
        // Ep3b MAX_REFRESH_AGE_SECS = 6 * REFRESH_TTL_SECS (180d), inlined so
        // this compiles on base and is RED by assertion, not by compile.
        let max_age = 6 * REFRESH_TTL_SECS;
        let now = now_secs();
        let seeded_issued_at = now - max_age - 60;
        reseed_refresh_record(&dir, &refresh, |rec| {
            rec["issued_at"] = seeded_issued_at.into();
            rec["expires_at"] = (now + 86_400).into();
        });
        let mut store = OAuthStore::load_or_init(&dir).unwrap();
        match store.exchange_refresh(&client.client_id, None, &refresh) {
            Err((code, description)) => {
                assert_eq!(code, "invalid_grant");
                assert!(
                    description.contains("maximum lifetime"),
                    "cap-reject description must mention maximum lifetime, got: {description}"
                );
            }
            Ok(_) => panic!("refresh beyond maximum lifetime must be rejected"),
        }
        assert!(
            !store.refresh_tokens.contains_key(&refresh),
            "cap-rejected refresh record must be removed from the store"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_refresh_clamps_expiry_at_maximum_lifetime() {
        let (dir, _store, client, _access, refresh) =
            store_with_refresh_token("cap-clamp-near-max");
        let max_age = 6 * REFRESH_TTL_SECS;
        let now = now_secs();
        let seeded_issued_at = now - max_age + 60;
        reseed_refresh_record(&dir, &refresh, |rec| {
            rec["issued_at"] = seeded_issued_at.into();
            rec["expires_at"] = (now + 86_400).into();
        });
        let mut store = OAuthStore::load_or_init(&dir).unwrap();
        let (new_access, new_refresh, _expires_in, _scope) = store
            .exchange_refresh(&client.client_id, None, &refresh)
            .expect("refresh just inside maximum lifetime must succeed");
        assert_eq!(new_refresh, refresh);
        assert!(store.validate_access_token(&new_access));
        let stored_expiry = store.refresh_tokens.get(&refresh).unwrap().expires_at;
        let deadline = seeded_issued_at + max_age;
        assert!(
            stored_expiry.abs_diff(deadline) <= 5,
            "clamped expiry {stored_expiry} must be approx issued_at+MAX {deadline} (±5s)"
        );
        assert_eq!(
            persisted_refresh_issued_at(&dir, &refresh),
            Some(seeded_issued_at),
            "issued_at must be preserved unchanged across sliding refresh"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_refresh_legacy_token_without_issued_at_still_works() {
        // Characterization: pre-Ep3b persisted records have no `issued_at`
        // key. They must keep refreshing (grace via effective issued_at),
        // never be mass-rejected at upgrade. Green on base and after Ep3b.
        let (dir, _store, client, _access, refresh) =
            store_with_refresh_token("legacy-grace-no-issued-at");
        reseed_refresh_record(&dir, &refresh, |rec| {
            rec.as_object_mut().unwrap().remove("issued_at");
        });
        let mut store = OAuthStore::load_or_init(&dir).unwrap();
        let (_new_access, new_refresh, _expires_in, _scope) = store
            .exchange_refresh(&client.client_id, None, &refresh)
            .expect("legacy refresh token must keep working after upgrade");
        assert_eq!(new_refresh, refresh);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_refresh_with_future_issued_at_still_succeeds() {
        let (dir, _store, client, _access, refresh) = store_with_refresh_token("future-issued-at");
        let now = now_secs();
        reseed_refresh_record(&dir, &refresh, |rec| {
            rec["issued_at"] = (now + 100_000).into();
            rec["expires_at"] = (now + 86_400).into();
        });
        let mut store = OAuthStore::load_or_init(&dir).unwrap();
        let (_new_access, new_refresh, _expires_in, _scope) = store
            .exchange_refresh(&client.client_id, None, &refresh)
            .expect("future issued_at must neither panic nor reject");
        assert_eq!(new_refresh, refresh);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_exchange_code_sets_issued_at_on_new_tokens() {
        // Field access: compile-red on base (no `issued_at` yet), green after
        // Ep3b. Both records minted by exchange_code are stamped with now.
        let before = now_secs();
        let (dir, store, _client, access, refresh) =
            store_with_refresh_token("exchange-sets-issued-at");
        let after = now_secs();
        let access_issued_at = store.access_tokens.get(&access).unwrap().issued_at;
        let refresh_issued_at = store.refresh_tokens.get(&refresh).unwrap().issued_at;
        assert!(
            (before..=after).contains(&access_issued_at),
            "access issued_at {access_issued_at} must be within [{before}, {after}]"
        );
        assert!(
            (before..=after).contains(&refresh_issued_at),
            "refresh issued_at {refresh_issued_at} must be within [{before}, {after}]"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_effective_issued_at_prefers_issued_at_and_derives_legacy() {
        let stamped = TokenRecord {
            client_id: "c".into(),
            scope: "s".into(),
            expires_at: 9_999_999,
            issued_at: 100,
        };
        assert_eq!(effective_issued_at(&stamped), 100);

        let legacy = TokenRecord {
            client_id: "c".into(),
            scope: "s".into(),
            expires_at: REFRESH_TTL_SECS + 123_456,
            issued_at: 0,
        };
        assert_eq!(effective_issued_at(&legacy), 123_456);

        // Saturating derivation: legacy expiry shorter than one
        // REFRESH_TTL_SECS derives 0 instead of underflowing.
        let short_legacy = TokenRecord {
            client_id: "c".into(),
            scope: "s".into(),
            expires_at: 10,
            issued_at: 0,
        };
        assert_eq!(effective_issued_at(&short_legacy), 0);
    }

    #[test]
    fn test_summarize_refresh_lifetimes_counts_legacy_and_nearest() {
        assert_eq!(MAX_REFRESH_AGE_SECS, 6 * REFRESH_TTL_SECS);
        let mut records: HashMap<String, TokenRecord> = HashMap::new();
        records.insert(
            "a".into(),
            TokenRecord {
                client_id: "c".into(),
                scope: "s".into(),
                expires_at: 50_000_000,
                issued_at: 1_000,
            },
        );
        records.insert(
            "b".into(),
            TokenRecord {
                client_id: "c".into(),
                scope: "s".into(),
                expires_at: 50_000_000,
                issued_at: 2_000,
            },
        );
        // Legacy (issued_at == 0): effective = expires_at - REFRESH_TTL_SECS
        // = 1_500, so its deadline (1_500 + MAX) is not the nearest.
        records.insert(
            "legacy".into(),
            TokenRecord {
                client_id: "c".into(),
                scope: "s".into(),
                expires_at: REFRESH_TTL_SECS + 1_500,
                issued_at: 0,
            },
        );

        let summary = summarize_refresh_lifetimes(&records, 5_000);
        assert_eq!(summary.total, 3);
        assert_eq!(summary.legacy_count, 1);
        assert_eq!(summary.nearest_deadline, Some(1_000 + MAX_REFRESH_AGE_SECS));

        let empty = summarize_refresh_lifetimes(&HashMap::new(), 5_000);
        assert_eq!(empty.total, 0);
        assert_eq!(empty.legacy_count, 0);
        assert_eq!(empty.nearest_deadline, None);
    }

    #[test]
    fn test_refresh_lifetime_summary_from_dir_reads_without_mutation() {
        let missing_dir = std::env::temp_dir().join(format!(
            "sg-tray-oauth-summary-missing-dir-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&missing_dir);
        assert!(refresh_lifetime_summary_from_dir(&missing_dir).is_none());

        let empty_dir = std::env::temp_dir().join(format!(
            "sg-tray-oauth-summary-empty-dir-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&empty_dir);
        fs::create_dir_all(&empty_dir).unwrap();
        assert!(refresh_lifetime_summary_from_dir(&empty_dir).is_none());
        let _ = fs::remove_dir_all(&empty_dir);

        let (dir, store, _client, _access, refresh) = store_with_refresh_token("summary-from-dir");
        let issued_at = store.refresh_tokens.get(&refresh).unwrap().issued_at;
        let state_path = dir.join("oauth-state.json");
        let bytes_before = fs::read(&state_path).unwrap();
        let summary =
            refresh_lifetime_summary_from_dir(&dir).expect("summary for real oauth-state.json");
        assert_eq!(summary.total, 1);
        assert_eq!(summary.legacy_count, 0);
        assert_eq!(
            summary.nearest_deadline,
            Some(issued_at + MAX_REFRESH_AGE_SECS)
        );
        assert_eq!(
            fs::read(&state_path).unwrap(),
            bytes_before,
            "summary read must not mutate oauth-state.json"
        );

        // Legacy raw file (no `issued_at` key): counted legacy, deadline
        // derived as expires_at - REFRESH_TTL_SECS + MAX, still no mutation.
        let legacy_expires_at = now_secs() + 86_400;
        reseed_refresh_record(&dir, &refresh, |rec| {
            rec.as_object_mut().unwrap().remove("issued_at");
            rec["expires_at"] = legacy_expires_at.into();
        });
        let bytes_before = fs::read(&state_path).unwrap();
        let summary = refresh_lifetime_summary_from_dir(&dir).expect("legacy summary");
        assert_eq!(summary.total, 1);
        assert_eq!(summary.legacy_count, 1);
        assert_eq!(
            summary.nearest_deadline,
            Some(legacy_expires_at - REFRESH_TTL_SECS + MAX_REFRESH_AGE_SECS)
        );
        assert_eq!(
            fs::read(&state_path).unwrap(),
            bytes_before,
            "legacy summary read must not mutate oauth-state.json"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
