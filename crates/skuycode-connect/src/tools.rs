//! Tool catalog shared by the MCP server, provider implementations, and the native modal.
//!
//! The original twelve read-only tools keep their exact names and arguments for compatibility.
//! Read tools run without a prompt once the provider is connected; write/CRUD tools ask the
//! running SKUYCODE app for approval unless the user enabled Always allow for that tool.

use serde::{Deserialize, Serialize};

use crate::providers::ProviderId;

mod extra;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolKind {
    Read,
    Write,
}

impl ToolKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            ToolKind::Read => "read",
            ToolKind::Write => "write",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ToolArg {
    pub name: &'static str,
    pub description: &'static str,
    pub required: bool,
}

const fn req(name: &'static str, description: &'static str) -> ToolArg {
    ToolArg { name, description, required: true }
}

const fn opt(name: &'static str, description: &'static str) -> ToolArg {
    ToolArg { name, description, required: false }
}

#[derive(Clone, Copy, Debug)]
pub struct ToolSpec {
    pub provider: ProviderId,
    pub name: &'static str,
    pub description: &'static str,
    pub kind: ToolKind,
    pub args: &'static [ToolArg],
}

impl ToolSpec {
    pub const fn is_write(&self) -> bool {
        matches!(self.kind, ToolKind::Write)
    }

    pub fn arg_names(&self) -> Vec<&'static str> {
        self.args.iter().map(|a| a.name).collect()
    }

    pub fn required(&self) -> Vec<&'static str> {
        self.args.iter().filter(|a| a.required).map(|a| a.name).collect()
    }
}

const NONE: &[ToolArg] = &[];

const BASE: &[ToolSpec] = &[
    // ---------------- GitHub ----------------
    ToolSpec {
        provider: ProviderId::Github,
        name: "github_templates",
        description: "Search public GitHub project templates by keyword. Include language, licenses and recent activity.",
        kind: ToolKind::Read,
        args: &[req("query", "Short search keywords")],
    },
    ToolSpec {
        provider: ProviderId::Github,
        name: "github_readme",
        description: "Read a repository README as plain text. Use owner/repository.",
        kind: ToolKind::Read,
        args: &[req("repository", "owner/repository")],
    },
    ToolSpec {
        provider: ProviderId::Github,
        name: "github_repositories",
        description: "List my recently updated repositories",
        kind: ToolKind::Read,
        args: NONE,
    },
    ToolSpec {
        provider: ProviderId::Github,
        name: "github_issues",
        description: "List recent open issues. Use owner/repository.",
        kind: ToolKind::Read,
        args: &[req("repository", "owner/repository")],
    },
    ToolSpec {
        provider: ProviderId::Github,
        name: "github_pulls",
        description: "List open pull requests. Use owner/repository.",
        kind: ToolKind::Read,
        args: &[req("repository", "owner/repository")],
    },
    ToolSpec {
        provider: ProviderId::Github,
        name: "github_pull_files",
        description: "Read the files changed in a pull request. Use owner/repository and a pull number.",
        kind: ToolKind::Read,
        args: &[req("repository", "owner/repository"), req("number", "Pull number")],
    },
    ToolSpec {
        provider: ProviderId::Github,
        name: "github_search_code",
        description: "Search code or issues in repositories you can access.",
        kind: ToolKind::Read,
        args: &[req("query", "GitHub search query")],
    },
    ToolSpec {
        provider: ProviderId::Github,
        name: "github_create_issue",
        description: "Create a new issue in a repository.",
        kind: ToolKind::Write,
        args: &[
            req("repository", "owner/repository"),
            req("title", "Issue title"),
            opt("body", "Issue body"),
        ],
    },
    ToolSpec {
        provider: ProviderId::Github,
        name: "github_comment_issue",
        description: "Comment on an issue or pull request.",
        kind: ToolKind::Write,
        args: &[
            req("repository", "owner/repository"),
            req("number", "Issue or pull number"),
            req("body", "Comment body"),
        ],
    },
    ToolSpec {
        provider: ProviderId::Github,
        name: "github_update_issue",
        description: "Update an issue title, body or open/closed state.",
        kind: ToolKind::Write,
        args: &[
            req("repository", "owner/repository"),
            req("number", "Issue number"),
            opt("title", "New title"),
            opt("body", "New body"),
            opt("state", "open or closed"),
        ],
    },
    // ---------------- Gmail ----------------
    ToolSpec {
        provider: ProviderId::Gmail,
        name: "gmail_search",
        description: "Search the user's Gmail messages (inbox, unread, sender, subject or keywords) using Gmail search syntax.",
        kind: ToolKind::Read,
        args: &[req("query", "Gmail search query")],
    },
    ToolSpec {
        provider: ProviderId::Gmail,
        name: "gmail_read",
        description: "Read one Gmail email by message ID, without marking it as read.",
        kind: ToolKind::Read,
        args: &[req("id", "Message ID")],
    },
    ToolSpec {
        provider: ProviderId::Gmail,
        name: "gmail_list_labels",
        description: "List Gmail labels and their IDs.",
        kind: ToolKind::Read,
        args: NONE,
    },
    ToolSpec {
        provider: ProviderId::Gmail,
        name: "gmail_send",
        description: "Send an email.",
        kind: ToolKind::Write,
        args: &[
            req("to", "Recipient email address"),
            req("subject", "Subject line"),
            req("body", "Plain text body"),
        ],
    },
    ToolSpec {
        provider: ProviderId::Gmail,
        name: "gmail_trash",
        description: "Move a message to the trash.",
        kind: ToolKind::Write,
        args: &[req("id", "Message ID")],
    },
    ToolSpec {
        provider: ProviderId::Gmail,
        name: "gmail_delete",
        description: "Permanently delete a message.",
        kind: ToolKind::Write,
        args: &[req("id", "Message ID")],
    },
    ToolSpec {
        provider: ProviderId::Gmail,
        name: "gmail_mark_read",
        description: "Mark a message as read.",
        kind: ToolKind::Write,
        args: &[req("id", "Message ID")],
    },
    ToolSpec {
        provider: ProviderId::Gmail,
        name: "gmail_create_label",
        description: "Create a Gmail label.",
        kind: ToolKind::Write,
        args: &[req("name", "Label name")],
    },
    ToolSpec {
        provider: ProviderId::Gmail,
        name: "gmail_delete_label",
        description: "Delete a Gmail label.",
        kind: ToolKind::Write,
        args: &[req("id", "Label ID")],
    },
    // ---------------- Google Drive ----------------
    ToolSpec {
        provider: ProviderId::Drive,
        name: "drive_search",
        description: "Search Google Drive files by name.",
        kind: ToolKind::Read,
        args: &[req("query", "File name to search for")],
    },
    ToolSpec {
        provider: ProviderId::Drive,
        name: "drive_read_doc",
        description: "Read a Google Doc as plain text by file ID",
        kind: ToolKind::Read,
        args: &[req("id", "File ID")],
    },
    ToolSpec {
        provider: ProviderId::Drive,
        name: "drive_read_file",
        description: "Read a Google Drive file's metadata or text content by file ID.",
        kind: ToolKind::Read,
        args: &[req("id", "File ID")],
    },
    ToolSpec {
        provider: ProviderId::Drive,
        name: "drive_create_folder",
        description: "Create a folder in Google Drive.",
        kind: ToolKind::Write,
        args: &[req("name", "Folder name"), opt("parent_id", "Parent folder ID")],
    },
    ToolSpec {
        provider: ProviderId::Drive,
        name: "drive_upload_text",
        description: "Create a new text or Markdown file in Drive.",
        kind: ToolKind::Write,
        args: &[
            req("name", "File name"),
            req("content", "File text content"),
            opt("mime_type", "MIME type, default text/plain"),
            opt("parent_id", "Parent folder ID"),
        ],
    },
    ToolSpec {
        provider: ProviderId::Drive,
        name: "drive_rename",
        description: "Rename a Drive file.",
        kind: ToolKind::Write,
        args: &[req("id", "File ID"), req("name", "New file name")],
    },
    ToolSpec {
        provider: ProviderId::Drive,
        name: "drive_share",
        description: "Share a Drive file with an email address.",
        kind: ToolKind::Write,
        args: &[
            req("id", "File ID"),
            req("email", "Recipient email"),
            opt("role", "reader, commenter or writer"),
        ],
    },
    ToolSpec {
        provider: ProviderId::Drive,
        name: "drive_delete",
        description: "Delete a Drive file.",
        kind: ToolKind::Write,
        args: &[req("id", "File ID")],
    },
    // ---------------- Google Calendar ----------------
    ToolSpec {
        provider: ProviderId::Calendar,
        name: "calendar_upcoming",
        description: "List the user's next 20 Google Calendar events on the primary calendar.",
        kind: ToolKind::Read,
        args: NONE,
    },
    ToolSpec {
        provider: ProviderId::Calendar,
        name: "calendar_search",
        description: "Find upcoming Google Calendar events by keyword.",
        kind: ToolKind::Read,
        args: &[req("query", "Search keyword")],
    },
    ToolSpec {
        provider: ProviderId::Calendar,
        name: "calendar_list_calendars",
        description: "List Google Calendar calendars visible to this account.",
        kind: ToolKind::Read,
        args: NONE,
    },
    ToolSpec {
        provider: ProviderId::Calendar,
        name: "calendar_create_event",
        description: "Create a calendar event.",
        kind: ToolKind::Write,
        args: &[
            req("summary", "Event title"),
            req("start", "RFC3339 start time"),
            req("end", "RFC3339 end time"),
            opt("description", "Event description"),
            opt("location", "Event location"),
        ],
    },
    ToolSpec {
        provider: ProviderId::Calendar,
        name: "calendar_update_event",
        description: "Update a calendar event.",
        kind: ToolKind::Write,
        args: &[
            req("event_id", "Event ID"),
            opt("summary", "New title"),
            opt("start", "New RFC3339 start time"),
            opt("end", "New RFC3339 end time"),
            opt("description", "New description"),
            opt("location", "New location"),
        ],
    },
    ToolSpec {
        provider: ProviderId::Calendar,
        name: "calendar_delete_event",
        description: "Delete a calendar event.",
        kind: ToolKind::Write,
        args: &[req("event_id", "Event ID")],
    },
    // ---------------- Notion ----------------
    ToolSpec {
        provider: ProviderId::Notion,
        name: "notion_search",
        description: "Search Notion pages and databases accessible to the integration.",
        kind: ToolKind::Read,
        args: &[req("query", "Search text")],
    },
    ToolSpec {
        provider: ProviderId::Notion,
        name: "notion_read_page",
        description: "Read a Notion page and its block text.",
        kind: ToolKind::Read,
        args: &[req("page_id", "Page ID")],
    },
    ToolSpec {
        provider: ProviderId::Notion,
        name: "notion_read_database",
        description: "Read a Notion database schema.",
        kind: ToolKind::Read,
        args: &[req("database_id", "Database ID")],
    },
    ToolSpec {
        provider: ProviderId::Notion,
        name: "notion_query_database",
        description: "Query pages in a Notion database.",
        kind: ToolKind::Read,
        args: &[req("database_id", "Database ID")],
    },
    ToolSpec {
        provider: ProviderId::Notion,
        name: "notion_create_page",
        description: "Create a page under a page or database.",
        kind: ToolKind::Write,
        args: &[
            req("parent_id", "Parent page or database ID"),
            req("title", "Page title"),
            opt("content", "Paragraph text content"),
        ],
    },
    ToolSpec {
        provider: ProviderId::Notion,
        name: "notion_update_page",
        description: "Rename or archive a Notion page.",
        kind: ToolKind::Write,
        args: &[req("page_id", "Page ID"), opt("title", "New title"), opt("archived", "true or false")],
    },
    ToolSpec {
        provider: ProviderId::Notion,
        name: "notion_append_blocks",
        description: "Append a paragraph of text to a page.",
        kind: ToolKind::Write,
        args: &[req("page_id", "Page ID"), req("content", "Paragraph text")],
    },
    ToolSpec {
        provider: ProviderId::Notion,
        name: "notion_delete_page",
        description: "Archive (delete) a Notion page.",
        kind: ToolKind::Write,
        args: &[req("page_id", "Page ID")],
    },
    // ---------------- Linear ----------------
    ToolSpec {
        provider: ProviderId::Linear,
        name: "linear_list_issues",
        description: "List Linear issues, optionally filtered by search text.",
        kind: ToolKind::Read,
        args: &[opt("query", "Search text")],
    },
    ToolSpec {
        provider: ProviderId::Linear,
        name: "linear_read_issue",
        description: "Read one Linear issue with description and comments.",
        kind: ToolKind::Read,
        args: &[req("issue_id", "Issue ID")],
    },
    ToolSpec {
        provider: ProviderId::Linear,
        name: "linear_list_teams",
        description: "List Linear teams.",
        kind: ToolKind::Read,
        args: NONE,
    },
    ToolSpec {
        provider: ProviderId::Linear,
        name: "linear_list_projects",
        description: "List Linear projects.",
        kind: ToolKind::Read,
        args: NONE,
    },
    ToolSpec {
        provider: ProviderId::Linear,
        name: "linear_create_issue",
        description: "Create a Linear issue.",
        kind: ToolKind::Write,
        args: &[
            req("team_id", "Team ID"),
            req("title", "Issue title"),
            opt("description", "Issue description"),
        ],
    },
    ToolSpec {
        provider: ProviderId::Linear,
        name: "linear_update_issue",
        description: "Update a Linear issue title or description.",
        kind: ToolKind::Write,
        args: &[
            req("issue_id", "Issue ID"),
            opt("title", "New title"),
            opt("description", "New description"),
            opt("state_id", "Workflow state ID"),
        ],
    },
    ToolSpec {
        provider: ProviderId::Linear,
        name: "linear_comment_issue",
        description: "Add a comment to a Linear issue.",
        kind: ToolKind::Write,
        args: &[req("issue_id", "Issue ID"), req("body", "Comment body")],
    },
    ToolSpec {
        provider: ProviderId::Linear,
        name: "linear_close_issue",
        description: "Close (cancel) a Linear issue.",
        kind: ToolKind::Write,
        args: &[req("issue_id", "Issue ID")],
    },
    // ---------------- Slack ----------------
    ToolSpec {
        provider: ProviderId::Slack,
        name: "slack_search",
        description: "Search the user's Slack messages.",
        kind: ToolKind::Read,
        args: &[req("query", "Search query")],
    },
    ToolSpec {
        provider: ProviderId::Slack,
        name: "slack_list_channels",
        description: "List Slack conversations visible to the token.",
        kind: ToolKind::Read,
        args: NONE,
    },
    ToolSpec {
        provider: ProviderId::Slack,
        name: "slack_read_channel",
        description: "Read recent messages from a Slack channel.",
        kind: ToolKind::Read,
        args: &[req("channel_id", "Channel ID"), opt("limit", "Maximum messages")],
    },
    ToolSpec {
        provider: ProviderId::Slack,
        name: "slack_read_thread",
        description: "Read replies in a Slack thread.",
        kind: ToolKind::Read,
        args: &[req("channel_id", "Channel ID"), req("thread_ts", "Thread timestamp")],
    },
    ToolSpec {
        provider: ProviderId::Slack,
        name: "slack_send_message",
        description: "Send a message to a Slack channel.",
        kind: ToolKind::Write,
        args: &[req("channel", "Channel ID or name"), req("text", "Message text")],
    },
    ToolSpec {
        provider: ProviderId::Slack,
        name: "slack_edit_message",
        description: "Edit a Slack message.",
        kind: ToolKind::Write,
        args: &[req("channel", "Channel ID"), req("ts", "Message timestamp"), req("text", "New text")],
    },
    ToolSpec {
        provider: ProviderId::Slack,
        name: "slack_delete_message",
        description: "Delete a Slack message.",
        kind: ToolKind::Write,
        args: &[req("channel", "Channel ID"), req("ts", "Message timestamp")],
    },
    ToolSpec {
        provider: ProviderId::Slack,
        name: "slack_add_reaction",
        description: "Add an emoji reaction to a Slack message.",
        kind: ToolKind::Write,
        args: &[req("channel", "Channel ID"), req("ts", "Message timestamp"), req("emoji", "Emoji name")],
    },
    // ---------------- Figma ----------------
    ToolSpec {
        provider: ProviderId::Figma,
        name: "figma_get_file",
        description: "Read a Figma design file summary and document structure.",
        kind: ToolKind::Read,
        args: &[req("file_key", "Figma file key")],
    },
    ToolSpec {
        provider: ProviderId::Figma,
        name: "figma_read_node",
        description: "Read a specific Figma node by ID.",
        kind: ToolKind::Read,
        args: &[req("file_key", "Figma file key"), req("node_id", "Node ID")],
    },
    ToolSpec {
        provider: ProviderId::Figma,
        name: "figma_list_comments",
        description: "List comments on a Figma file.",
        kind: ToolKind::Read,
        args: &[req("file_key", "Figma file key")],
    },
    ToolSpec {
        provider: ProviderId::Figma,
        name: "figma_list_versions",
        description: "List saved versions of a Figma file.",
        kind: ToolKind::Read,
        args: &[req("file_key", "Figma file key")],
    },
    ToolSpec {
        provider: ProviderId::Figma,
        name: "figma_post_comment",
        description: "Post a comment on a Figma file.",
        kind: ToolKind::Write,
        args: &[req("file_key", "Figma file key"), req("message", "Comment text")],
    },
    ToolSpec {
        provider: ProviderId::Figma,
        name: "figma_delete_comment",
        description: "Delete a Figma comment.",
        kind: ToolKind::Write,
        args: &[req("file_key", "Figma file key"), req("comment_id", "Comment ID")],
    },
];

/// Every native tool across all providers, in catalog order.
pub fn catalog() -> impl Iterator<Item = &'static ToolSpec> {
    BASE.iter()
        .chain(extra::SHEETS.iter())
        .chain(extra::DOCS.iter())
        .chain(extra::SLIDES.iter())
        .chain(extra::YOUTUBE.iter())
}

pub fn find(name: &str) -> Option<&'static ToolSpec> {
    catalog().find(|t| t.name == name)
}

pub fn for_provider(provider: ProviderId) -> impl Iterator<Item = &'static ToolSpec> {
    catalog().filter(move |t| t.provider == provider)
}

/// Validates that required arguments are present and all values are short single-line-safe strings
/// (newlines are allowed for multi-line body/content arguments, never control characters).
pub fn validate_args(spec: &ToolSpec, args: &serde_json::Map<String, serde_json::Value>) -> Result<(), String> {
    for arg in spec.args {
        match args.get(arg.name) {
            Some(serde_json::Value::Null) | None => {
                if arg.required {
                    return Err(format!("Missing required parameter: {}", arg.name));
                }
            }
            Some(serde_json::Value::String(value)) => {
                if value.is_empty() && arg.required {
                    return Err(format!("Missing required parameter: {}", arg.name));
                }
                if !value.is_empty() {
                    validate_value(arg.name, value)?;
                }
            }
            Some(_) => return Err(format!("Parameter {} must be a string.", arg.name)),
        }
    }
    for (key, value) in args {
        if !spec.args.iter().any(|a| a.name == key) {
            let empty = value.is_null() || value.as_str().is_some_and(|s| s.is_empty());
            if !empty {
                return Err(format!("Unknown parameter: {key}"));
            }
        }
    }
    Ok(())
}

pub fn validate_value(name: &str, value: &str) -> Result<(), String> {
    let allow_newlines = matches!(
        name,
        "body" | "content" | "description" | "message" | "text" | "values"
    );
    let max = if matches!(name, "content" | "body" | "text" | "message" | "values" | "description") { 32_000 } else { 2_048 };
    if value.is_empty() || value.len() > max {
        return Err(format!("Invalid {name}"));
    }
    if value.chars().any(|c| c.is_control() && !(allow_newlines && (c == '\n' || c == '\r' || c == '\t'))) {
        return Err(format!("Invalid {name}"));
    }
    Ok(())
}

pub fn get<'a>(args: &'a serde_json::Map<String, serde_json::Value>, key: &str) -> Option<&'a str> {
    args.get(key).and_then(serde_json::Value::as_str)
}
