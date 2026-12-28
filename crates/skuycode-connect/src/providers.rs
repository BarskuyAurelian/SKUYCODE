//! Native provider catalog and metadata shown in the Connectors modal and MCP server.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderId {
    Github,
    Gmail,
    Drive,
    Calendar,
    Notion,
    Linear,
    Slack,
    Figma,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthKind {
    GithubTokenOrCli,
    GoogleOAuth,
    NotionToken,
    LinearKey,
    SlackToken,
    FigmaToken,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProviderSummary {
    pub id: String,
    pub name: String,
    pub description: String,
    pub auth: String,
    pub help_url: String,
    pub connected: bool,
    pub label: String,
    pub read_tools: Vec<ToolSummary>,
    pub write_tools: Vec<ToolSummary>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ToolSummary {
    pub name: String,
    pub description: String,
    pub enabled: bool,
    pub kind: String,
}

impl ProviderId {
    pub const ALL: [ProviderId; 8] = [
        ProviderId::Github,
        ProviderId::Gmail,
        ProviderId::Drive,
        ProviderId::Calendar,
        ProviderId::Notion,
        ProviderId::Linear,
        ProviderId::Slack,
        ProviderId::Figma,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            ProviderId::Github => "github",
            ProviderId::Gmail => "gmail",
            ProviderId::Drive => "drive",
            ProviderId::Calendar => "calendar",
            ProviderId::Notion => "notion",
            ProviderId::Linear => "linear",
            ProviderId::Slack => "slack",
            ProviderId::Figma => "figma",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.id().eq_ignore_ascii_case(value.trim()))
    }

    pub const fn name(self) -> &'static str {
        match self {
            ProviderId::Github => "GitHub",
            ProviderId::Gmail => "Gmail",
            ProviderId::Drive => "Google Drive",
            ProviderId::Calendar => "Google Calendar",
            ProviderId::Notion => "Notion",
            ProviderId::Linear => "Linear",
            ProviderId::Slack => "Slack",
            ProviderId::Figma => "Figma",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            ProviderId::Github => "Templates, READMEs, repositories, issues, pull requests, and gated GitHub writes.",
            ProviderId::Gmail => "Search and read mail, send messages, manage labels, trash and delete.",
            ProviderId::Drive => "Find and read Drive files, create folders, upload text, share and delete.",
            ProviderId::Calendar => "Review upcoming events and create, update or delete events.",
            ProviderId::Notion => "Search pages, read pages and databases, create and update content.",
            ProviderId::Linear => "Read issues, projects and teams; create, update, comment and close issues.",
            ProviderId::Slack => "Search and read channels and threads; send, edit, delete messages and react.",
            ProviderId::Figma => "Read Figma files, comments and versions; post and delete comments.",
        }
    }

    pub const fn auth_kind(self) -> AuthKind {
        match self {
            ProviderId::Github => AuthKind::GithubTokenOrCli,
            ProviderId::Gmail | ProviderId::Drive | ProviderId::Calendar => AuthKind::GoogleOAuth,
            ProviderId::Notion => AuthKind::NotionToken,
            ProviderId::Linear => AuthKind::LinearKey,
            ProviderId::Slack => AuthKind::SlackToken,
            ProviderId::Figma => AuthKind::FigmaToken,
        }
    }

    pub const fn auth_label(self) -> &'static str {
        match self.auth_kind() {
            AuthKind::GithubTokenOrCli => "GitHub CLI or personal access token",
            AuthKind::GoogleOAuth => "Google Desktop OAuth client JSON + browser sign-in",
            AuthKind::NotionToken => "Notion integration token",
            AuthKind::LinearKey => "Linear API key",
            AuthKind::SlackToken => "Slack bot or user token",
            AuthKind::FigmaToken => "Figma personal access token",
        }
    }

    pub const fn help_url(self) -> &'static str {
        match self {
            ProviderId::Github => "https://github.com/settings/tokens",
            ProviderId::Gmail => "https://console.cloud.google.com/apis/credentials",
            ProviderId::Drive => "https://console.cloud.google.com/apis/credentials",
            ProviderId::Calendar => "https://console.cloud.google.com/apis/credentials",
            ProviderId::Notion => "https://www.notion.so/my-integrations",
            ProviderId::Linear => "https://linear.app/settings/account/security",
            ProviderId::Slack => "https://api.slack.com/apps",
            ProviderId::Figma => "https://www.figma.com/developers/api#access-tokens",
        }
    }

    pub const fn secret_hint(self) -> &'static str {
        match self {
            ProviderId::Github => "ghp_… or github_pat_…",
            ProviderId::Gmail | ProviderId::Drive | ProviderId::Calendar => "Paste Desktop OAuth client JSON",
            ProviderId::Notion => "ntn_… or secret_…",
            ProviderId::Linear => "lin_api_…",
            ProviderId::Slack => "xoxb-… or xoxp-…",
            ProviderId::Figma => "figd_…",
        }
    }

    pub const fn is_google(self) -> bool {
        matches!(self.auth_kind(), AuthKind::GoogleOAuth)
    }

    /// Google OAuth scopes requested for this service (read + gated CRUD).
    pub const fn google_scopes(self) -> &'static [&'static str] {
        match self {
            ProviderId::Gmail => &[
                "https://www.googleapis.com/auth/gmail.modify",
                "https://www.googleapis.com/auth/gmail.send",
            ],
            ProviderId::Drive => &["https://www.googleapis.com/auth/drive"],
            ProviderId::Calendar => &["https://www.googleapis.com/auth/calendar"],
            _ => &[],
        }
    }
}

impl ProviderSummary {
    pub fn all(state: &crate::state::StateV2) -> Vec<Self> {
        ProviderId::ALL
            .into_iter()
            .map(|provider| {
                let id = provider.id();
                let account = state.account(id);
                let connected = account.is_some();
                let mut read_tools = Vec::new();
                let mut write_tools = Vec::new();
                for tool in crate::tools::for_provider(provider) {
                    let summary = ToolSummary {
                        name: tool.name.to_owned(),
                        description: tool.description.to_owned(),
                        enabled: if tool.is_write() {
                            connected
                        } else {
                            connected && state.read_tool_enabled(id, tool.name)
                        },
                        kind: tool.kind.as_str().to_owned(),
                    };
                    if tool.is_write() {
                        write_tools.push(summary);
                    } else {
                        read_tools.push(summary);
                    }
                }
                ProviderSummary {
                    id: id.to_owned(),
                    name: provider.name().to_owned(),
                    description: provider.description().to_owned(),
                    auth: provider.auth_label().to_owned(),
                    help_url: provider.help_url().to_owned(),
                    connected,
                    label: account.map(|a| a.label.clone()).unwrap_or_default(),
                    read_tools,
                    write_tools,
                }
            })
            .collect()
    }
}
