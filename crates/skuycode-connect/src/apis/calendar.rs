//! Google Calendar REST calls: upcoming/search/calendar list plus gated event CRUD.

use serde_json::{Map, Value, json};

use super::{arg, compact, json, opt, valid_id};
use crate::http;

const BASE: &str = "https://www.googleapis.com/calendar/v3";
const EVENTS: &str = "https://www.googleapis.com/calendar/v3/calendars/primary/events";

pub fn run(name: &str, token: &str, args: &Map<String, Value>) -> Result<String, String> {
    let bearer = format!("Bearer {token}");
    let headers = [("Authorization", bearer.as_str())];
    match name {
        "calendar_upcoming" | "calendar_search" => {
            let query = if name == "calendar_search" { arg(args, "query") } else { "" };
            let url = format!(
                "{EVENTS}?maxResults=20&singleEvents=true&orderBy=startTime&fields=items(id,summary,location,start,end,htmlLink)&timeMin={}&q={}",
                http::percent_encode(&rfc3339_now()),
                http::percent_encode(query)
            );
            let value = http::get_json(&url, &headers, "Google Calendar")?;
            let items = value.get("items").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
            Ok(json(compact(items, &["id", "summary", "location", "start.dateTime", "start.date", "end.dateTime", "end.date", "htmlLink"])))
        }
        "calendar_list_calendars" => {
            let url = format!("{BASE}/users/me/calendarList?maxResults=100&fields=items(id,summary,primary,timeZone)");
            let value = http::get_json(&url, &headers, "Google Calendar")?;
            Ok(json(value.get("items").cloned().unwrap_or(json!([]))))
        }
        "calendar_create_event" => {
            let summary = arg(args, "summary").trim();
            let start = arg(args, "start").trim();
            let end = arg(args, "end").trim();
            if summary.is_empty() || summary.len() > 400 {
                return Err("Enter an event title.".to_owned());
            }
            validate_time("start", start)?;
            validate_time("end", end)?;
            let mut body = json!({
                "summary": summary,
                "start": { "dateTime": start },
                "end": { "dateTime": end },
            });
            if let Some(d) = opt(args, "description") {
                body["description"] = json!(d);
            }
            if let Some(l) = opt(args, "location") {
                body["location"] = json!(l);
            }
            let value = http::post_json(EVENTS, &headers, &body, "Google Calendar")?;
            Ok(json(pick_event(&value)))
        }
        "calendar_update_event" => {
            let id = event_id(args)?;
            let mut body = Map::new();
            if let Some(summary) = opt(args, "summary") {
                body.insert("summary".to_owned(), json!(summary));
            }
            if let Some(start) = opt(args, "start") {
                validate_time("start", start)?;
                body.insert("start".to_owned(), json!({ "dateTime": start }));
            }
            if let Some(end) = opt(args, "end") {
                validate_time("end", end)?;
                body.insert("end".to_owned(), json!({ "dateTime": end }));
            }
            if let Some(d) = opt(args, "description") {
                body.insert("description".to_owned(), json!(d));
            }
            if let Some(l) = opt(args, "location") {
                body.insert("location".to_owned(), json!(l));
            }
            if body.is_empty() {
                return Err("Supply at least one field to update.".to_owned());
            }
            let url = format!("{EVENTS}/{id}");
            let value = http::send_json("PATCH", &url, &headers, Some(&Value::Object(body)), "Google Calendar")?;
            Ok(json(pick_event(&value)))
        }
        "calendar_delete_event" => {
            let id = event_id(args)?;
            let url = format!("{EVENTS}/{id}");
            http::send_json("DELETE", &url, &headers, None, "Google Calendar")?;
            Ok(format!("Deleted calendar event {id}."))
        }
        _ => Err("Unknown Google Calendar tool.".to_owned()),
    }
}

fn event_id(args: &Map<String, Value>) -> Result<&str, String> {
    let id = arg(args, "event_id");
    if !valid_id(id) {
        return Err("Check the event ID.".to_owned());
    }
    Ok(id)
}

fn validate_time(name: &str, value: &str) -> Result<(), String> {
    if value.len() < 10 || value.len() > 64 || !value.contains('T') || !value.chars().all(|c| c.is_ascii_digit() || matches!(c, '-' | ':' | 'T' | 'Z' | '+' | '.')) {
        return Err(format!("Use an RFC3339 date-time for {name}."));
    }
    Ok(())
}

fn pick_event(value: &Value) -> Value {
    let mut map = Map::new();
    for key in ["id", "summary", "htmlLink", "status", "start", "end"] {
        if let Some(v) = value.get(key) {
            map.insert(key.to_owned(), v.clone());
        }
    }
    Value::Object(map)
}

/// Current UTC time as `YYYY-MM-DDTHH:MM:SSZ` without an external time crate.
fn rfc3339_now() -> String {
    let secs = rune::time::system_now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (hour, minute, second) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}
