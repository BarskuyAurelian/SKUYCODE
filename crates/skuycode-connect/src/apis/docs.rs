//! Google Docs API: search/read plain text plus gated create, append and replace.

use serde_json::{Map, Value, json};

use super::{arg, drive_documents, json, opt, valid_id};
use crate::http;

const API: &str = "https://docs.googleapis.com/v1/documents";
const DOC_MIME: &str = "application/vnd.google-apps.document";

pub fn run(name: &str, token: &str, args: &Map<String, Value>) -> Result<String, String> {
    let bearer = format!("Bearer {token}");
    let headers = [("Authorization", bearer.as_str())];
    match name {
        "docs_search" => drive_documents(token, DOC_MIME, opt(args, "query").unwrap_or(""), "Google Docs"),
        "docs_read" => {
            let id = doc_id(args)?;
            let url = format!("{API}/{}", http::encode_path_segment(id));
            let value = http::get_json(&url, &headers, "Google Docs")?;
            let title = value.get("title").and_then(Value::as_str).unwrap_or("");
            let mut text = String::new();
            if let Some(content) = value.pointer("/body/content").and_then(Value::as_array) {
                collect_content(content, &mut text);
            }
            let text = text.trim_end();
            let body = if text.is_empty() { "(empty document)" } else { text };
            Ok(format!("# {title}\n\n{body}"))
        }
        "docs_create" => {
            let title = title_arg(args)?;
            let value = http::post_json(API, &headers, &json!({ "title": title }), "Google Docs")?;
            let id = value.get("documentId").and_then(Value::as_str).unwrap_or("");
            Ok(json(json!({
                "documentId": value.get("documentId"),
                "title": value.get("title"),
                "revisionId": value.get("revisionId"),
                "url": format!("https://docs.google.com/document/d/{id}/edit"),
            })))
        }
        "docs_append_text" => {
            let id = doc_id(args)?;
            let text = arg(args, "text");
            let url = format!("{API}/{}:batchUpdate", http::encode_path_segment(id));
            let body = json!({
                "requests": [{ "insertText": { "endOfSegmentLocation": {}, "text": text } }]
            });
            let value = http::post_json(&url, &headers, &body, "Google Docs")?;
            Ok(json(json!({
                "documentId": value.get("documentId"),
                "replies": value.get("replies"),
            })))
        }
        "docs_replace_text" => {
            let id = doc_id(args)?;
            let find = arg(args, "find");
            let replace = arg(args, "replace");
            let url = format!("{API}/{}:batchUpdate", http::encode_path_segment(id));
            let body = json!({
                "requests": [{
                    "replaceAllText": {
                        "containsText": { "text": find, "matchCase": true },
                        "replaceText": replace,
                    }
                }]
            });
            let value = http::post_json(&url, &headers, &body, "Google Docs")?;
            Ok(json(json!({
                "documentId": value.get("documentId"),
                "replies": value.get("replies"),
            })))
        }
        _ => Err("Unknown Google Docs tool.".to_owned()),
    }
}

fn doc_id(args: &Map<String, Value>) -> Result<&str, String> {
    let id = arg(args, "document_id");
    if !valid_id(id) {
        return Err("Check the Google Doc document ID.".to_owned());
    }
    Ok(id)
}

fn title_arg(args: &Map<String, Value>) -> Result<&str, String> {
    let title = arg(args, "title").trim();
    if title.is_empty() || title.len() > 300 || title.chars().any(|c| c.is_control()) {
        return Err("Enter a document title.".to_owned());
    }
    Ok(title)
}

/// Extracts paragraph and table text from Docs API `StructuralElement` arrays.
fn collect_content(elements: &[Value], out: &mut String) {
    for element in elements {
        if let Some(paragraph) = element.get("paragraph") {
            if let Some(parts) = paragraph.get("elements").and_then(Value::as_array) {
                for part in parts {
                    if let Some(text) = part.pointer("/textRun/content").and_then(Value::as_str) {
                        out.push_str(text);
                    }
                }
            }
        } else if let Some(table) = element.get("table") {
            if let Some(rows) = table.get("tableRows").and_then(Value::as_array) {
                for row in rows {
                    let cells = row.get("tableCells").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
                    let mut first = true;
                    for cell in cells {
                        if !first {
                            out.push('\t');
                        }
                        first = false;
                        if let Some(content) = cell.get("content").and_then(Value::as_array) {
                            collect_content(content, out);
                        }
                    }
                }
            }
        } else if let Some(toc) = element.get("tableOfContents")
            && let Some(content) = toc.get("content").and_then(Value::as_array)
        {
            collect_content(content, out);
        }
    }
}
