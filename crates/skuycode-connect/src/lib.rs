//! SKUYCODE Connect 2.0 core.
//!
//! Native provider connectors, OS-keyring token storage, OAuth PKCE loopback sign-in,
//! read/write tool packs, CRUD approval (with optional user-enabled Always allow) over a
//! local IPC broker, and the thin newline-delimited MCP stdio server (`SKUYCODE Connect.exe serve`).

#![cfg_attr(not(target_os = "windows"), forbid(unsafe_code))]
#![cfg_attr(target_os = "windows", allow(unsafe_code))]

pub mod actions;
pub mod apis;
pub mod approval;
pub mod broker;
pub mod cli;
pub mod github;
pub mod http;
pub mod keyring;
pub mod mcp;
pub mod oauth;
pub mod paths;
pub mod providers;
pub mod state;
pub mod tools;

pub use providers::{ProviderId, ProviderSummary};
pub use state::{ActivityEntry, ConnectorsSnapshot, StateV2};
pub use tools::{ToolArg, ToolKind, ToolSpec};

/// Version reported by the MCP server and shown in the native modal.
pub const VERSION: &str = "2.0.0";
