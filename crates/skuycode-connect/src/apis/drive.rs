//! Google Drive REST calls: search/read plus gated folder, upload, rename, share and delete.

use serde_json::{Map, Value, json};

use super::{arg, compact, json, opt, valid_id};
use crate::http;

const FILES: &str = "https://www.googleapis.com/drive/v3/files";
const UPLOAD: &str = "https://www.googleapis.com/upload/drive/v3/files?uploadType=multipart";

pub fn run(name: &str, token: &str, args: &Map<String, Value>) -> Result<String, String> {
    if name == "drive_upload_text" {
        return upload_text(token, args);
    }
    let bearer = format!("Bearer {token}");
    let headers = [("Authorization", bearer.as_str())];
    match name {
        "drive_search" => {
            let query = arg(args, "query");
            let escaped = query.replace('\\', "\\\\").replace('\'', "\\'");
            let q = format!("trashed = false and name contains '{escaped}'");
            let url = format!(
                "{FILES}?pageSize=25&fields=files(id,name,mimeType,webViewLink,modifiedTime)&q={}",
                http::percent_encode(&q)
            );
            let value = http::get_json(&url, &headers, "Google Drive")?;
            let files = value.get("files").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
            Ok(json(compact(files, &["id", "name", "mimeType", "webViewLink", "modifiedTime"])))
        }
        "drive_read_doc" => {
            let id = id_arg(args)?;
            let url = format!("{FILES}/{id}/export?mimeType=text%2Fplain");
            let resp = http::request_ok("GET", &url, &headers, None, "Google Drive")?;
            Ok(resp.text())
        }
        "drive_read_file" => {
            let id = id_arg(args)?;
            let meta_url = format!("{FILES}/{id}?fields=id,name,mimeType,size,webViewLink,modifiedTime,description");
            let meta = http::get_json(&meta_url, &headers, "Google Drive")?;
            let mime = meta.get("mimeType").and_then(Value::as_str).unwrap_or("");
            if mime.starts_with("application/vnd.google-apps.") {
                if mime == "application/vnd.google-apps.document" {
                    let url = format!("{FILES}/{id}/export?mimeType=text%2Fplain");
                    let text = http::request_ok("GET", &url, &headers, None, "Google Drive")?.text();
                    return Ok(format!("{}\n\n---\n{text}", json(meta)));
                }
                return Ok(json(meta));
            }
            if mime.starts_with("text/") || mime == "application/json" || mime == "application/x-yaml" {
                let url = format!("{FILES}/{id}?alt=media");
                let text = http::request_ok("GET", &url, &headers, None, "Google Drive")?.text();
                let clipped: String = text.chars().take(40_000).collect();
                return Ok(format!("{}\n\n---\n{clipped}", json(meta)));
            }
            Ok(json(meta))
        }
        "drive_create_folder" => {
            let name = arg(args, "name").trim();
            if name.is_empty() || name.len() > 300 {
                return Err("Enter a folder name.".to_owned());
            }
            let mut body = json!({ "name": name, "mimeType": "application/vnd.google-apps.folder" });
            if let Some(parent) = opt(args, "parent_id") {
                validate_optional_id(parent)?;
                body["parents"] = json!([parent]);
            }
            let url = format!("{FILES}?fields=id,name,mimeType,webViewLink");
            let value = http::post_json(&url, &headers, &body, "Google Drive")?;
            Ok(json(value))
        }
        "drive_rename" => {
            let id = id_arg(args)?;
            let name = arg(args, "name").trim();
            if name.is_empty() || name.len() > 300 {
                return Err("Enter a file name.".to_owned());
            }
            let url = format!("{FILES}/{id}?fields=id,name,webViewLink");
            let value = http::send_json("PATCH", &url, &headers, Some(&json!({ "name": name })), "Google Drive")?;
            Ok(json(value))
        }
        "drive_share" => {
            let id = id_arg(args)?;
            let email = arg(args, "email").trim();
            if !email.contains('@') || email.chars().any(|c| c.is_whitespace() || c.is_control()) {
                return Err("Enter a recipient email address.".to_owned());
            }
            let role = match opt(args, "role").unwrap_or("reader") {
                "reader" | "commenter" | "writer" => opt(args, "role").unwrap_or("reader"),
                _ => return Err("Role must be reader, commenter or writer.".to_owned()),
            };
            let url = format!("{FILES}/{id}/permissions?fields=id,type,role,emailAddress");
            let body = json!({ "type": "user", "role": role, "emailAddress": email });
            let value = http::post_json(&url, &headers, &body, "Google Drive")?;
            Ok(json(value))
        }
        "drive_delete" => {
            let id = id_arg(args)?;
            let url = format!("{FILES}/{id}");
            http::send_json("DELETE", &url, &headers, None, "Google Drive")?;
            Ok(format!("Deleted Drive file {id}."))
        }
        _ => Err("Unknown Google Drive tool.".to_owned()),
    }
}

fn id_arg(args: &Map<String, Value>) -> Result<&str, String> {
    let id = arg(args, "id");
    if !valid_id(id) {
        return Err("Check the file ID.".to_owned());
    }
    Ok(id)
}

fn validate_optional_id(id: &str) -> Result<(), String> {
    if !valid_id(id) {
        return Err("Check the parent folder ID.".to_owned());
    }
    Ok(())
}

fn upload_text(token: &str, args: &Map<String, Value>) -> Result<String, String> {
    let name = arg(args, "name").trim();
    if name.is_empty() || name.len() > 300 {
        return Err("Enter a file name.".to_owned());
    }
    let content = arg(args, "content");
    let mime = opt(args, "mime_type").unwrap_or("text/plain");
    if !(mime.starts_with("text/") || mime == "application/json" || mime == "application/x-yaml") {
        return Err("MIME type must be a text type.".to_owned());
    }
    let mut metadata = json!({ "name": name, "mimeType": mime });
    if let Some(parent) = opt(args, "parent_id") {
        validate_optional_id(parent)?;
        metadata["parents"] = json!([parent]);
    }
    let boundary = format!("skuycode_{}", crate::approval::new_request_id());
    let mut body = format!(
        "--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{metadata}\r\n--{boundary}\r\nContent-Type: {mime}\r\n\r\n{content}\r\n--{boundary}--\r\n"
    );
    let auth = format!("Bearer {token}");
    let content_type = format!("multipart/related; boundary={boundary}");
    let headers = [("Authorization", auth.as_str()), ("Content-Type", content_type.as_str())];
    let resp = http::request_ok("POST", UPLOAD, &headers, Some(&Value::String(std::mem::take(&mut body))), "Google Drive")?;
    let value: Value = resp.json().map_err(|_| "Google Drive returned an unreadable upload response.".to_owned())?;
    Ok(json(json!({ "id": value.get("id"), "name": value.get("name"), "webViewLink": value.get("webViewLink") })))
}
