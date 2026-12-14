use crate::oauth::store::OAuthStore;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use bytes::Bytes;
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Empty, Full};
use hyper::body::Incoming;
use hyper::header::{
    ACCESS_CONTROL_ALLOW_HEADERS, ACCESS_CONTROL_ALLOW_METHODS, ACCESS_CONTROL_ALLOW_ORIGIN,
    ACCESS_CONTROL_EXPOSE_HEADERS, AUTHORIZATION, CACHE_CONTROL, CONNECTION, CONTENT_TYPE, HOST,
    HeaderValue, LOCATION, UPGRADE, WWW_AUTHENTICATE,
};
use hyper::server::conn::http1 as server_http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

const MAX_OAUTH_BODY_BYTES: usize = 64 * 1024;

type BoxRespBody = BoxBody<Bytes, hyper::Error>;

pub struct ProxyHandle {
    pub listen_addr: SocketAddr,
    shutdown_tx: Option<oneshot::Sender<()>>,
}

impl ProxyHandle {
    pub fn stop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

impl Drop for ProxyHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

pub async fn start_oauth_proxy(
    listen_port: u16,
    upstream_port: u16,
    internal_api_key: String,
    store: Arc<Mutex<OAuthStore>>,
) -> Result<ProxyHandle, String> {
    let addr = SocketAddr::from(([127, 0, 0, 1], listen_port));
    let listener = TcpListener::bind(addr)
        .await
        .map_err(|e| format!("bind {addr}: {e}"))?;
    let listen_addr = listener
        .local_addr()
        .map_err(|e| format!("local_addr: {e}"))?;

    let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<()>();
    let internal_key = Arc::new(internal_api_key);

    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut shutdown_rx => break,
                accepted = listener.accept() => {
                    let Ok((stream, _peer)) = accepted else { break };
                    let store = Arc::clone(&store);
                    let internal_key = Arc::clone(&internal_key);
                    tokio::spawn(async move {
                        let io = TokioIo::new(stream);
                        let svc = service_fn(move |req| {
                            handle_request(req, upstream_port, Arc::clone(&internal_key), Arc::clone(&store))
                        });
                        let _ = server_http1::Builder::new()
                            .serve_connection(io, svc)
                            .with_upgrades()
                            .await;
                    });
                }
            }
        }
    });

    Ok(ProxyHandle {
        listen_addr,
        shutdown_tx: Some(shutdown_tx),
    })
}

async fn handle_request(
    req: Request<Incoming>,
    upstream_port: u16,
    internal_api_key: Arc<String>,
    store: Arc<Mutex<OAuthStore>>,
) -> Result<Response<BoxRespBody>, hyper::Error> {
    let origin = request_origin(&req);
    let path = req.uri().path().to_string();
    let query = req.uri().query().unwrap_or("").to_string();
    let method = req.method().clone();

    if method == Method::OPTIONS {
        return Ok(cors_preflight());
    }

    if method == Method::GET
        && (path == "/.well-known/oauth-protected-resource"
            || path.starts_with("/.well-known/oauth-protected-resource/"))
    {
        let resource_path = path
            .strip_prefix("/.well-known/oauth-protected-resource")
            .filter(|s| !s.is_empty())
            .unwrap_or("/mcp");
        return Ok(json_response(
            StatusCode::OK,
            json!({
                "resource": format!("{origin}{resource_path}"),
                "authorization_servers": [origin],
                "bearer_methods_supported": ["header"],
                "scopes_supported": ["mcp:tools"],
            }),
        ));
    }

    if method == Method::GET
        && (path == "/.well-known/oauth-authorization-server"
            || path.starts_with("/.well-known/oauth-authorization-server/")
            || path == "/.well-known/openid-configuration"
            || path.starts_with("/.well-known/openid-configuration/"))
    {
        return Ok(json_response(
            StatusCode::OK,
            json!({
                "issuer": origin,
                "authorization_endpoint": format!("{origin}/oauth/authorize"),
                "token_endpoint": format!("{origin}/oauth/token"),
                "registration_endpoint": format!("{origin}/oauth/register"),
                "response_types_supported": ["code"],
                "response_modes_supported": ["query"],
                "grant_types_supported": ["authorization_code", "refresh_token"],
                "token_endpoint_auth_methods_supported": ["none", "client_secret_post", "client_secret_basic"],
                "code_challenge_methods_supported": ["S256"],
                "scopes_supported": ["mcp:tools"],
            }),
        ));
    }

    if method == Method::POST && path == "/oauth/register" {
        let body_bytes = match read_limited_body(req.into_body(), MAX_OAUTH_BODY_BYTES).await {
            Ok(c) => c,
            Err(status) => {
                return Ok(json_response(
                    status,
                    json!({"error": "invalid_request", "error_description": "request body invalid or too large"}),
                ));
            }
        };
        let parsed: Value = serde_json::from_slice(&body_bytes).unwrap_or(Value::Null);
        let redirect_uris: Vec<String> = parsed
            .get("redirect_uris")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let client_name = parsed
            .get("client_name")
            .and_then(Value::as_str)
            .unwrap_or("MCP Client")
            .to_string();
        let auth_method = parsed
            .get("token_endpoint_auth_method")
            .and_then(Value::as_str)
            .unwrap_or("none")
            .to_string();
        let grant_types = string_array(
            &parsed,
            "grant_types",
            &["authorization_code", "refresh_token"],
        );
        let response_types = string_array(&parsed, "response_types", &["code"]);

        let mut guard = store.lock().unwrap();
        return match guard.register_client(
            client_name,
            redirect_uris,
            grant_types,
            response_types,
            auth_method,
        ) {
            Ok(client) => Ok(json_response(
                StatusCode::CREATED,
                serde_json::to_value(client).unwrap_or(Value::Null),
            )),
            Err(desc) => Ok(json_response(
                StatusCode::BAD_REQUEST,
                json!({"error": "invalid_client_metadata", "error_description": desc}),
            )),
        };
    }

    if method == Method::GET && path == "/oauth/authorize" {
        let params = parse_query(&query);
        let client_id = params.get("client_id").cloned().unwrap_or_default();
        let redirect_uri = params.get("redirect_uri").cloned().unwrap_or_default();
        let response_type = params.get("response_type").cloned().unwrap_or_default();
        let scope = params
            .get("scope")
            .cloned()
            .unwrap_or_else(|| "mcp:tools".to_string());
        let state_param = params.get("state").cloned().unwrap_or_default();
        let code_challenge = params.get("code_challenge").cloned().unwrap_or_default();
        let code_challenge_method = params
            .get("code_challenge_method")
            .cloned()
            .unwrap_or_default();

        let mut guard = store.lock().unwrap();
        let Some(client) = guard.get_client(&client_id).cloned() else {
            return Ok(html_response(
                StatusCode::BAD_REQUEST,
                "<h1>Invalid client_id</h1><p>Client is not registered.</p>",
            ));
        };
        if !client.redirect_uris.contains(&redirect_uri) {
            return Ok(html_response(
                StatusCode::BAD_REQUEST,
                "<h1>Invalid redirect_uri</h1>",
            ));
        }
        if response_type != "code" || code_challenge.is_empty() || code_challenge_method != "S256" {
            let loc = append_query(
                &redirect_uri,
                &[
                    ("error", "invalid_request"),
                    (
                        "error_description",
                        "PKCE S256 authorization code flow required",
                    ),
                    ("state", &state_param),
                ],
            );
            return Ok(redirect_response(&loc));
        }
        let csrf = guard.issue_csrf(
            &client_id,
            &redirect_uri,
            &code_challenge,
            &code_challenge_method,
        );
        let html = render_authorize_html(
            &client.client_name,
            &client_id,
            &redirect_uri,
            &scope,
            &state_param,
            &code_challenge,
            &code_challenge_method,
            &csrf,
            None,
        );
        return Ok(html_response(StatusCode::OK, &html));
    }

    if method == Method::POST && path == "/oauth/authorize" {
        let body_bytes = match read_limited_body(req.into_body(), MAX_OAUTH_BODY_BYTES).await {
            Ok(c) => c,
            Err(status) => {
                return Ok(html_response(
                    status,
                    "<h1>Request body invalid or too large</h1>",
                ));
            }
        };
        let form = parse_query(&String::from_utf8_lossy(&body_bytes));
        let csrf = form.get("csrf").cloned().unwrap_or_default();
        let client_id = form.get("client_id").cloned().unwrap_or_default();
        let redirect_uri = form.get("redirect_uri").cloned().unwrap_or_default();
        let scope = form
            .get("scope")
            .cloned()
            .unwrap_or_else(|| "mcp:tools".to_string());
        let state_param = form.get("state").cloned().unwrap_or_default();
        let code_challenge = form.get("code_challenge").cloned().unwrap_or_default();
        let code_challenge_method = form
            .get("code_challenge_method")
            .cloned()
            .unwrap_or_default();
        let entered = form.get("passcode").cloned().unwrap_or_default();

        let mut guard = store.lock().unwrap();
        let Some(client) = guard.get_client(&client_id).cloned() else {
            return Ok(html_response(
                StatusCode::BAD_REQUEST,
                "<h1>Invalid client_id</h1>",
            ));
        };
        if !client.redirect_uris.contains(&redirect_uri)
            || code_challenge.is_empty()
            || code_challenge_method != "S256"
            || !guard.consume_csrf(
                &csrf,
                &client_id,
                &redirect_uri,
                &code_challenge,
                &code_challenge_method,
            )
        {
            return Ok(html_response(
                StatusCode::BAD_REQUEST,
                "<h1>Invalid or expired authorization request</h1>",
            ));
        }
        if !guard.passcode_attempt_allowed(&client_id) {
            let next_csrf = guard.issue_csrf(
                &client_id,
                &redirect_uri,
                &code_challenge,
                &code_challenge_method,
            );
            let html = render_authorize_html(
                &client.client_name,
                &client_id,
                &redirect_uri,
                &scope,
                &state_param,
                &code_challenge,
                &code_challenge_method,
                &next_csrf,
                Some("Too many incorrect attempts. Wait about a minute, then try again."),
            );
            return Ok(html_response(StatusCode::TOO_MANY_REQUESTS, &html));
        }
        if !guard.verify_passcode(&entered) {
            guard.record_passcode_failure(&client_id);
            let next_csrf = guard.issue_csrf(
                &client_id,
                &redirect_uri,
                &code_challenge,
                &code_challenge_method,
            );
            let html = render_authorize_html(
                &client.client_name,
                &client_id,
                &redirect_uri,
                &scope,
                &state_param,
                &code_challenge,
                &code_challenge_method,
                &next_csrf,
                Some("Invalid passcode. Copy the passcode from Span."),
            );
            return Ok(html_response(StatusCode::FORBIDDEN, &html));
        }

        guard.clear_passcode_failures(&client_id);
        let code = guard.issue_code(client_id, redirect_uri.clone(), scope, code_challenge);
        let loc = append_query(&redirect_uri, &[("code", &code), ("state", &state_param)]);
        return Ok(redirect_response(&loc));
    }

    if method == Method::POST && path == "/oauth/token" {
        let auth_hdr = req
            .headers()
            .get(AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .map(ToString::to_string);
        let ct = req
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let body_bytes = match read_limited_body(req.into_body(), MAX_OAUTH_BODY_BYTES).await {
            Ok(c) => c,
            Err(status) => {
                return Ok(json_response(
                    status,
                    json!({"error": "invalid_request", "error_description": "request body invalid or too large"}),
                ));
            }
        };

        let params = if ct.contains("application/json") {
            let val: Value = serde_json::from_slice(&body_bytes).unwrap_or(Value::Null);
            let mut map = HashMap::new();
            if let Some(obj) = val.as_object() {
                for (k, v) in obj {
                    if let Some(s) = v.as_str() {
                        map.insert(k.clone(), s.to_string());
                    }
                }
            }
            map
        } else {
            parse_query(&String::from_utf8_lossy(&body_bytes))
        };

        let basic = auth_hdr.as_deref().and_then(parse_basic_auth);
        let client_id = basic
            .as_ref()
            .map(|b| b.0.clone())
            .or_else(|| params.get("client_id").cloned())
            .unwrap_or_default();
        let client_secret = basic
            .as_ref()
            .map(|b| b.1.clone())
            .or_else(|| params.get("client_secret").cloned());
        let grant_type = params.get("grant_type").map(String::as_str).unwrap_or("");

        let mut guard = store.lock().unwrap();
        let outcome = match grant_type {
            "authorization_code" => guard.exchange_code(
                &client_id,
                client_secret.as_deref(),
                params.get("code").map(String::as_str).unwrap_or(""),
                params.get("redirect_uri").map(String::as_str).unwrap_or(""),
                params
                    .get("code_verifier")
                    .map(String::as_str)
                    .unwrap_or(""),
            ),
            "refresh_token" => guard.exchange_refresh(
                &client_id,
                client_secret.as_deref(),
                params
                    .get("refresh_token")
                    .map(String::as_str)
                    .unwrap_or(""),
            ),
            _ => Err(("unsupported_grant_type", "unsupported grant_type")),
        };

        return match outcome {
            Ok((access_token, refresh_token, expires_in, scope)) => Ok(json_response(
                StatusCode::OK,
                json!({
                    "access_token": access_token,
                    "token_type": "Bearer",
                    "expires_in": expires_in,
                    "refresh_token": refresh_token,
                    "scope": scope,
                }),
            )),
            Err((err, desc)) => {
                let status = if err == "invalid_client" {
                    StatusCode::UNAUTHORIZED
                } else {
                    StatusCode::BAD_REQUEST
                };
                Ok(json_response(
                    status,
                    json!({"error": err, "error_description": desc}),
                ))
            }
        };
    }

    // /healthz passthrough (unauthenticated health probe)
    if method == Method::GET && path == "/healthz" {
        return forward_to_upstream(req, upstream_port, None).await;
    }

    // All protected MCP paths require Bearer access token
    let bearer = req
        .headers()
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|h| {
            let trimmed = h.trim();
            if trimmed.len() > 7 && trimmed[..7].eq_ignore_ascii_case("bearer ") {
                Some(trimmed[7..].trim().to_string())
            } else {
                None
            }
        });

    let valid = bearer
        .as_deref()
        .is_some_and(|tok| store.lock().unwrap().validate_access_token(tok));

    if !valid {
        let mut resp = json_response(
            StatusCode::UNAUTHORIZED,
            json!({
                "error": "unauthorized",
                "error_description": "Valid OAuth Bearer token required"
            }),
        );
        let challenge = format!(
            "Bearer realm=\"supergateway\", resource_metadata=\"{origin}/.well-known/oauth-protected-resource{path}\""
        );
        if let Ok(val) = challenge.parse() {
            resp.headers_mut().insert(WWW_AUTHENTICATE, val);
        }
        return Ok(resp);
    }

    forward_to_upstream(req, upstream_port, Some(&internal_api_key)).await
}

async fn forward_to_upstream(
    mut req: Request<Incoming>,
    upstream_port: u16,
    internal_api_key: Option<&str>,
) -> Result<Response<BoxRespBody>, hyper::Error> {
    let addr = SocketAddr::from(([127, 0, 0, 1], upstream_port));
    let Ok(stream) = TcpStream::connect(addr).await else {
        return Ok(json_response(
            StatusCode::BAD_GATEWAY,
            json!({"error": "bad_gateway", "error_description": format!("Upstream 127.0.0.1:{upstream_port} unreachable")}),
        ));
    };

    let io = TokioIo::new(stream);
    let Ok((mut sender, conn)) = hyper::client::conn::http1::handshake(io).await else {
        return Ok(json_response(
            StatusCode::BAD_GATEWAY,
            json!({"error": "bad_gateway", "error_description": "Upstream handshake failed"}),
        ));
    };
    tokio::spawn(async move {
        let _ = conn.await;
    });

    let headers = req.headers_mut();
    headers.remove("origin");
    headers.remove("sec-fetch-site");
    headers.remove("sec-fetch-mode");
    headers.remove("sec-fetch-dest");
    headers.remove("x-api-key");
    if let Ok(hval) = format!("127.0.0.1:{upstream_port}").parse() {
        headers.insert(HOST, hval);
    }
    if let Some(key) = internal_api_key {
        if let Ok(aval) = format!("Bearer {key}").parse() {
            headers.insert(AUTHORIZATION, aval);
        }
    } else {
        headers.remove(AUTHORIZATION);
    }

    let is_upgrade = req
        .headers()
        .get(CONNECTION)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.to_ascii_lowercase().contains("upgrade"))
        && req.headers().get(UPGRADE).is_some();

    let client_upgrade = if is_upgrade {
        Some(hyper::upgrade::on(&mut req))
    } else {
        None
    };

    match sender.send_request(req).await {
        Ok(mut upstream_res) => {
            if upstream_res.status() == StatusCode::SWITCHING_PROTOCOLS
                && let Some(client_upg) = client_upgrade
            {
                let upstream_upg = hyper::upgrade::on(&mut upstream_res);
                tokio::spawn(async move {
                    if let (Ok(c_io), Ok(u_io)) = (client_upg.await, upstream_upg.await) {
                        let mut c_io = TokioIo::new(c_io);
                        let mut u_io = TokioIo::new(u_io);
                        let _ = tokio::io::copy_bidirectional(&mut c_io, &mut u_io).await;
                    }
                });
            }
            let res_headers = upstream_res.headers_mut();
            res_headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, "*".parse().unwrap());
            res_headers.insert(
                ACCESS_CONTROL_EXPOSE_HEADERS,
                "Mcp-Session-Id".parse().unwrap(),
            );
            Ok(upstream_res.map(|b| b.boxed()))
        }
        Err(e) => Ok(json_response(
            StatusCode::BAD_GATEWAY,
            json!({"error": "bad_gateway", "error_description": e.to_string()}),
        )),
    }
}

fn request_origin(req: &Request<Incoming>) -> String {
    let host = req
        .headers()
        .get("x-forwarded-host")
        .or_else(|| req.headers().get(HOST))
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(',').next())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("127.0.0.1");

    let mut proto = req
        .headers()
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(',').next())
        .map(str::trim)
        .map(ToString::to_string);

    if proto.is_none()
        && let Some(cfv) = req
            .headers()
            .get("cf-visitor")
            .and_then(|v| v.to_str().ok())
        && let Ok(val) = serde_json::from_str::<Value>(cfv)
        && let Some(scheme) = val.get("scheme").and_then(Value::as_str)
    {
        proto = Some(scheme.to_string());
    }
    if proto.is_none() && host.ends_with(".trycloudflare.com") {
        proto = Some("https".to_string());
    }
    format!("{}://{host}", proto.as_deref().unwrap_or("http"))
}

fn cors_preflight() -> Response<BoxRespBody> {
    Response::builder()
        .status(StatusCode::NO_CONTENT)
        .header(ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(
            ACCESS_CONTROL_ALLOW_HEADERS,
            "Authorization, Content-Type, Accept, Mcp-Session-Id, Mcp-Protocol-Version",
        )
        .header(ACCESS_CONTROL_ALLOW_METHODS, "GET, POST, DELETE, OPTIONS")
        .header(ACCESS_CONTROL_EXPOSE_HEADERS, "Mcp-Session-Id")
        .body(empty_body())
        .unwrap()
}

fn json_response(status: StatusCode, body: Value) -> Response<BoxRespBody> {
    let bytes = Bytes::from(body.to_string());
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, "application/json; charset=utf-8")
        .header(CACHE_CONTROL, "no-store")
        .header(ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(ACCESS_CONTROL_EXPOSE_HEADERS, "Mcp-Session-Id")
        .body(Full::new(bytes).map_err(|never| match never {}).boxed())
        .unwrap()
}

fn html_response(status: StatusCode, html: &str) -> Response<BoxRespBody> {
    let bytes = Bytes::from(html.as_bytes().to_vec());
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, "text/html; charset=utf-8")
        .header(CACHE_CONTROL, "no-store")
        .body(Full::new(bytes).map_err(|never| match never {}).boxed())
        .unwrap()
}

fn redirect_response(location: &str) -> Response<BoxRespBody> {
    match HeaderValue::try_from(location) {
        Ok(val) => Response::builder()
            .status(StatusCode::FOUND)
            .header(LOCATION, val)
            .body(empty_body())
            .unwrap(),
        Err(_) => json_response(
            StatusCode::BAD_REQUEST,
            json!({"error": "invalid_request", "error_description": "Invalid redirect_uri header"}),
        ),
    }
}

async fn read_limited_body(mut body: Incoming, max_bytes: usize) -> Result<Bytes, StatusCode> {
    let mut buf = Vec::new();
    while let Some(frame_res) = body.frame().await {
        let frame = frame_res.map_err(|_| StatusCode::BAD_REQUEST)?;
        if let Ok(data) = frame.into_data() {
            if buf.len().saturating_add(data.len()) > max_bytes {
                return Err(StatusCode::PAYLOAD_TOO_LARGE);
            }
            buf.extend_from_slice(&data);
        }
    }
    Ok(Bytes::from(buf))
}

fn empty_body() -> BoxRespBody {
    Empty::<Bytes>::new()
        .map_err(|never| match never {})
        .boxed()
}

fn string_array(val: &Value, key: &str, default: &[&str]) -> Vec<String> {
    val.get(key)
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect()
        })
        .filter(|v: &Vec<String>| !v.is_empty())
        .unwrap_or_else(|| default.iter().map(|s| (*s).to_string()).collect())
}

fn parse_query(raw: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in raw.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let dk = urlencoding::decode(&k.replace('+', " "))
            .map(|c| c.into_owned())
            .unwrap_or_else(|_| k.to_string());
        let dv = urlencoding::decode(&v.replace('+', " "))
            .map(|c| c.into_owned())
            .unwrap_or_else(|_| v.to_string());
        map.insert(dk, dv);
    }
    map
}

fn append_query(base: &str, pairs: &[(&str, &str)]) -> String {
    let mut out = base.to_string();
    let mut sep = if base.contains('?') { '&' } else { '?' };
    for (k, v) in pairs {
        if v.is_empty() && *k == "state" {
            continue;
        }
        out.push(sep);
        sep = '&';
        out.push_str(&urlencoding::encode(k));
        out.push('=');
        out.push_str(&urlencoding::encode(v));
    }
    out
}

fn parse_basic_auth(header: &str) -> Option<(String, String)> {
    let trimmed = header.trim();
    if trimmed.len() <= 6 || !trimmed[..6].eq_ignore_ascii_case("basic ") {
        return None;
    }
    let decoded = STANDARD.decode(trimmed[6..].trim()).ok()?;
    let text = String::from_utf8(decoded).ok()?;
    let (id, secret) = text.split_once(':')?;
    Some((
        urlencoding::decode(id).ok()?.into_owned(),
        urlencoding::decode(secret).ok()?.into_owned(),
    ))
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

#[allow(clippy::too_many_arguments)]
fn render_authorize_html(
    client_name: &str,
    client_id: &str,
    redirect_uri: &str,
    scope: &str,
    state_param: &str,
    code_challenge: &str,
    code_challenge_method: &str,
    csrf: &str,
    error_msg: Option<&str>,
) -> String {
    let err_html = error_msg
        .map(|m| format!("<div class=\"err\">{}</div>", escape_html(m)))
        .unwrap_or_default();
    let shown_client = if client_name.is_empty() {
        client_id
    } else {
        client_name
    };
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width,initial-scale=1">
  <title>Authorize Supergateway</title>
  <style>
    body {{ font-family: system-ui, sans-serif; background: #0f172a; color: #e2e8f0; display: grid; place-items: center; min-height: 100vh; margin: 0; padding: 16px; }}
    .card {{ background: #1e293b; border: 1px solid #334155; border-radius: 12px; max-width: 440px; width: 100%; padding: 24px; box-shadow: 0 20px 40px rgba(0,0,0,.4); }}
    h1 {{ font-size: 1.2rem; margin: 0 0 8px; }}
    .muted {{ color: #94a3b8; font-size: 0.9rem; margin-bottom: 16px; }}
    .box {{ background: #0f172a; border: 1px solid #334155; border-radius: 8px; padding: 12px; font-size: 0.85rem; margin-bottom: 16px; word-break: break-all; }}
    label {{ display: block; font-size: 0.9rem; margin-bottom: 6px; font-weight: 600; }}
    input[type=password] {{ width: 100%; box-sizing: border-box; padding: 10px 12px; border-radius: 8px; border: 1px solid #475569; background: #0f172a; color: #fff; font-size: 1rem; margin-bottom: 14px; }}
    button {{ width: 100%; padding: 11px; border: 0; border-radius: 8px; background: #3b82f6; color: #fff; font-size: 1rem; font-weight: 600; cursor: pointer; }}
    button:hover {{ background: #2563eb; }}
    .err {{ background: #450a0a; border: 1px solid #dc2626; color: #fecaca; padding: 10px; border-radius: 8px; font-size: 0.85rem; margin-bottom: 12px; }}
  </style>
</head>
<body>
  <div class="card">
    <h1>Authorize Span Gateway Access</h1>
    <div class="muted">An external MCP client is requesting permission to connect to your local endpoints bridged by Span.</div>
    <div class="box">
      <div><strong>Client:</strong> {client}</div>
      <div><strong>Redirect URI:</strong> {redir}</div>
      <div><strong>Scope:</strong> {scope}</div>
    </div>
    {err_html}
    <form method="POST" action="/oauth/authorize">
      <input type="hidden" name="csrf" value="{csrf}">
      <input type="hidden" name="client_id" value="{client_id}">
      <input type="hidden" name="redirect_uri" value="{redir}">
      <input type="hidden" name="scope" value="{scope}">
      <input type="hidden" name="state" value="{state_param}">
      <input type="hidden" name="code_challenge" value="{code_challenge}">
      <input type="hidden" name="code_challenge_method" value="{code_challenge_method}">
      <label for="passcode">Span Passcode</label>
      <input id="passcode" name="passcode" type="password" required autofocus placeholder="Enter passcode from Span">
      <button type="submit">Approve &amp; Connect</button>
    </form>
  </div>
</body>
</html>"#,
        client = escape_html(shown_client),
        redir = escape_html(redirect_uri),
        scope = escape_html(scope),
        err_html = err_html,
        csrf = escape_html(csrf),
        client_id = escape_html(client_id),
        state_param = escape_html(state_param),
        code_challenge = escape_html(code_challenge),
        code_challenge_method = escape_html(code_challenge_method),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oauth::store::pkce_s256;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn test_oauth_full_pkce_flow_and_sse_streaming_proxy() {
        let dir = std::env::temp_dir().join(format!("sg-tray-proxy-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Arc::new(Mutex::new(OAuthStore::load_or_init(&dir).unwrap()));
        let passcode = store.lock().unwrap().passcode().to_string();
        let internal_key = "super-secret-internal-key".to_string();

        // Mock upstream Supergateway server verifying Authorization and streaming SSE chunks
        let upstream_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream_port = upstream_listener.local_addr().unwrap().port();
        let expected_auth = format!("Bearer {internal_key}");
        tokio::spawn(async move {
            while let Ok((stream, _)) = upstream_listener.accept().await {
                let expected = expected_auth.clone();
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let svc = service_fn(move |req: Request<Incoming>| {
                        let expected = expected.clone();
                        async move {
                            let auth_ok = req
                                .headers()
                                .get(AUTHORIZATION)
                                .and_then(|v| v.to_str().ok())
                                == Some(expected.as_str());
                            if !auth_ok {
                                return Ok::<_, hyper::Error>(json_response(
                                    StatusCode::UNAUTHORIZED,
                                    json!({"error": "missing internal key"}),
                                ));
                            }
                            let (tx, rx) = tokio::sync::mpsc::channel::<
                                Result<hyper::body::Frame<Bytes>, hyper::Error>,
                            >(4);
                            tokio::spawn(async move {
                                let _ = tx
                                    .send(Ok(hyper::body::Frame::data(Bytes::from(
                                        "event: message\ndata: {\"step\":1}\n\n",
                                    ))))
                                    .await;
                                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                                let _ = tx
                                    .send(Ok(hyper::body::Frame::data(Bytes::from(
                                        "event: message\ndata: {\"step\":2}\n\n",
                                    ))))
                                    .await;
                            });
                            struct ChannelBody(
                                tokio::sync::mpsc::Receiver<
                                    Result<hyper::body::Frame<Bytes>, hyper::Error>,
                                >,
                            );
                            impl hyper::body::Body for ChannelBody {
                                type Data = Bytes;
                                type Error = hyper::Error;
                                fn poll_frame(
                                    mut self: std::pin::Pin<&mut Self>,
                                    cx: &mut std::task::Context<'_>,
                                ) -> std::task::Poll<
                                    Option<Result<hyper::body::Frame<Self::Data>, Self::Error>>,
                                > {
                                    self.0.poll_recv(cx)
                                }
                            }
                            Ok(Response::builder()
                                .status(StatusCode::OK)
                                .header(CONTENT_TYPE, "text/event-stream")
                                .body(ChannelBody(rx).boxed())
                                .unwrap())
                        }
                    });
                    let _ = server_http1::Builder::new().serve_connection(io, svc).await;
                });
            }
        });

        let mut proxy = start_oauth_proxy(0, upstream_port, internal_key, Arc::clone(&store))
            .await
            .unwrap();
        let port = proxy.listen_addr.port();

        // 1. Unauthenticated /mcp -> 401 + WWW-Authenticate
        let unauth = raw_http(port, "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}").await;
        assert!(unauth.starts_with("HTTP/1.1 401"), "got: {unauth}");
        assert!(
            unauth.contains(
                "resource_metadata=\"http://127.0.0.1/.well-known/oauth-protected-resource/mcp\""
            ),
            "got: {unauth}"
        );

        // 2. Protected resource metadata
        let prm = raw_http(port, "GET /.well-known/oauth-protected-resource/mcp HTTP/1.1\r\nHost: example.trycloudflare.com\r\nConnection: close\r\n\r\n").await;
        assert!(
            prm.contains("https://example.trycloudflare.com/mcp"),
            "got: {prm}"
        );

        // 3. DCR register
        let reg_body = r#"{"client_name":"test","redirect_uris":["https://example.com/cb"],"token_endpoint_auth_method":"none"}"#;
        let reg_req = format!(
            "POST /oauth/register HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            reg_body.len(),
            reg_body
        );
        let reg_res = raw_http(port, &reg_req).await;
        assert!(reg_res.starts_with("HTTP/1.1 201"), "got: {reg_res}");
        let reg_json: Value =
            serde_json::from_str(reg_res.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        let client_id = reg_json["client_id"].as_str().unwrap();

        // 4. GET + POST /oauth/authorize
        let verifier = "pkce-verifier-0123456789abcdef";
        let challenge = pkce_s256(verifier);
        let get_auth = format!(
            "GET /oauth/authorize?client_id={}&redirect_uri={}&response_type=code&scope=mcp%3Atools&state=s1&code_challenge={}&code_challenge_method=S256 HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
            urlencoding::encode(client_id),
            urlencoding::encode("https://example.com/cb"),
            urlencoding::encode(&challenge),
        );
        let auth_html = raw_http(port, &get_auth).await;
        let csrf = auth_html
            .split("name=\"csrf\" value=\"")
            .nth(1)
            .and_then(|s| s.split('"').next())
            .unwrap();

        let post_form = format!(
            "csrf={}&client_id={}&redirect_uri={}&scope=mcp%3Atools&state=s1&code_challenge={}&code_challenge_method=S256&passcode={}",
            urlencoding::encode(csrf),
            urlencoding::encode(client_id),
            urlencoding::encode("https://example.com/cb"),
            urlencoding::encode(&challenge),
            urlencoding::encode(&passcode),
        );
        let post_auth = format!(
            "POST /oauth/authorize HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            post_form.len(),
            post_form
        );
        let redir_res = raw_http(port, &post_auth).await;
        assert!(redir_res.starts_with("HTTP/1.1 302"), "got: {redir_res}");
        let code = redir_res
            .split("code=")
            .nth(1)
            .and_then(|s| s.split(['&', '\r', '\n']).next())
            .unwrap();

        // 5. POST /oauth/token
        let tok_form = format!(
            "grant_type=authorization_code&code={}&redirect_uri={}&client_id={}&code_verifier={}",
            urlencoding::encode(code),
            urlencoding::encode("https://example.com/cb"),
            urlencoding::encode(client_id),
            urlencoding::encode(verifier),
        );
        let tok_req = format!(
            "POST /oauth/token HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            tok_form.len(),
            tok_form
        );
        let tok_res = raw_http(port, &tok_req).await;
        let tok_json: Value =
            serde_json::from_str(tok_res.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        let access_token = tok_json["access_token"].as_str().unwrap();

        // 6. Authorized POST /mcp streams both SSE events
        let mcp_req = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {access_token}\r\nOrigin: https://chatgpt.com\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
        );
        let mcp_res = raw_http(port, &mcp_req).await;
        assert!(mcp_res.starts_with("HTTP/1.1 200"), "got: {mcp_res}");
        assert!(mcp_res.contains("{\"step\":1}"), "got: {mcp_res}");
        assert!(mcp_res.contains("{\"step\":2}"), "got: {mcp_res}");

        proxy.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn test_oauth_rejects_invalid_redirect_uri_and_oversized_body() {
        let dir = std::env::temp_dir().join(format!("sg-tray-proxy-sec-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Arc::new(Mutex::new(OAuthStore::load_or_init(&dir).unwrap()));
        let mut proxy = start_oauth_proxy(0, 1, "k".into(), Arc::clone(&store))
            .await
            .unwrap();
        let port = proxy.listen_addr.port();

        let bad_reg =
            r#"{"client_name":"evil","redirect_uris":["https://example.com/cb\r\nEvil: 1"]}"#;
        let bad_req = format!(
            "POST /oauth/register HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            bad_reg.len(),
            bad_reg
        );
        let bad_res = raw_http(port, &bad_req).await;
        assert!(bad_res.starts_with("HTTP/1.1 400"), "got: {bad_res}");

        let huge = "a".repeat(70 * 1024);
        let huge_req = format!(
            "POST /oauth/register HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            huge.len(),
            huge
        );
        let huge_res = raw_http(port, &huge_req).await;
        assert!(huge_res.starts_with("HTTP/1.1 413"), "got: {huge_res}");

        proxy.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    async fn raw_http(port: u16, req: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let _ = s.write_all(req.as_bytes()).await;
        let mut buf = Vec::new();
        match s.read_to_end(&mut buf).await {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset && !buf.is_empty() => {}
            Err(e) => panic!("raw_http read failed: {e}"),
        }
        String::from_utf8_lossy(&buf).into_owned()
    }
}
