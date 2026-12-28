//! Figma REST API: read files/nodes/comments/versions plus gated comment post/delete.

use serde_json::{Map, Value, json};

use super::{arg, compact, json, opt};
use crate::http;

const API: &str = "https://api.figma.com/v1";

fn headers(token: &str) -> Vec<(&'static str, String)> {
    vec![("X-Figma-Token", token.to_owned())]
}

fn pairs<'a>(h: &'a [(&'static str, String)]) -> Vec<(&'a str, &'a str)> {
    h.iter().map(|(k, v)| (*k, v.as_str())).collect()
}

pub fn verify(token: &str) -> Result<String, String> {
    let h = headers(token);
    let value = http::get_json(&format!("{API}/me"), &pairs(&h), "Figma")?;
    let label = value
        .get("handle")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| value.get("email").and_then(Value::as_str))
        .unwrap_or("Figma");
    Ok(label.to_owned())
}

fn file_key<'a>(args: &'a Map<String, Value>, key: &str) -> Result<&'a str, String> {
    let value = arg(args, key);
    if value.is_empty() || value.len() > 128 || !value.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        return Err("Check the Figma file key.".to_owned());
    }
    Ok(value)
}

pub fn run(name: &str, token: &str, args: &Map<String, Value>) -> Result<String, String> {
    let h = headers(token);
    let p = pairs(&h);
    match name {
        "figma_get_file" => {
            let key = file_key(args, "file_key")?;
            let value = http::get_json(&format!("{API}/files/{key}?depth=2"), &p, "Figma")?;
            let pages: Vec<Value> = value
                .pointer("/document/children")
                .and_then(Value::as_array)
                .map(|pages| {
                    pages
                        .iter()
                        .map(|page| {
                            json!({
                                "id": page.get("id"),
                                "name": page.get("name"),
                                "children": compact(page.get("children").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]), &["id", "name", "type"]),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            Ok(json(json!({
                "name": value.get("name"),
                "lastModified": value.get("lastModified"),
                "version": value.get("version"),
                "schemaVersion": value.get("schemaVersion"),
                "thumbnailUrl": value.get("thumbnailUrl"),
                "pages": pages,
            })))
        }
        "figma_read_node" => {
            let key = file_key(args, "file_key")?;
            let node_id = arg(args, "node_id");
            if node_id.is_empty() || node_id.len() > 128 || !node_id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | ';' | '-' | '_')) {
                return Err("Check the Figma node ID (for example 1:2).".to_owned());
            }
            let url = format!("{API}/files/{key}/nodes?ids={}", http::percent_encode(node_id));
            let value = http::get_json(&url, &p, "Figma")?;
            Ok(json(value.get("nodes").cloned().unwrap_or(Value::Null)))
        }
        "figma_list_comments" => {
            let key = file_key(args, "file_key")?;
            let value = http::get_json(&format!("{API}/files/{key}/comments"), &p, "Figma")?;
            let rows = value.get("comments").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
            let out: Vec<Value> = rows
                .iter()
                .map(|c| {
                    json!({
                        "id": c.get("id"),
                        "message": c.get("message"),
                        "user": c.pointer("/user/handle"),
                        "created_at": c.get("created_at"),
                        "resolved_at": c.get("resolved_at"),
                    })
                })
                .collect();
            Ok(json(Value::Array(out)))
        }
        "figma_list_versions" => {
            let key = file_key(args, "file_key")?;
            let value = http::get_json(&format!("{API}/files/{key}/versions"), &p, "Figma")?;
            let rows = value.get("versions").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
            let out: Vec<Value> = rows
                .iter()
                .map(|v| {
                    json!({
                        "id": v.get("id"),
                        "created_at": v.get("created_at"),
                        "label": v.get("label"),
                        "description": v.get("description"),
                        "user": v.pointer("/user/handle"),
                    })
                })
                .collect();
            Ok(json(Value::Array(out)))
        }
        "figma_post_comment" => {
            let key = file_key(args, "file_key")?;
            let message = opt(args, "message").ok_or_else(|| "Enter a comment message.".to_owned())?;
            let value = http::post_json(&format!("{API}/files/{key}/comments"), &p, &json!({ "message": message }), "Figma")?;
            Ok(json(json!({ "id": value.get("id"), "message": value.get("message") })))
        }
        "figma_delete_comment" => {
            let key = file_key(args, "file_key")?;
            let comment = arg(args, "comment_id");
            if comment.is_empty() || comment.len() > 64 || !comment.chars().all(|c| c.is_ascii_digit()) {
                return Err("Check the Figma comment ID.".to_owned());
            }
            let url = format!("{API}/files/{key}/comments/{comment}");
            http::send_json("DELETE", &url, &p, None, "Figma")?;
            Ok(format!("Deleted Figma comment {comment}."))
        }
        _ => Err("Unknown Figma tool.".to_owned()),
    }
}
