//! Plain data view of the `skuycode-connect` snapshot for the native Connectors modal.
//!
//! The feature crate stays independent of `skuycode-connect`, serde and the keyring: the desktop
//! host adapter converts the snapshot structs into these types on its worker thread.

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub version: String,
    pub state_file: String,
    pub providers: Vec<ProviderSummary>,
    pub remote: Vec<RemoteSummary>,
    pub curated: Vec<CuratedMcp>,
    pub activity: Vec<ActivityEntry>,
    pub google_client_configured: bool,
    pub google_client_id: String,
    pub migrated_from_legacy: bool,
    pub mcp_status: String,
    pub github_cli_available: bool,
    pub approval_broker: bool,
}

#[derive(Clone, Debug, Default)]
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

impl ProviderSummary {
    /// Google OAuth providers share one Desktop OAuth client JSON.
    pub fn is_google(&self) -> bool {
        matches!(
            self.id.as_str(),
            "gmail" | "drive" | "calendar" | "sheets" | "docs" | "slides" | "youtube"
        )
    }

    pub fn is_github(&self) -> bool {
        self.id == "github"
    }
}

#[derive(Clone, Debug, Default)]
pub struct ToolSummary {
    pub name: String,
    pub description: String,
    pub enabled: bool,
    pub auto_allowed: bool,
    pub kind: String,
}

#[derive(Clone, Debug, Default)]
pub struct RemoteSummary {
    pub name: String,
    pub url: String,
}

#[derive(Clone, Debug, Default)]
pub struct CuratedMcp {
    pub id: String,
    pub name: String,
    pub url: String,
}

#[derive(Clone, Debug, Default)]
pub struct ActivityEntry {
    pub at_ms: i64,
    pub provider: String,
    pub tool: String,
    pub kind: String,
    pub ok: bool,
    pub detail: String,
}

/// Formats milliseconds since the Unix epoch as `YYYY-MM-DD HH:MM UTC`.
pub fn format_timestamp(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02} UTC")
}
