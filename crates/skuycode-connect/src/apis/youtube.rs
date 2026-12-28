//! YouTube Data API v3: search/read videos, channels and comments plus gated comment/update.

use serde_json::{Map, Value, json};

use super::{arg, args_opt_number, compact, json, opt};
use crate::http;

const API: &str = "https://www.googleapis.com/youtube/v3";

fn get(token: &str, path: &str) -> Result<Value, String> {
    let bearer = format!("Bearer {token}");
    http::get_json(&format!("{API}{path}"), &[("Authorization", bearer.as_str())], "YouTube")
}

pub fn run(name: &str, token: &str, args: &Map<String, Value>) -> Result<String, String> {
    match name {
        "youtube_search" => {
            let query = arg(args, "query").trim();
            if query.is_empty() || query.chars().count() > 200 || query.chars().any(char::is_control) {
                return Err("Enter a YouTube search query.".to_owned());
            }
            let url = format!(
                "/search?part=snippet&type=video&maxResults=10&q={}",
                http::percent_encode(query)
            );
            let value = get(token, &url)?;
            let items = value.get("items").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
            Ok(json(compact(
                items,
                &[
                    "id.videoId",
                    "snippet.title",
                    "snippet.channelTitle",
                    "snippet.publishedAt",
                    "snippet.description",
                ],
            )))
        }
        "youtube_video" => {
            let id = video_id(args)?;
            let url = format!(
                "/videos?part=snippet,statistics,contentDetails,status&id={}",
                http::percent_encode(id)
            );
            let value = get(token, &url)?;
            let items = value.get("items").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
            Ok(json(compact(
                items,
                &[
                    "id",
                    "snippet.title",
                    "snippet.channelTitle",
                    "snippet.publishedAt",
                    "snippet.description",
                    "snippet.tags",
                    "snippet.categoryId",
                    "contentDetails.duration",
                    "status.privacyStatus",
                    "statistics.viewCount",
                    "statistics.likeCount",
                    "statistics.commentCount",
                ],
            )))
        }
        "youtube_channel" => {
            let value = get(token, "/channels?part=snippet,statistics,contentDetails&mine=true")?;
            let items = value.get("items").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
            if items.is_empty() {
                return Ok("No YouTube channel is available for this Google account.".to_owned());
            }
            Ok(json(compact(
                items,
                &[
                    "id",
                    "snippet.title",
                    "snippet.customUrl",
                    "snippet.description",
                    "statistics.subscriberCount",
                    "statistics.videoCount",
                    "statistics.viewCount",
                    "contentDetails.relatedPlaylists.uploads",
                ],
            )))
        }
        "youtube_channel_videos" => {
            let limit = args_opt_number(args, "limit").unwrap_or(10).clamp(1, 25);
            let channel = get(token, "/channels?part=contentDetails&mine=true")?;
            let uploads = channel
                .pointer("/items/0/contentDetails/relatedPlaylists/uploads")
                .and_then(Value::as_str)
                .unwrap_or("");
            if uploads.is_empty() {
                return Ok("No YouTube uploads playlist is available for this account.".to_owned());
            }
            let url = format!(
                "/playlistItems?part=snippet,contentDetails&playlistId={}&maxResults={limit}",
                http::percent_encode(uploads)
            );
            let value = get(token, &url)?;
            let items = value.get("items").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
            Ok(json(compact(
                items,
                &[
                    "snippet.title",
                    "snippet.publishedAt",
                    "snippet.resourceId.videoId",
                    "snippet.description",
                ],
            )))
        }
        "youtube_comments" => {
            let id = video_id(args)?;
            let limit = args_opt_number(args, "limit").unwrap_or(20).clamp(1, 50);
            let url = format!(
                "/commentThreads?part=snippet&videoId={}&maxResults={limit}&order=relevance&textFormat=plainText",
                http::percent_encode(id)
            );
            let value = get(token, &url)?;
            let items = value.get("items").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
            Ok(json(compact(
                items,
                &[
                    "id",
                    "snippet.topLevelComment.id",
                    "snippet.topLevelComment.snippet.authorDisplayName",
                    "snippet.topLevelComment.snippet.textOriginal",
                    "snippet.topLevelComment.snippet.publishedAt",
                    "snippet.topLevelComment.snippet.likeCount",
                    "snippet.totalReplyCount",
                ],
            )))
        }
        "youtube_comment" => {
            let id = video_id(args)?;
            let text = arg(args, "text").trim();
            if text.is_empty()
                || text.chars().count() > 10_000
                || text.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
            {
                return Err("Enter a comment under 10,000 characters.".to_owned());
            }
            let bearer = format!("Bearer {token}");
            let body = json!({
                "snippet": {
                    "videoId": id,
                    "topLevelComment": { "snippet": { "textOriginal": text } }
                }
            });
            let url = format!("{API}/commentThreads?part=snippet");
            let value = http::post_json(&url, &[("Authorization", bearer.as_str())], &body, "YouTube")?;
            Ok(json(json!({
                "id": value.get("id"),
                "videoId": value.pointer("/snippet/videoId"),
                "author": value.pointer("/snippet/topLevelComment/snippet/authorDisplayName"),
                "text": value.pointer("/snippet/topLevelComment/snippet/textOriginal"),
            })))
        }
        "youtube_update_video" => update_video(token, args),
        _ => Err("Unknown YouTube tool.".to_owned()),
    }
}

fn video_id(args: &Map<String, Value>) -> Result<&str, String> {
    let id = arg(args, "video_id").trim();
    if id.is_empty() || id.len() > 64 || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        return Err("Check the YouTube video ID.".to_owned());
    }
    Ok(id)
}

fn update_video(token: &str, args: &Map<String, Value>) -> Result<String, String> {
    let id = video_id(args)?;
    let title = opt(args, "title");
    let description = opt(args, "description");
    let privacy = opt(args, "privacy");
    if title.is_none() && description.is_none() && privacy.is_none() {
        return Err("Supply a new title, description or privacy status.".to_owned());
    }
    if let Some(title) = title
        && (title.chars().count() > 100 || title.chars().any(char::is_control))
    {
        return Err("YouTube titles must be 100 characters or fewer.".to_owned());
    }
    if let Some(description) = description
        && (description.chars().count() > 5_000
            || description.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')))
    {
        return Err("YouTube descriptions must be 5,000 characters or fewer.".to_owned());
    }
    if let Some(privacy) = privacy
        && !matches!(privacy, "private" | "unlisted" | "public")
    {
        return Err("Privacy must be private, unlisted or public.".to_owned());
    }
    let current = get(token, &format!("/videos?part=snippet,status&id={}", http::percent_encode(id)))?;
    let Some(item) = current.pointer("/items/0") else {
        return Err("That YouTube video was not found or is not accessible.".to_owned());
    };
    let current_snippet = item.get("snippet").cloned().unwrap_or_else(|| json!({}));
    let current_status = item.get("status").cloned().unwrap_or_else(|| json!({}));
    let mut body = Map::new();
    body.insert("id".to_owned(), json!(id));
    let mut parts: Vec<&str> = Vec::new();
    if title.is_some() || description.is_some() {
        parts.push("snippet");
        let category = current_snippet
            .get("categoryId")
            .and_then(Value::as_str)
            .ok_or_else(|| "The video's category is missing; cannot update its metadata.".to_owned())?;
        let mut snippet = Map::new();
        snippet.insert("title".to_owned(), json!(title.unwrap_or_else(|| current_snippet.get("title").and_then(Value::as_str).unwrap_or(""))));
        snippet.insert(
            "description".to_owned(),
            json!(description.unwrap_or_else(|| current_snippet.get("description").and_then(Value::as_str).unwrap_or(""))),
        );
        snippet.insert("categoryId".to_owned(), json!(category));
        for key in ["tags", "defaultLanguage", "defaultAudioLanguage"] {
            if let Some(value) = current_snippet.get(key).filter(|v| !v.is_null()) {
                snippet.insert(key.to_owned(), value.clone());
            }
        }
        body.insert("snippet".to_owned(), Value::Object(snippet));
    }
    if privacy.is_some() {
        parts.push("status");
        let mut status = Map::new();
        status.insert("privacyStatus".to_owned(), json!(privacy));
        for key in ["embeddable", "license", "publicStatsViewable", "selfDeclaredMadeForKids", "containsSyntheticMedia"] {
            if let Some(value) = current_status.get(key).filter(|v| !v.is_null()) {
                status.insert(key.to_owned(), value.clone());
            }
        }
        body.insert("status".to_owned(), Value::Object(status));
    }
    let bearer = format!("Bearer {token}");
    let url = format!("{API}/videos?part={}", parts.join(","));
    let value = http::send_json("PUT", &url, &[("Authorization", bearer.as_str())], Some(&Value::Object(body)), "YouTube")?;
    let mut out = Map::new();
    for key in ["id", "snippet.title", "snippet.description", "status.privacyStatus"] {
        if let Some(field) = value.pointer(&format!("/{}", key.replace('.', "/"))) {
            out.insert(key.to_owned(), field.clone());
        }
    }
    Ok(json(Value::Object(out)))
}
