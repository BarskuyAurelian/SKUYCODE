//! Slack Web API: search/read channels and threads, gated send/edit/delete/reaction.

use serde_json::{Map, Value, json};

use super::{arg, args_opt_number, json, valid_id};
use crate::http;

const API: &str = "https://slack.com/api";

fn call(token: &str, method: &str, body: Value) -> Result<Value, String> {
    let auth = format!("Bearer {token}");
    let headers = [("Authorization", auth.as_str()), ("Content-Type", "application/json; charset=utf-8")];
    let value = http::post_json(&format!("{API}/{method}"), &headers, &body, "Slack")?;
    if value.get("ok").and_then(Value::as_bool) != Some(true) {
        let error = value.get("error").and_then(Value::as_str).unwrap_or("request failed");
        let hint = match error {
            "missing_scope" | "not_allowed_token_type" => " (add the required Slack OAuth scopes or use a user token)",
            "invalid_auth" | "not_authed" => " (reconnect Slack)",
            _ => "",
        };
        return Err(format!("Slack: {error}{hint}"));
    }
    Ok(value)
}

pub fn verify(token: &str) -> Result<String, String> {
    let value = call(token, "auth.test", json!({}))?;
    let user = value.get("user").and_then(Value::as_str).unwrap_or("");
    let team = value.get("team").and_then(Value::as_str).unwrap_or("");
    Ok(match (user.is_empty(), team.is_empty()) {
        (false, false) => format!("{user} ({team})"),
        (false, true) => user.to_owned(),
        (true, false) => team.to_owned(),
        _ => "Slack".to_owned(),
    })
}

pub fn run(name: &str, token: &str, args: &Map<String, Value>) -> Result<String, String> {
    match name {
        "slack_search" => {
            let value = call(token, "search.messages", json!({ "query": arg(args, "query"), "count": 15 }))?;
            let matches = value
                .pointer("/messages/matches")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let out: Vec<Value> = matches
                .iter()
                .map(|m| {
                    json!({
                        "channel": m.pointer("/channel/name"),
                        "user": m.get("username").or_else(|| m.get("user")),
                        "text": m.get("text"),
                        "ts": m.get("ts"),
                        "permalink": m.get("permalink"),
                    })
                })
                .collect();
            Ok(json(Value::Array(out)))
        }
        "slack_list_channels" => {
            let value = call(token, "conversations.list", json!({ "types": "public_channel,private_channel", "limit": 100, "exclude_archived": true }))?;
            let rows = value.get("channels").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
            let out: Vec<Value> = rows
                .iter()
                .map(|c| json!({ "id": c.get("id"), "name": c.get("name"), "is_private": c.get("is_private") }))
                .collect();
            Ok(json(Value::Array(out)))
        }
        "slack_read_channel" => {
            let channel = channel_arg(args, "channel_id")?;
            let limit = args_opt_number(args, "limit").unwrap_or(20).clamp(1, 100);
            let value = call(token, "conversations.history", json!({ "channel": channel, "limit": limit }))?;
            Ok(json(compact_messages(value.get("messages"))))
        }
        "slack_read_thread" => {
            let channel = channel_arg(args, "channel_id")?;
            let ts = arg(args, "thread_ts");
            if ts.is_empty() || !ts.chars().all(|c| c.is_ascii_digit() || c == '.') {
                return Err("Check the thread timestamp.".to_owned());
            }
            let value = call(token, "conversations.replies", json!({ "channel": channel, "ts": ts, "limit": 50 }))?;
            Ok(json(compact_messages(value.get("messages"))))
        }
        "slack_send_message" => {
            let channel = channel_arg(args, "channel")?;
            let value = call(token, "chat.postMessage", json!({ "channel": channel, "text": arg(args, "text") }))?;
            Ok(json(json!({ "channel": value.get("channel"), "ts": value.get("ts") })))
        }
        "slack_edit_message" => {
            let channel = channel_arg(args, "channel")?;
            let ts = timestamp_arg(args)?;
            let value = call(token, "chat.update", json!({ "channel": channel, "ts": ts, "text": arg(args, "text") }))?;
            Ok(json(json!({ "channel": value.get("channel"), "ts": value.get("ts") })))
        }
        "slack_delete_message" => {
            let channel = channel_arg(args, "channel")?;
            let ts = timestamp_arg(args)?;
            let value = call(token, "chat.delete", json!({ "channel": channel, "ts": ts }))?;
            Ok(json(json!({ "channel": value.get("channel"), "ts": value.get("ts") })))
        }
        "slack_add_reaction" => {
            let channel = channel_arg(args, "channel")?;
            let ts = timestamp_arg(args)?;
            let raw = arg(args, "emoji").trim_matches(':');
            if raw.is_empty() || raw.len() > 60 || !raw.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '-')) {
                return Err("Use an emoji name such as thumbsup.".to_owned());
            }
            call(token, "reactions.add", json!({ "channel": channel, "timestamp": ts, "name": raw }))?;
            Ok(format!("Reacted with :{raw}:."))
        }
        _ => Err("Unknown Slack tool.".to_owned()),
    }
}

fn channel_arg<'a>(args: &'a Map<String, Value>, key: &str) -> Result<&'a str, String> {
    let value = arg(args, key);
    if !valid_id(value) {
        return Err("Check the channel ID.".to_owned());
    }
    Ok(value)
}

fn timestamp_arg(args: &Map<String, Value>) -> Result<&str, String> {
    let ts = arg(args, "ts");
    if ts.is_empty() || ts.len() > 40 || !ts.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return Err("Check the message timestamp.".to_owned());
    }
    Ok(ts)
}

fn compact_messages(value: Option<&Value>) -> Value {
    let rows = value.and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
    Value::Array(
        rows.iter()
            .map(|m| {
                json!({
                    "ts": m.get("ts"),
                    "user": m.get("user"),
                    "text": m.get("text"),
                    "thread_ts": m.get("thread_ts"),
                    "reply_count": m.get("reply_count"),
                })
            })
            .collect(),
    )
}
