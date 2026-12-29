//! Google OAuth 2.0 Desktop-client flow: PKCE, loopback callback, refresh tokens in the OS keyring.

use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::Value;

use crate::providers::ProviderId;
use crate::state::{self, AccountV2, StateV2, TokenSet};
use crate::{http, keyring};

const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const USERINFO_URL: &str = "https://www.googleapis.com/oauth2/v3/userinfo";

fn random_urlsafe(len: usize) -> Result<String, String> {
    let mut bytes = vec![0u8; len];
    getrandom::fill(&mut bytes).map_err(|_| "Could not generate a secure sign-in state.".to_owned())?;
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes))
}

/// Validates and stores a Google "Desktop app" OAuth client JSON (only `client_id` and secret are kept).
pub fn configure_google_client(raw: &str) -> Result<(String, String), String> {
    if raw.len() > 32_768 {
        return Err("Choose a desktop client JSON under 32 KB.".to_owned());
    }
    let value: Value = serde_json::from_str(raw.trim())
        .map_err(|_| "Choose the JSON file for a Desktop app OAuth client.".to_owned())?;
    let installed = value
        .get("installed")
        .ok_or_else(|| "Choose a Desktop app OAuth client JSON, not a web client.".to_owned())?;
    let id = installed.get("client_id").and_then(Value::as_str).unwrap_or("").trim().to_owned();
    let secret = installed.get("client_secret").and_then(Value::as_str).unwrap_or("").trim().to_owned();
    if !id.ends_with(".apps.googleusercontent.com") || id.len() < 40 || secret.is_empty() {
        return Err("Choose the JSON file for a Desktop app OAuth client.".to_owned());
    }
    let current = StateV2::load()?;
    if !current.google_client_id.is_empty()
        && current.google_client_id != id
        && ProviderId::any_google_connected(&current)
    {
        return Err("Disconnect your Google services before changing clients.".to_owned());
    }
    keyring::write_google_client(&id, &secret)?;
    state::update(|s| {
        s.google_client_id = id.clone();
    })?;
    Ok((id, secret))
}

pub struct PendingGoogle {
    pub provider: ProviderId,
    pub url: String,
    listener: TcpListener,
    pub redirect_uri: String,
    pub state_token: String,
    pub verifier: String,
    client_id: String,
    client_secret: String,
}

/// Builds the authorization URL and binds a fresh loopback callback listener.
pub fn begin_google(provider: ProviderId, raw_client_json: Option<&str>) -> Result<PendingGoogle, String> {
    if !provider.is_google() {
        return Err("This service does not use Google OAuth.".to_owned());
    }
    let existing = keyring::read_google_client().ok().flatten();
    let (client_id, client_secret) = match raw_client_json.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => configure_google_client(raw)?,
        None => {
            if let Some(pair) = existing {
                pair
            } else {
                let current = StateV2::load()?;
                if current.google_client_id.is_empty() {
                    return Err("Choose a Desktop OAuth client JSON first.".to_owned());
                }
                return Err("Re-select your Desktop OAuth client JSON.".to_owned());
            }
        }
    };
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|_| "Could not open a local sign-in callback port.".to_owned())?;
    let port = listener.local_addr().map_err(|_| "Could not read the local callback port.".to_owned())?.port();
    let redirect_uri = format!("http://127.0.0.1:{port}/callback");
    let state_token = random_urlsafe(24)?;
    let verifier = random_urlsafe(48)?;
    let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sha256_bytes(&verifier));
    let scope = provider.google_scopes().join(" ");
    let mut url = url::Url::parse(AUTH_URL).map_err(|e| e.to_string())?;
    url.query_pairs_mut()
        .append_pair("client_id", &client_id)
        .append_pair("response_type", "code")
        .append_pair("redirect_uri", &redirect_uri)
        .append_pair("scope", &scope)
        .append_pair("state", &state_token)
        .append_pair("access_type", "offline")
        .append_pair("prompt", "consent select_account")
        .append_pair("code_challenge_method", "S256")
        .append_pair("code_challenge", &challenge);
    drop(listener.set_nonblocking(true));
    Ok(PendingGoogle {
        provider,
        url: url.to_string(),
        listener,
        redirect_uri,
        state_token,
        verifier,
        client_id,
        client_secret,
    })
}

fn sha256_bytes(data: &str) -> [u8; 32] {
    use sha2::{Digest as _, Sha256};
    let digest = Sha256::digest(data.as_bytes());
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

/// Waits for Google's loopback redirect, exchanges the code, verifies the token, and stores it.
pub fn wait_google(pending: PendingGoogle) -> Result<(), String> {
    let provider = pending.provider;
    let deadline = Instant::now() + Duration::from_secs(300);
    let mut code: Option<String> = None;
    let mut stream: Option<TcpStream> = None;
    while Instant::now() < deadline {
        match pending.listener.accept() {
            Ok((mut conn, _)) => {
                drop(conn.set_nonblocking(false));
                drop(conn.set_read_timeout(Some(Duration::from_secs(5))));
                let mut buf = [0u8; 8192];
                let n = conn.read(&mut buf).unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..n]);
                let line = request.lines().next().unwrap_or("");
                let target = line.split_whitespace().nth(1).unwrap_or("");
                let query = target.split_once('?').map(|(_, q)| q).unwrap_or("");
                let mut got_state = String::new();
                let mut got_code = String::new();
                let mut got_error = String::new();
                for pair in query.split('&') {
                    let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
                    let v = percent_decode(v);
                    match k {
                        "state" => got_state = v,
                        "code" => got_code = v,
                        "error" => got_error = v,
                        _ => {}
                    }
                }
                if target.starts_with("/callback") {
                    if !got_state.is_empty() && got_state != pending.state_token {
                        respond(&mut conn, 400, "Sign-in expired. Open Connectors again.");
                        continue;
                    }
                    if !got_error.is_empty() || got_code.is_empty() {
                        respond(&mut conn, 400, "Sign-in canceled. Return to Connectors.");
                        return Err("Google sign-in was canceled.".to_owned());
                    }
                    code = Some(got_code);
                    stream = Some(conn);
                    break;
                }
                respond(&mut conn, 404, "Not found.");
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(80));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(80)),
        }
    }
    let Some(code) = code else {
        return Err("Google sign-in timed out. Try again.".to_owned());
    };
    let client = (pending.client_id.as_str(), pending.client_secret.as_str());
    let result = finish_exchange(provider, client, &pending.redirect_uri, &pending.verifier, &code);
    match (&result, stream) {
        (Ok(()), Some(mut conn)) => {
            respond(&mut conn, 200, "Connected to SKUYCODE. You can close this tab and return to Connectors.");
        }
        (Err(_), Some(mut conn)) => {
            respond(&mut conn, 400, "Access was not verified. Check Google API settings and return to SKUYCODE.");
        }
        _ => {}
    }
    result
}

fn finish_exchange(
    provider: ProviderId,
    client: (&str, &str),
    redirect_uri: &str,
    verifier: &str,
    code: &str,
) -> Result<(), String> {
    let resp = http::form_post(
        TOKEN_URL,
        &[
            ("client_id", client.0),
            ("client_secret", client.1),
            ("code", code),
            ("code_verifier", verifier),
            ("redirect_uri", redirect_uri),
            ("grant_type", "authorization_code"),
        ],
        "Google",
    )?;
    let data: Value = resp.json().map_err(|_| "Google could not authorize access. Check the desktop client and reconnect.".to_owned())?;
    let access = data.get("access_token").and_then(Value::as_str).unwrap_or("").to_owned();
    let refresh = data.get("refresh_token").and_then(Value::as_str).unwrap_or("").to_owned();
    let expires_in = data.get("expires_in").and_then(Value::as_i64).unwrap_or(3600);
    if access.is_empty() || refresh.is_empty() {
        return Err("Google did not return a refresh token. Remove the app's access in your Google account and reconnect.".to_owned());
    }
    let token = TokenSet {
        access_token: access,
        refresh_token: refresh,
        expires_at_ms: state::now_ms() + expires_in.saturating_mul(1000),
        scopes: data.get("scope").and_then(Value::as_str).unwrap_or("").to_owned(),
        token_type: data.get("token_type").and_then(Value::as_str).unwrap_or("Bearer").to_owned(),
    };
    let check = crate::apis::check_access_with_token(provider, &token.access_token)?;
    let label = fetch_email(&token.access_token).unwrap_or(check);
    keyring::write_token(provider.id(), &token)?;
    let id = provider.id().to_owned();
    let scopes = provider.google_scopes().iter().map(|s| (*s).to_owned()).collect();
    state::update(|s| {
        s.accounts.insert(
            id.clone(),
            AccountV2 {
                connected: true,
                label: label.clone(),
                auth: "google-oauth".to_owned(),
                connected_at_ms: state::now_ms(),
                checked_at_ms: 0,
                read_tools: Default::default(),
                write_auto_allow: Default::default(),
                scopes,
            },
        );
        s.google_client_id = client.0.to_owned();
    })?;
    drop(crate::cli::ensure_registered());
    Ok(())
}

fn fetch_email(access: &str) -> Option<String> {
    let auth = format!("Bearer {access}");
    let value = http::get_json(USERINFO_URL, &[("Authorization", &auth)], "Google").ok()?;
    let email = value.get("email").and_then(Value::as_str).filter(|e| !e.is_empty())?;
    Some(email.to_owned())
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok());
                match hex {
                    Some(byte) => {
                        out.push(byte);
                        i += 3;
                    }
                    None => {
                        out.push(bytes[i]);
                        i += 1;
                    }
                }
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn respond(conn: &mut TcpStream, status: u16, message: &str) {
    let reason = if status == 200 { "OK" } else { "Bad Request" };
    let body = format!(
        "<!doctype html><meta charset=\"utf-8\"><title>SKUYCODE Connectors</title><main style=\"font:18px system-ui;margin:15vh auto;max-width:460px\"><h2>{heading}</h2><p>{message}</p></main>",
        heading = if status == 200 { "Connected to SKUYCODE" } else { "Sign-in not complete" }
    );
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    drop(conn.write_all(response.as_bytes()));
    drop(conn.flush());
}

/// Returns a valid Google access token, refreshing it when near expiry.
pub fn google_access_token(provider: ProviderId) -> Result<String, String> {
    let id = provider.id();
    let token = keyring::read_token(id)?.ok_or_else(|| "Reconnect this Google service in Connectors.".to_owned())?;
    let now = state::now_ms();
    if !token.access_token.is_empty() && token.expires_at_ms > now + 60_000 {
        return Ok(token.access_token);
    }
    if token.refresh_token.is_empty() {
        return Err("Reconnect this Google service in Connectors.".to_owned());
    }
    let (client_id, client_secret) = keyring::read_google_client()?
        .ok_or_else(|| "Re-select your Google Desktop client JSON in Connectors.".to_owned())?;
    let resp = http::form_post(
        TOKEN_URL,
        &[
            ("client_id", &client_id),
            ("client_secret", &client_secret),
            ("refresh_token", &token.refresh_token),
            ("grant_type", "refresh_token"),
        ],
        "Google",
    )
    .map_err(|_| "Google could not refresh access. Reconnect in Connectors.".to_owned())?;
    let data: Value = resp
        .json()
        .map_err(|_| "Google could not refresh access. Reconnect in Connectors.".to_owned())?;
    let access = data.get("access_token").and_then(Value::as_str).unwrap_or("").to_owned();
    if access.is_empty() {
        return Err("Google could not refresh access. Reconnect in Connectors.".to_owned());
    }
    let expires_in = data.get("expires_in").and_then(Value::as_i64).unwrap_or(3600);
    let refresh = data
        .get("refresh_token")
        .and_then(Value::as_str)
        .filter(|r| !r.is_empty())
        .unwrap_or(&token.refresh_token)
        .to_owned();
    let next = TokenSet {
        access_token: access.clone(),
        refresh_token: refresh,
        expires_at_ms: now + expires_in.saturating_mul(1000),
        scopes: data.get("scope").and_then(Value::as_str).unwrap_or(&token.scopes).to_owned(),
        token_type: "Bearer".to_owned(),
    };
    keyring::write_token(id, &next)?;
    Ok(access)
}
