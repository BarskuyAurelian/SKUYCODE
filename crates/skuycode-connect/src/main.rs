//! `SKUYCODE Connect` helper entrypoint.
//!
//! `SKUYCODE Connect serve` runs the MCP stdio server used by OpenCode. The helper no longer
//! opens a browser management UI; all configuration lives in SKUYCODE's native Connectors modal.

#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("serve") => skuycode_connect::mcp::serve(),
        Some("version") | Some("--version") | Some("-v") => println!("SKUYCODE Connect {}", skuycode_connect::VERSION),
        Some("status") => match skuycode_connect::state::snapshot() {
            Ok(snapshot) => {
                let connected = snapshot.providers.iter().filter(|p| p.connected).count();
                println!("SKUYCODE Connect {} — {connected} connected, {} remote", snapshot.version, snapshot.remote.len());
            }
            Err(err) => {
                eprintln!("{err}");
                std::process::exit(1);
            }
        },
        Some("register") => match skuycode_connect::cli::ensure_registered() {
            Ok(()) => println!("Registered skuycode_connect with OpenCode."),
            Err(err) => {
                eprintln!("{err}");
                std::process::exit(1);
            }
        },
        Some("mcp-list") => println!("{}", skuycode_connect::cli::mcp_list_text()),
        Some("--help") | Some("-h") | Some("help") | None => {
            println!("SKUYCODE Connect {} — MCP helper for SKUYCODE.", skuycode_connect::VERSION);
            println!("Configure connectors in SKUYCODE (Connectors button). The helper is launched by OpenCode with `serve`.");
        }
        Some(other) => {
            // The old helper opened a browser management page; refuse instead of starting one.
            eprintln!("Unknown command `{other}`. Configure connectors inside SKUYCODE.");
            std::process::exit(2);
        }
    }
}
