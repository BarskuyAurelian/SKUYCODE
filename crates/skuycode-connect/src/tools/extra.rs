//! Google Workspace and YouTube tool definitions, kept separate to keep `tools.rs` compact.

use super::{opt, req, ToolArg, ToolKind, ToolSpec};
use crate::providers::ProviderId;

const NONE: &[ToolArg] = &[];

pub(super) const SHEETS: &[ToolSpec] = &[
    ToolSpec {
        provider: ProviderId::Sheets,
        name: "sheets_list",
        description: "List the user's recent Google Sheets spreadsheets.",
        kind: ToolKind::Read,
        args: NONE,
    },
    ToolSpec {
        provider: ProviderId::Sheets,
        name: "sheets_search",
        description: "Search the user's Google Sheets spreadsheets by title.",
        kind: ToolKind::Read,
        args: &[req("query", "Spreadsheet title keywords")],
    },
    ToolSpec {
        provider: ProviderId::Sheets,
        name: "sheets_info",
        description: "Get Google Sheets spreadsheet metadata: title, sheet names, IDs and grid size.",
        kind: ToolKind::Read,
        args: &[req("spreadsheet_id", "Spreadsheet ID")],
    },
    ToolSpec {
        provider: ProviderId::Sheets,
        name: "sheets_read",
        description: "Read cell values from a Google Sheets range. Reads the first sheet A1:Z200 when range is omitted.",
        kind: ToolKind::Read,
        args: &[
            req("spreadsheet_id", "Spreadsheet ID"),
            opt("range", "A1 notation range, e.g. Sheet1!A1:D20"),
        ],
    },
    ToolSpec {
        provider: ProviderId::Sheets,
        name: "sheets_create",
        description: "Create a new Google Sheets spreadsheet.",
        kind: ToolKind::Write,
        args: &[req("title", "Spreadsheet title")],
    },
    ToolSpec {
        provider: ProviderId::Sheets,
        name: "sheets_write",
        description: "Write values to a Google Sheets range, replacing existing cells.",
        kind: ToolKind::Write,
        args: &[
            req("spreadsheet_id", "Spreadsheet ID"),
            req("range", "A1 notation range, e.g. Sheet1!A1:C2"),
            req("values", "Rows separated by newlines; columns separated by tabs"),
        ],
    },
    ToolSpec {
        provider: ProviderId::Sheets,
        name: "sheets_append",
        description: "Append rows to the end of a Google Sheets table.",
        kind: ToolKind::Write,
        args: &[
            req("spreadsheet_id", "Spreadsheet ID"),
            req("range", "A1 notation range, e.g. Sheet1!A1:C1"),
            req("values", "Rows separated by newlines; columns separated by tabs"),
        ],
    },
    ToolSpec {
        provider: ProviderId::Sheets,
        name: "sheets_clear",
        description: "Clear values in a Google Sheets range.",
        kind: ToolKind::Write,
        args: &[
            req("spreadsheet_id", "Spreadsheet ID"),
            req("range", "A1 notation range, e.g. Sheet1!A1:C10"),
        ],
    },
];

pub(super) const DOCS: &[ToolSpec] = &[
    ToolSpec {
        provider: ProviderId::Docs,
        name: "docs_search",
        description: "Find the user's Google Docs by title, or list recent documents when query is empty.",
        kind: ToolKind::Read,
        args: &[opt("query", "Document title keywords")],
    },
    ToolSpec {
        provider: ProviderId::Docs,
        name: "docs_read",
        description: "Read a Google Doc as plain text by document ID.",
        kind: ToolKind::Read,
        args: &[req("document_id", "Google Doc document ID")],
    },
    ToolSpec {
        provider: ProviderId::Docs,
        name: "docs_create",
        description: "Create a new Google Docs document.",
        kind: ToolKind::Write,
        args: &[req("title", "Document title")],
    },
    ToolSpec {
        provider: ProviderId::Docs,
        name: "docs_append_text",
        description: "Append text to the end of a Google Doc.",
        kind: ToolKind::Write,
        args: &[
            req("document_id", "Google Doc document ID"),
            req("text", "Text to append"),
        ],
    },
    ToolSpec {
        provider: ProviderId::Docs,
        name: "docs_replace_text",
        description: "Replace all matching text in a Google Doc.",
        kind: ToolKind::Write,
        args: &[
            req("document_id", "Google Doc document ID"),
            req("find", "Text to find"),
            req("replace", "Replacement text"),
        ],
    },
];

pub(super) const SLIDES: &[ToolSpec] = &[
    ToolSpec {
        provider: ProviderId::Slides,
        name: "slides_search",
        description: "Find the user's Google Slides presentations by title, or list recent presentations when query is empty.",
        kind: ToolKind::Read,
        args: &[opt("query", "Presentation title keywords")],
    },
    ToolSpec {
        provider: ProviderId::Slides,
        name: "slides_read",
        description: "Read a Google Slides presentation's slides and text by presentation ID.",
        kind: ToolKind::Read,
        args: &[req("presentation_id", "Google Slides presentation ID")],
    },
    ToolSpec {
        provider: ProviderId::Slides,
        name: "slides_create",
        description: "Create a new Google Slides presentation.",
        kind: ToolKind::Write,
        args: &[req("title", "Presentation title")],
    },
    ToolSpec {
        provider: ProviderId::Slides,
        name: "slides_add_slide",
        description: "Add a new slide with a title and body text to a Google Slides presentation.",
        kind: ToolKind::Write,
        args: &[
            req("presentation_id", "Google Slides presentation ID"),
            req("title", "Slide title"),
            opt("body", "Slide body text"),
        ],
    },
    ToolSpec {
        provider: ProviderId::Slides,
        name: "slides_replace_text",
        description: "Replace all matching text in a Google Slides presentation.",
        kind: ToolKind::Write,
        args: &[
            req("presentation_id", "Google Slides presentation ID"),
            req("find", "Text to find"),
            req("replace", "Replacement text"),
        ],
    },
];

pub(super) const YOUTUBE: &[ToolSpec] = &[
    ToolSpec {
        provider: ProviderId::Youtube,
        name: "youtube_search",
        description: "Search YouTube videos by keyword.",
        kind: ToolKind::Read,
        args: &[req("query", "YouTube search keywords")],
    },
    ToolSpec {
        provider: ProviderId::Youtube,
        name: "youtube_video",
        description: "Read details, statistics and privacy status for a YouTube video.",
        kind: ToolKind::Read,
        args: &[req("video_id", "YouTube video ID")],
    },
    ToolSpec {
        provider: ProviderId::Youtube,
        name: "youtube_channel",
        description: "Read the connected YouTube channel's profile and statistics.",
        kind: ToolKind::Read,
        args: NONE,
    },
    ToolSpec {
        provider: ProviderId::Youtube,
        name: "youtube_channel_videos",
        description: "List recent videos uploaded to the connected YouTube channel.",
        kind: ToolKind::Read,
        args: &[opt("limit", "Number of videos, default 10")],
    },
    ToolSpec {
        provider: ProviderId::Youtube,
        name: "youtube_comments",
        description: "Read top comments on a YouTube video.",
        kind: ToolKind::Read,
        args: &[req("video_id", "YouTube video ID"), opt("limit", "Number of comments, default 20")],
    },
    ToolSpec {
        provider: ProviderId::Youtube,
        name: "youtube_comment",
        description: "Post a comment on a YouTube video.",
        kind: ToolKind::Write,
        args: &[req("video_id", "YouTube video ID"), req("text", "Comment text")],
    },
    ToolSpec {
        provider: ProviderId::Youtube,
        name: "youtube_update_video",
        description: "Update a YouTube video's title, description or privacy status.",
        kind: ToolKind::Write,
        args: &[
            req("video_id", "YouTube video ID"),
            opt("title", "New video title"),
            opt("description", "New video description"),
            opt("privacy", "private, unlisted or public"),
        ],
    },
];
