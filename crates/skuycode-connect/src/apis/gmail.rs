//! Gmail REST calls: read-only searches/reads plus gated send, label, trash and delete actions.

use base64::Engine as _;
use serde_json::{Map, Value, json};

use super::{arg, json, valid_id};
use crate::http;

const BASE: &str = "https://gmail.googleapis.com/gmail/v1/users/me";

fn auth(token: &str) -> String {
    format!("Bearer {token}")
}

pub fn run(name: &str, token: &str, args: &Map<String, Value>) -> Result<String, String> {
    let bearer = auth(token);
    let headers = [("Authorization", bearer.as_str())];
    match name {
        "gmail_search" => search(&headers, arg(args, "query")),
        "gmail_read" => {
            let id = id_arg(args, "id", "message ID")?;
            let url = format!("{BASE}/messages/{id}?format=full&fields=id,snippet,payload");
            let value = http::get_json(&url, &headers, "Gmail")?;
            Ok(format_message(&value))
        }
        "gmail_list_labels" => {
            let url = format!("{BASE}/labels?fields=labels(id,name,type)");
            let value = http::get_json(&url, &headers, "Gmail")?;
            Ok(json(value.get("labels").cloned().unwrap_or(json!([]))))
        }
        "gmail_send" => {
            let to = arg(args, "to").trim();
            if !valid_email(to) {
                return Err("Enter one recipient email address.".to_owned());
            }
            let subject = arg(args, "subject").replace(['\r', '\n'], " ");
            let body = arg(args, "body");
            let encoded_body = base64::engine::general_purpose::STANDARD.encode(body.as_bytes());
            let raw = format!(
                "To: {to}\r\nSubject: {subject}\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=UTF-8\r\nContent-Transfer-Encoding: base64\r\n\r\n{encoded_body}"
            );
            let encoded = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw.as_bytes());
            let url = format!("{BASE}/messages/send");
            let value = http::post_json(&url, &headers, &json!({ "raw": encoded }), "Gmail")?;
            Ok(json(json!({ "id": value.get("id"), "threadId": value.get("threadId") })))
        }
        "gmail_trash" | "gmail_mark_read" => {
            let id = id_arg(args, "id", "message ID")?;
            let (url, body) = if name == "gmail_trash" {
                (format!("{BASE}/messages/{id}/trash"), None)
            } else {
                (format!("{BASE}/messages/{id}/modify"), Some(json!({ "removeLabelIds": ["UNREAD"] })))
            };
            let value = http::send_json("POST", &url, &headers, body.as_ref(), "Gmail")?;
            Ok(json(json!({ "id": value.get("id"), "labelIds": value.get("labelIds") })))
        }
        "gmail_delete" => {
            let id = id_arg(args, "id", "message ID")?;
            let url = format!("{BASE}/messages/{id}");
            http::send_json("DELETE", &url, &headers, None, "Gmail")?;
            Ok(format!("Deleted message {id}."))
        }
        "gmail_create_label" => {
            let label = arg(args, "name").trim();
            if label.is_empty() || label.len() > 225 {
                return Err("Enter a short label name.".to_owned());
            }
            let url = format!("{BASE}/labels");
            let body = json!({ "name": label, "labelListVisibility": "labelShow", "messageListVisibility": "show" });
            let value = http::post_json(&url, &headers, &body, "Gmail")?;
            Ok(json(json!({ "id": value.get("id"), "name": value.get("name") })))
        }
        "gmail_delete_label" => {
            let id = id_arg(args, "id", "label ID")?;
            let url = format!("{BASE}/labels/{id}");
            http::send_json("DELETE", &url, &headers, None, "Gmail")?;
            Ok(format!("Deleted label {id}."))
        }
        _ => Err("Unknown Gmail tool.".to_owned()),
    }
}

fn valid_email(value: &str) -> bool {
    value.len() <= 320
        && value.contains('@')
        && !value.contains(',')
        && !value.chars().any(|c| c.is_whitespace() || c.is_control())
}

fn id_arg<'a>(args: &'a Map<String, Value>, key: &str, what: &str) -> Result<&'a str, String> {
    let value = arg(args, key);
    if !valid_id(value) {
        return Err(format!("Check the {what}."));
    }
    Ok(value)
}

fn search(headers: &[(&str, &str)], query: &str) -> Result<String, String> {
    let url = format!("{BASE}/messages?maxResults=12&q={}", http::percent_encode(query));
    let value = http::get_json(&url, headers, "Gmail")?;
    let ids: Vec<String> = value
        .get("messages")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|m| m.get("id").and_then(Value::as_str))
                .filter(|id| valid_id(id))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    if ids.is_empty() {
        return Ok("No matches.".to_owned());
    }
    let mut chunks = Vec::new();
    for id in ids {
        let url = format!(
            "{BASE}/messages/{id}?format=metadata&metadataHeaders=From&metadataHeaders=Subject&metadataHeaders=Date&fields=id,snippet,payload(headers)"
        );
        match http::get_json(&url, headers, "Gmail") {
            Ok(msg) => chunks.push(format_message(&msg)),
            Err(_) => chunks.push(id),
        }
    }
    Ok(chunks.join("\n\n"))
}

fn format_message(value: &Value) -> String {
    let mut out = String::new();
    let headers = value
        .pointer("/payload/headers")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    for header in headers {
        let name = header.get("name").and_then(Value::as_str).unwrap_or("");
        let val = header.get("value").and_then(Value::as_str).unwrap_or("");
        if matches!(name, "From" | "To" | "Subject" | "Date") {
            out.push_str(name);
            out.push_str(": ");
            out.push_str(val);
            out.push('\n');
        }
    }
    if let Some(snippet) = value.get("snippet").and_then(Value::as_str) {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(snippet);
    }
    if let Some(payload) = value.get("payload") {
        let body = extract_body(payload);
        if !body.trim().is_empty() {
            out.push_str("\n\n");
            out.push_str(body.trim());
        }
    }
    if out.trim().is_empty() {
        value.get("id").and_then(Value::as_str).unwrap_or("(empty message)").to_owned()
    } else {
        out.trim_end().to_owned()
    }
}

fn extract_body(payload: &Value) -> String {
    let mime = payload.get("mimeType").and_then(Value::as_str).unwrap_or("");
    if let Some(data) = payload.pointer("/body/data").and_then(Value::as_str)
        && (mime.starts_with("text/plain") || mime.starts_with("text/html") || mime.is_empty() || mime == "multipart/alternative")
    {
        let cleaned: String = data.chars().filter(|c| !c.is_whitespace()).collect();
        if let Ok(bytes) = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(cleaned.as_bytes())
            .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(cleaned.as_bytes()))
        {
            let text = String::from_utf8_lossy(&bytes);
            if mime.starts_with("text/html") {
                return strip_html(&text);
            }
            return text.into_owned();
        }
    }
    if let Some(parts) = payload.get("parts").and_then(Value::as_array) {
        let mut out = String::new();
        for part in parts {
            let text = extract_body(part);
            if !text.is_empty() {
                if !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(&text);
            }
        }
        return out;
    }
    String::new()
}

fn strip_html(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out
}
