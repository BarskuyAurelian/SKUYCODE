//! Google Sheets API: list/search/info/read plus gated create, write, append and clear.

use serde_json::{Map, Value, json};

use super::{arg, compact, drive_documents, json, opt, valid_id};
use crate::http;

const API: &str = "https://sheets.googleapis.com/v4/spreadsheets";
const SHEET_MIME: &str = "application/vnd.google-apps.spreadsheet";

pub fn run(name: &str, token: &str, args: &Map<String, Value>) -> Result<String, String> {
    let bearer = format!("Bearer {token}");
    let headers = [("Authorization", bearer.as_str())];
    match name {
        "sheets_list" => drive_documents(token, SHEET_MIME, "", "Google Sheets"),
        "sheets_search" => drive_documents(token, SHEET_MIME, arg(args, "query"), "Google Sheets"),
        "sheets_info" => {
            let id = sheet_id(args)?;
            let url = format!(
                "{API}/{}?fields=spreadsheetId,properties.title,spreadsheetUrl,sheets.properties",
                http::encode_path_segment(id)
            );
            let value = http::get_json(&url, &headers, "Google Sheets")?;
            let sheets = value.get("sheets").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
            let props = compact(sheets, &["properties.sheetId", "properties.title", "properties.index", "properties.gridProperties.rowCount", "properties.gridProperties.columnCount"]);
            Ok(json(json!({
                "spreadsheetId": value.get("spreadsheetId"),
                "title": value.pointer("/properties/title"),
                "spreadsheetUrl": value.get("spreadsheetUrl"),
                "sheets": props,
            })))
        }
        "sheets_read" => {
            let id = sheet_id(args)?;
            let range = range_arg(args, "range", "A1:Z200")?;
            let url = format!(
                "{API}/{}/values/{}?majorDimension=ROWS",
                http::encode_path_segment(id),
                http::encode_path_segment(range)
            );
            let value = http::get_json(&url, &headers, "Google Sheets")?;
            Ok(json(json!({
                "spreadsheetId": id,
                "range": value.get("range"),
                "majorDimension": value.get("majorDimension"),
                "values": value.get("values").cloned().unwrap_or(json!([])),
            })))
        }
        "sheets_create" => {
            let title = title_arg(args)?;
            let body = json!({ "properties": { "title": title } });
            let value = http::post_json(API, &headers, &body, "Google Sheets")?;
            Ok(json(json!({
                "spreadsheetId": value.get("spreadsheetId"),
                "title": value.pointer("/properties/title"),
                "spreadsheetUrl": value.get("spreadsheetUrl"),
            })))
        }
        "sheets_write" => {
            let id = sheet_id(args)?;
            let range = range_arg(args, "range", "")?;
            let values = parse_values(arg(args, "values"))?;
            let url = format!(
                "{API}/{}/values/{}?valueInputOption=USER_ENTERED",
                http::encode_path_segment(id),
                http::encode_path_segment(range)
            );
            let body = json!({ "majorDimension": "ROWS", "values": values });
            let value = http::send_json("PUT", &url, &headers, Some(&body), "Google Sheets")?;
            Ok(json(json!({
                "spreadsheetId": value.get("spreadsheetId"),
                "updatedRange": value.get("updatedRange"),
                "updatedRows": value.get("updatedRows"),
                "updatedColumns": value.get("updatedColumns"),
                "updatedCells": value.get("updatedCells"),
            })))
        }
        "sheets_append" => {
            let id = sheet_id(args)?;
            let range = range_arg(args, "range", "")?;
            let values = parse_values(arg(args, "values"))?;
            let url = format!(
                "{API}/{}/values/{}:append?valueInputOption=USER_ENTERED&insertDataOption=INSERT_ROWS",
                http::encode_path_segment(id),
                http::encode_path_segment(range)
            );
            let body = json!({ "majorDimension": "ROWS", "values": values });
            let value = http::post_json(&url, &headers, &body, "Google Sheets")?;
            Ok(json(json!({
                "spreadsheetId": value.get("spreadsheetId"),
                "tableRange": value.get("tableRange"),
                "updatedRange": value.pointer("/updates/updatedRange"),
                "updatedRows": value.pointer("/updates/updatedRows"),
                "updatedCells": value.pointer("/updates/updatedCells"),
            })))
        }
        "sheets_clear" => {
            let id = sheet_id(args)?;
            let range = range_arg(args, "range", "")?;
            let url = format!(
                "{API}/{}/values/{}:clear",
                http::encode_path_segment(id),
                http::encode_path_segment(range)
            );
            let value = http::post_json(&url, &headers, &json!({}), "Google Sheets")?;
            Ok(json(value))
        }
        _ => Err("Unknown Google Sheets tool.".to_owned()),
    }
}

fn sheet_id(args: &Map<String, Value>) -> Result<&str, String> {
    let id = arg(args, "spreadsheet_id");
    if !valid_id(id) {
        return Err("Check the spreadsheet ID.".to_owned());
    }
    Ok(id)
}

fn range_arg<'a>(args: &'a Map<String, Value>, key: &str, default: &'a str) -> Result<&'a str, String> {
    let raw = match opt(args, key) {
        Some(value) => value,
        None if !default.is_empty() => default,
        None => return Err("Enter an A1 range such as Sheet1!A1:C2.".to_owned()),
    };
    if raw.len() > 250 || raw.chars().any(|c| c.is_control()) {
        return Err("Enter a valid A1 range such as Sheet1!A1:C2.".to_owned());
    }
    Ok(raw)
}

fn title_arg(args: &Map<String, Value>) -> Result<&str, String> {
    let title = arg(args, "title").trim();
    if title.is_empty() || title.len() > 300 || title.chars().any(|c| c.is_control()) {
        return Err("Enter a spreadsheet title.".to_owned());
    }
    Ok(title)
}

/// Parses tab-separated rows (newline-separated) into a Sheets 2D value array.
fn parse_values(raw: &str) -> Result<Vec<Vec<String>>, String> {
    let mut rows = Vec::new();
    for line in raw.lines() {
        let line = line.trim_end_matches('\r');
        if rows.len() >= 1000 {
            return Err("Limit the write to 1000 rows.".to_owned());
        }
        let cells: Vec<String> = line.split('\t').map(str::to_owned).collect();
        if cells.len() > 100 {
            return Err("Limit each row to 100 columns.".to_owned());
        }
        rows.push(cells);
    }
    while rows.last().is_some_and(|row| row.iter().all(String::is_empty)) {
        rows.pop();
    }
    if rows.is_empty() || rows.iter().all(|row| row.iter().all(String::is_empty)) {
        return Err("Enter at least one row of values.".to_owned());
    }
    Ok(rows)
}
