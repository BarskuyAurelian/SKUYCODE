//! Linear GraphQL API: read issues/teams/projects and gated create/update/comment/close.

use serde_json::{Map, Value, json};

use super::{arg, json, opt};
use crate::http;

const GRAPHQL: &str = "https://api.linear.app/graphql";

fn auth_header(token: &str) -> String {
    // Linear personal API keys (`lin_api_…`) use a bare Authorization header; OAuth tokens use Bearer.
    if token.starts_with("lin_oauth_") || token.starts_with("eyJ") {
        format!("Bearer {token}")
    } else {
        token.to_owned()
    }
}

fn query(token: &str, body: Value) -> Result<Value, String> {
    let auth = auth_header(token);
    let headers = [("Authorization", auth.as_str())];
    let value = http::post_json(GRAPHQL, &headers, &body, "Linear")?;
    if let Some(errors) = value.get("errors").and_then(Value::as_array)
        && !errors.is_empty()
    {
        let message = errors[0].get("message").and_then(Value::as_str).unwrap_or("Linear rejected the request.");
        return Err(format!("Linear: {}", message.chars().take(240).collect::<String>()));
    }
    Ok(value.get("data").cloned().unwrap_or(Value::Null))
}

pub fn verify(token: &str) -> Result<String, String> {
    let data = query(token, json!({ "query": "{ viewer { name email } }" }))?;
    let name = data
        .pointer("/viewer/name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| data.pointer("/viewer/email").and_then(Value::as_str))
        .unwrap_or("Linear");
    Ok(name.to_owned())
}

pub fn run(name: &str, token: &str, args: &Map<String, Value>) -> Result<String, String> {
    match name {
        "linear_list_issues" => {
            let filter = opt(args, "query").map(|q| json!({ "title": { "containsIgnoreCase": q } }));
            let data = query(
                token,
                json!({
                    "query": "query($filter: IssueFilter) { issues(first: 30, filter: $filter) { nodes { id identifier title state { name } priority url updatedAt team { key name } } } }",
                    "variables": { "filter": filter },
                }),
            )?;
            Ok(json(data.get("issues").cloned().unwrap_or(json!({ "nodes": [] }))))
        }
        "linear_read_issue" => {
            let data = query(
                token,
                json!({
                    "query": "query($id: String!) { issue(id: $id) { id identifier title description priority url state { name } team { key name } comments(first: 20) { nodes { id body createdAt user { name } } } } }",
                    "variables": { "id": arg(args, "issue_id") },
                }),
            )?;
            Ok(json(data.get("issue").cloned().unwrap_or(Value::Null)))
        }
        "linear_list_teams" => {
            let data = query(token, json!({ "query": "{ teams(first: 50) { nodes { id key name description } } }" }))?;
            Ok(json(data.get("teams").cloned().unwrap_or(Value::Null)))
        }
        "linear_list_projects" => {
            let data = query(token, json!({ "query": "{ projects(first: 30) { nodes { id name description state progress url } } }" }))?;
            Ok(json(data.get("projects").cloned().unwrap_or(Value::Null)))
        }
        "linear_create_issue" => {
            let data = query(
                token,
                json!({
                    "query": "mutation($team: String!, $title: String!, $description: String) { issueCreate(input: { teamId: $team, title: $title, description: $description }) { success issue { id identifier title url } } }",
                    "variables": { "team": arg(args, "team_id"), "title": arg(args, "title"), "description": opt(args, "description") },
                }),
            )?;
            Ok(json(data.get("issueCreate").cloned().unwrap_or(Value::Null)))
        }
        "linear_update_issue" => {
            let mut input = Map::new();
            if let Some(title) = opt(args, "title") {
                input.insert("title".to_owned(), json!(title));
            }
            if let Some(description) = opt(args, "description") {
                input.insert("description".to_owned(), json!(description));
            }
            if let Some(state) = opt(args, "state_id") {
                input.insert("stateId".to_owned(), json!(state));
            }
            if input.is_empty() {
                return Err("Supply a new title, description or state ID.".to_owned());
            }
            let data = query(
                token,
                json!({
                    "query": "mutation($id: String!, $input: IssueUpdateInput!) { issueUpdate(id: $id, input: $input) { success issue { id identifier title url } } }",
                    "variables": { "id": arg(args, "issue_id"), "input": Value::Object(input) },
                }),
            )?;
            Ok(json(data.get("issueUpdate").cloned().unwrap_or(Value::Null)))
        }
        "linear_comment_issue" => {
            let data = query(
                token,
                json!({
                    "query": "mutation($issue: String!, $body: String!) { commentCreate(input: { issueId: $issue, body: $body }) { success comment { id url } } }",
                    "variables": { "issue": arg(args, "issue_id"), "body": arg(args, "body") },
                }),
            )?;
            Ok(json(data.get("commentCreate").cloned().unwrap_or(Value::Null)))
        }
        "linear_close_issue" => {
            let lookup = query(
                token,
                json!({
                    "query": "query($id: String!) { issue(id: $id) { team { states(first: 50) { nodes { id name type } } } } }",
                    "variables": { "id": arg(args, "issue_id") },
                }),
            )?;
            let states = lookup
                .pointer("/issue/team/states/nodes")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let state = states
                .iter()
                .find(|s| s.get("type").and_then(Value::as_str) == Some("completed"))
                .or_else(|| states.iter().find(|s| s.get("type").and_then(Value::as_str) == Some("canceled")))
                .and_then(|s| s.get("id").and_then(Value::as_str))
                .ok_or_else(|| "This team has no completed or canceled workflow state.".to_owned())?
                .to_owned();
            let data = query(
                token,
                json!({
                    "query": "mutation($id: String!, $state: String!) { issueUpdate(id: $id, input: { stateId: $state }) { success issue { id identifier title state { name } url } } }",
                    "variables": { "id": arg(args, "issue_id"), "state": state },
                }),
            )?;
            Ok(json(data.get("issueUpdate").cloned().unwrap_or(Value::Null)))
        }
        _ => Err("Unknown Linear tool.".to_owned()),
    }
}
