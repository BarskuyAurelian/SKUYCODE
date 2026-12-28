//! Shared HTTPS transport using the app's `net-trust` certificate policy.
//! No default ureq agent is ever constructed here.

use std::time::Duration;

use serde_json::Value;

const MAX_BODY: u64 = 4 << 20;

pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
    pub content_type: String,
}

impl Response {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn json(&self) -> Result<Value, String> {
        serde_json::from_slice(&self.body).map_err(|_| "Service returned an unreadable JSON response.".to_owned())
    }
}

fn agent() -> ureq::Agent {
    net_trust::build_agent(
        net_trust::agent_config()
            .timeout_global(Some(Duration::from_secs(30)))
            .http_status_as_error(false)
            .max_redirects(4)
            .build(),
    )
}

fn read_response(resp: ureq::http::Response<ureq::Body>) -> Result<Response, String> {
    let status = resp.status().as_u16();
    let content_type = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_owned();
    let mut body = resp.into_body();
    let bytes = body
        .with_config()
        .limit(MAX_BODY)
        .read_to_vec()
        .map_err(|_| "The service returned a response that was too large or interrupted.".to_owned())?;
    Ok(Response { status, body: bytes, content_type })
}

pub fn request(method: &str, url: &str, headers: &[(&str, &str)], body: Option<&Value>) -> Result<Response, String> {
    let agent = agent();
    let upper = method.to_ascii_uppercase();
    let raw_string_body = headers.iter().any(|(k, v)| {
        k.eq_ignore_ascii_case("content-type")
            && (v.starts_with("application/x-www-form-urlencoded") || v.starts_with("multipart/"))
    });
    let response = match upper.as_str() {
        "GET" => {
            let mut req = agent.get(url);
            for (name, value) in headers {
                req = req.header(*name, *value);
            }
            req.call()
        }
        "DELETE" => {
            let mut req = agent.delete(url);
            for (name, value) in headers {
                req = req.header(*name, *value);
            }
            req.call()
        }
        "POST" | "PUT" | "PATCH" => {
            let mut req = match upper.as_str() {
                "POST" => agent.post(url),
                "PUT" => agent.put(url),
                _ => agent.patch(url),
            };
            for (name, value) in headers {
                req = req.header(*name, *value);
            }
            let has_json_type = headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("content-type"));
            match body {
                Some(Value::String(text)) if raw_string_body => req.send(text.as_str()),
                Some(value) => {
                    let text = serde_json::to_string(value)
                        .map_err(|_| "Could not encode the request body.".to_owned())?;
                    if !has_json_type {
                        req = req.header("Content-Type", "application/json");
                    }
                    req.send(text.as_str())
                }
                None => req.send_empty(),
            }
        }
        _ => return Err("Unsupported HTTP method.".to_owned()),
    };
    match response {
        Ok(resp) => read_response(resp),
        Err(_) => Err("Service unreachable. Check your network connection.".to_owned()),
    }
}

/// Like [`request`] but returns an error for non-2xx responses with a short provider message.
pub fn request_ok(method: &str, url: &str, headers: &[(&str, &str)], body: Option<&Value>, service: &str) -> Result<Response, String> {
    let resp = request(method, url, headers, body)?;
    ensure_ok(resp, service)
}

pub fn ensure_ok(resp: Response, service: &str) -> Result<Response, String> {
    if (200..300).contains(&resp.status) {
        return Ok(resp);
    }
    let detail = error_detail(&resp.body);
    let message = if detail.is_empty() {
        format!("{service} returned HTTP {}. Check the account, permissions, and API settings.", resp.status)
    } else {
        format!("{service} returned HTTP {}: {detail}", resp.status)
    };
    Err(message)
}

fn error_detail(body: &[u8]) -> String {
    let Ok(value) = serde_json::from_slice::<Value>(body) else {
        return String::new();
    };
    let candidate = value
        .pointer("/error/message")
        .or_else(|| value.get("message"))
        .or_else(|| value.pointer("/error/status"))
        .or_else(|| value.get("error_description"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let compact: String = candidate.chars().filter(|c| !c.is_control()).take(240).collect();
    compact.trim().to_owned()
}

pub fn get_json(url: &str, headers: &[(&str, &str)], service: &str) -> Result<Value, String> {
    request_ok("GET", url, headers, None, service)?.json()
}

pub fn post_json(url: &str, headers: &[(&str, &str)], body: &Value, service: &str) -> Result<Value, String> {
    request_ok("POST", url, headers, Some(body), service)?.json()
}

pub fn send_json(method: &str, url: &str, headers: &[(&str, &str)], body: Option<&Value>, service: &str) -> Result<Value, String> {
    let resp = request_ok(method, url, headers, body, service)?;
    if resp.body.is_empty() {
        return Ok(Value::Null);
    }
    Ok(resp.json().unwrap_or_else(|_| {
        let text = resp.text();
        Value::String(text.chars().take(2000).collect())
    }))
}

pub fn form_post(url: &str, pairs: &[(&str, &str)], service: &str) -> Result<Response, String> {
    let mut out = String::new();
    for (i, (k, v)) in pairs.iter().enumerate() {
        if i > 0 {
            out.push('&');
        }
        out.push_str(&url::form_urlencoded::byte_serialize(k.as_bytes()).collect::<String>());
        out.push('=');
        out.push_str(&url::form_urlencoded::byte_serialize(v.as_bytes()).collect::<String>());
    }
    request_ok(
        "POST",
        url,
        &[("Content-Type", "application/x-www-form-urlencoded")],
        Some(&Value::String(out)),
        service,
    )
}

pub fn percent_encode(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

/// Percent-encodes a single URL path segment (spaces become `%20`, never `+`).
pub fn encode_path_segment(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(*byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}
