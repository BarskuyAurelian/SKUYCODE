//! Google Slides API: search/read slides plus gated create, add slide and replace text.

use serde_json::{Map, Value, json};

use super::{arg, drive_documents, json, opt, valid_id};
use crate::http;

const API: &str = "https://slides.googleapis.com/v1/presentations";
const SLIDES_MIME: &str = "application/vnd.google-apps.presentation";

pub fn run(name: &str, token: &str, args: &Map<String, Value>) -> Result<String, String> {
    let bearer = format!("Bearer {token}");
    let headers = [("Authorization", bearer.as_str())];
    match name {
        "slides_search" => drive_documents(token, SLIDES_MIME, opt(args, "query").unwrap_or(""), "Google Slides"),
        "slides_read" => {
            let id = presentation_id(args)?;
            let url = format!("{API}/{}", http::encode_path_segment(id));
            let value = http::get_json(&url, &headers, "Google Slides")?;
            let slides = value.get("slides").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
            let mut out = Vec::new();
            for (index, slide) in slides.iter().enumerate() {
                let mut text = String::new();
                if let Some(elements) = slide.get("pageElements").and_then(Value::as_array) {
                    collect_elements(elements, &mut text);
                }
                let text = text.trim();
                out.push(json!({
                    "slide": index + 1,
                    "objectId": slide.get("objectId"),
                    "text": if text.is_empty() { "(no text)" } else { text },
                }));
            }
            Ok(json(json!({
                "presentationId": value.get("presentationId"),
                "title": value.get("title"),
                "revisionId": value.get("revisionId"),
                "slideCount": slides.len(),
                "slides": out,
            })))
        }
        "slides_create" => {
            let title = title_arg(args)?;
            let value = http::post_json(API, &headers, &json!({ "title": title }), "Google Slides")?;
            let id = value.get("presentationId").and_then(Value::as_str).unwrap_or("");
            Ok(json(json!({
                "presentationId": value.get("presentationId"),
                "title": value.get("title"),
                "revisionId": value.get("revisionId"),
                "url": format!("https://docs.google.com/presentation/d/{id}/edit"),
            })))
        }
        "slides_add_slide" => {
            let id = presentation_id(args)?;
            let title = arg(args, "title").trim();
            if title.is_empty() || title.len() > 300 || title.chars().any(|c| c.is_control()) {
                return Err("Enter a slide title.".to_owned());
            }
            let rid = crate::approval::new_request_id();
            if rid.len() < 24 {
                return Err("Could not prepare a new slide ID.".to_owned());
            }
            let slide_id = format!("skuy_slide_{}", &rid[..12]);
            let shape_id = format!("skuy_text_{}", &rid[12..24]);
            let mut combined = title.to_owned();
            if let Some(body) = opt(args, "body") {
                combined.push_str("\n\n");
                combined.push_str(body);
            }
            let body = json!({
                "requests": [
                    {
                        "createSlide": {
                            "objectId": slide_id,
                            "slideLayoutReference": { "predefinedLayout": "BLANK" }
                        }
                    },
                    {
                        "createShape": {
                            "objectId": shape_id,
                            "shapeType": "TEXT_BOX",
                            "elementProperties": {
                                "pageObjectId": slide_id,
                                "size": {
                                    "width": { "magnitude": 8000000, "unit": "EMU" },
                                    "height": { "magnitude": 3800000, "unit": "EMU" }
                                },
                                "transform": {
                                    "scaleX": 1,
                                    "scaleY": 1,
                                    "translateX": 560000,
                                    "translateY": 500000,
                                    "unit": "EMU"
                                }
                            }
                        }
                    },
                    {
                        "insertText": {
                            "objectId": shape_id,
                            "text": combined,
                            "insertionIndex": 0
                        }
                    }
                ]
            });
            let url = format!("{API}/{}:batchUpdate", http::encode_path_segment(id));
            let value = http::post_json(&url, &headers, &body, "Google Slides")?;
            Ok(json(json!({
                "presentationId": value.get("presentationId"),
                "slideObjectId": slide_id,
                "shapeObjectId": shape_id,
                "replies": value.get("replies"),
            })))
        }
        "slides_replace_text" => {
            let id = presentation_id(args)?;
            let find = arg(args, "find");
            let replace = arg(args, "replace");
            let url = format!("{API}/{}:batchUpdate", http::encode_path_segment(id));
            let body = json!({
                "requests": [{
                    "replaceAllText": {
                        "containsText": { "text": find, "matchCase": true },
                        "replaceText": replace
                    }
                }]
            });
            let value = http::post_json(&url, &headers, &body, "Google Slides")?;
            Ok(json(json!({
                "presentationId": value.get("presentationId"),
                "replies": value.get("replies"),
            })))
        }
        _ => Err("Unknown Google Slides tool.".to_owned()),
    }
}

fn presentation_id(args: &Map<String, Value>) -> Result<&str, String> {
    let id = arg(args, "presentation_id");
    if !valid_id(id) {
        return Err("Check the Google Slides presentation ID.".to_owned());
    }
    Ok(id)
}

fn title_arg(args: &Map<String, Value>) -> Result<&str, String> {
    let title = arg(args, "title").trim();
    if title.is_empty() || title.len() > 300 || title.chars().any(|c| c.is_control()) {
        return Err("Enter a presentation title.".to_owned());
    }
    Ok(title)
}

fn collect_elements(elements: &[Value], out: &mut String) {
    for element in elements {
        if let Some(text) = element.pointer("/shape/text") {
            collect_text_elements(text, out);
            out.push('\n');
        } else if let Some(table) = element.get("table")
            && let Some(rows) = table.get("tableRows").and_then(Value::as_array)
        {
            for row in rows {
                for cell in row.get("tableCells").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) {
                    if let Some(text) = cell.get("text") {
                        collect_text_elements(text, out);
                    }
                    out.push('\t');
                }
                out.push('\n');
            }
        }
    }
}

fn collect_text_elements(text: &Value, out: &mut String) {
    if let Some(parts) = text.get("textElements").and_then(Value::as_array) {
        for part in parts {
            if let Some(run) = part.pointer("/textRun/content").and_then(Value::as_str) {
                out.push_str(run);
            }
        }
    }
}
