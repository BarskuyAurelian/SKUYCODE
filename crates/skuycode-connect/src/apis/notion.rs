//! Notion API (version 2022-06-28): search and read pages/databases, gated create/update/append/archive.

use serde_json::{Map, Value, json};

use super::{arg, json, opt, truncate_utf8, valid_id};
use crate::http;

const API: &str = "https://api.notion.com/v1";
const VERSION: &str = "2022-06-28";

fn headers(token: &str) -> Vec<(&'static str, String)> {
    vec![
        ("Authorization", format!("Bearer {token}")),
        ("Notion-Version", VERSION.to_owned()),
        ("Content-Type", "application/json".to_owned()),
    ]
}

fn pairs<'a>(h: &'a [(&'static str, String)]) -> Vec<(&'a str, &'a str)> {
    h.iter().map(|(k, v)| (*k, v.as_str())).collect()
}

fn id_arg<'a>(args: &'a Map<String, Value>, key: &str, what: &str) -> Result<&'a str, String> {
    let value = arg(args, key);
    if !valid_id(value) {
        return Err(format!("Check the {what}."));
    }
    Ok(value)
}

pub fn verify(token: &str) -> Result<String, String> {
    let h = headers(token);
    let value = http::get_json(&format!("{API}/users/me"), &pairs(&h), "Notion")?;
    let name = value.get("name").and_then(Value::as_str).or_else(|| value.get("bot").and_then(|b| b.get("owner").and_then(|o| o.get("workspace_name")).and_then(Value::as_str))).unwrap_or("");
    Ok(if name.is_empty() { "Notion".to_owned() } else { name.to_owned() })
}

pub fn run(name: &str, token: &str, args: &Map<String, Value>) -> Result<String, String> {
    let h = headers(token);
    let p = pairs(&h);
    match name {
        "notion_search" => {
            let body = json!({ "query": arg(args, "query"), "page_size": 25 });
            let value = http::post_json(&format!("{API}/search"), &p, &body, "Notion")?;
            let rows = value.get("results").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
            let out: Vec<Value> = rows
                .iter()
                .map(|item| {
                    json!({
                        "id": item.get("id"),
                        "object": item.get("object"),
                        "url": item.get("url"),
                        "title": title_of(item),
                    })
                })
                .collect();
            Ok(json(Value::Array(out)))
        }
        "notion_read_page" => read_page(&p, id_arg(args, "page_id", "page ID")?),
        "notion_read_database" => {
            let id = id_arg(args, "database_id", "database ID")?;
            let value = http::get_json(&format!("{API}/databases/{id}"), &p, "Notion")?;
            let props = value.get("properties").and_then(Value::as_object);
            let names: Vec<Value> = props
                .map(|m| m.iter().map(|(k, v)| json!({ "name": k, "type": v.get("type") })).collect())
                .unwrap_or_default();
            Ok(json(json!({ "id": value.get("id"), "title": title_of(&value), "url": value.get("url"), "properties": names })))
        }
        "notion_query_database" => {
            let id = id_arg(args, "database_id", "database ID")?;
            let body = json!({ "page_size": 25 });
            let value = http::post_json(&format!("{API}/databases/{id}/query"), &p, &body, "Notion")?;
            let rows = value.get("results").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
            let out: Vec<Value> = rows
                .iter()
                .map(|item| json!({ "id": item.get("id"), "url": item.get("url"), "title": title_of(item) }))
                .collect();
            Ok(json(Value::Array(out)))
        }
        "notion_create_page" => create_page(&p, args),
        "notion_update_page" => update_page(&p, args),
        "notion_append_blocks" => {
            let id = id_arg(args, "page_id", "page ID")?;
            let body = json!({ "children": [paragraph(arg(args, "content"))] });
            let value = http::send_json("PATCH", &format!("{API}/blocks/{id}/children"), &p, Some(&body), "Notion")?;
            Ok(json(json!({ "page_id": id, "appended": value.get("results").and_then(Value::as_array).map(Vec::len) })))
        }
        "notion_delete_page" => {
            let id = id_arg(args, "page_id", "page ID")?;
            let body = json!({ "archived": true });
            let value = http::send_json("PATCH", &format!("{API}/pages/{id}"), &p, Some(&body), "Notion")?;
            Ok(json(json!({ "id": value.get("id"), "archived": value.get("archived") })))
        }
        _ => Err("Unknown Notion tool.".to_owned()),
    }
}

fn read_page(p: &[(&str, &str)], id: &str) -> Result<String, String> {
    let page = http::get_json(&format!("{API}/pages/{id}"), p, "Notion")?;
    let children = http::get_json(&format!("{API}/blocks/{id}/children?page_size=100"), p, "Notion")?;
    let blocks = children.get("results").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
    let mut text = String::new();
    let title = title_of(&page);
    text.push_str(&title);
    if let Some(url) = page.get("url").and_then(Value::as_str) {
        text.push_str(&format!("\n{url}"));
    }
    for block in blocks {
        let kind = block.get("type").and_then(Value::as_str).unwrap_or("");
        let rich = block.get(kind).and_then(|b| b.get("rich_text")).and_then(Value::as_array);
        let line: String = rich
            .map(|items| items.iter().filter_map(|r| r.get("plain_text").and_then(Value::as_str)).collect::<Vec<_>>().join(""))
            .unwrap_or_default();
        if kind == "child_page" {
            text.push_str(&format!("\n- [page] {}", block.pointer("/child_page/title").and_then(Value::as_str).unwrap_or("")));
        } else if !line.is_empty() {
            text.push('\n');
            text.push_str(&line);
        }
    }
    Ok(truncate_utf8(&text, 48_000))
}

fn create_page(p: &[(&str, &str)], args: &Map<String, Value>) -> Result<String, String> {
    let parent_id = id_arg(args, "parent_id", "parent page or database ID")?;
    let title = arg(args, "title");
    let db_probe = http::get_json(&format!("{API}/databases/{parent_id}"), p, "Notion");
    let (parent, title_key) = match &db_probe {
        Ok(db) => {
            let key = db
                .get("properties")
                .and_then(Value::as_object)
                .and_then(|props| props.iter().find(|(_, v)| v.get("type").and_then(Value::as_str) == Some("title")).map(|(k, _)| k.clone()))
                .unwrap_or_else(|| "Name".to_owned());
            (json!({ "database_id": parent_id }), key)
        }
        Err(_) => {
            http::get_json(&format!("{API}/pages/{parent_id}"), p, "Notion")?;
            (json!({ "page_id": parent_id }), "title".to_owned())
        }
    };
    let mut body = json!({
        "parent": parent,
        "properties": { title_key: { "title": [{ "text": { "content": title } }] } },
    });
    if let Some(content) = opt(args, "content") {
        body["children"] = json!([paragraph(content)]);
    }
    let value = http::post_json(&format!("{API}/pages"), p, &body, "Notion")?;
    Ok(json(json!({ "id": value.get("id"), "url": value.get("url") })))
}

fn update_page(p: &[(&str, &str)], args: &Map<String, Value>) -> Result<String, String> {
    let id = id_arg(args, "page_id", "page ID")?;
    let mut body = Map::new();
    if let Some(title) = opt(args, "title") {
        let page = http::get_json(&format!("{API}/pages/{id}"), p, "Notion")?;
        let key = page
            .get("properties")
            .and_then(Value::as_object)
            .and_then(|props| props.iter().find(|(_, v)| v.get("type").and_then(Value::as_str) == Some("title")).map(|(k, _)| k.clone()))
            .unwrap_or_else(|| "title".to_owned());
        let mut props = Map::new();
        props.insert(key, json!({ "title": [{ "text": { "content": title } }] }));
        body.insert("properties".to_owned(), Value::Object(props));
    }
    if let Some(archived) = opt(args, "archived") {
        let flag = match archived {
            "true" => true,
            "false" => false,
            _ => return Err("archived must be true or false.".to_owned()),
        };
        body.insert("archived".to_owned(), json!(flag));
    }
    if body.is_empty() {
        return Err("Supply a new title or archived state.".to_owned());
    }
    let value = http::send_json("PATCH", &format!("{API}/pages/{id}"), p, Some(&Value::Object(body)), "Notion")?;
    Ok(json(json!({ "id": value.get("id"), "url": value.get("url"), "archived": value.get("archived"), "title": title_of(&value) })))
}

fn paragraph(content: &str) -> Value {
    let chunks: Vec<Value> = content
        .chars()
        .collect::<Vec<_>>()
        .chunks(1800)
        .map(|chunk| {
            let text: String = chunk.iter().collect();
            json!({ "type": "text", "text": { "content": text } })
        })
        .collect();
    json!({ "object": "block", "type": "paragraph", "paragraph": { "rich_text": chunks } })
}

/// Extracts a human title from either a page (`properties` title field) or a database (`title` array).
fn title_of(item: &Value) -> String {
    if let Some(title) = item.get("title").and_then(Value::as_array) {
        let text: String = title.iter().filter_map(|r| r.get("plain_text").and_then(Value::as_str)).collect();
        if !text.is_empty() {
            return text;
        }
    }
    if let Some(props) = item.get("properties").and_then(Value::as_object) {
        for prop in props.values() {
            if let Some(items) = prop.get("title").and_then(Value::as_array) {
                let text: String = items.iter().filter_map(|r| r.get("plain_text").and_then(Value::as_str)).collect();
                if !text.is_empty() {
                    return text;
                }
            }
        }
    }
    if let Some(name) = item.get("name").and_then(Value::as_str) {
        return name.to_owned();
    }
    item.get("id").and_then(Value::as_str).unwrap_or("(untitled)").to_owned()
}
