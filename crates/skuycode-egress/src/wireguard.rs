//! Validation for user-supplied WireGuard configuration files.
//!
//! SKUYCODE only activates a *full-tunnel* config: at least one `[Peer]` must route `0.0.0.0/0`
//! (so ALL engine traffic leaves through the tunnel rather than leaking around it). The tunnel
//! name is derived from the `.conf` file stem, matching `wireguard.exe /installtunnelservice`.

use std::path::Path;

/// Parsed summary of a WireGuard `.conf` after validation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigSummary {
    /// Tunnel name (config file stem).
    pub tunnel: String,
    /// Interface addresses (`Address = ...`).
    pub addresses: Vec<String>,
    /// All `AllowedIPs` entries across peers.
    pub allowed_ips: Vec<String>,
    /// Number of `[Peer]` sections.
    pub peers: usize,
    /// Whether `0.0.0.0/0` appears in any peer's `AllowedIPs`.
    pub default_ipv4: bool,
    /// Whether `::/0` appears in any peer's `AllowedIPs`.
    pub default_ipv6: bool,
}

/// Validates a WireGuard tunnel name (the config file stem).
pub fn validate_tunnel_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("The WireGuard config file name is empty.".into());
    }
    if name.len() > 48 {
        return Err("The WireGuard config file name is longer than 48 characters.".into());
    }
    if name.starts_with('.') || name.ends_with('.') {
        return Err("The WireGuard config file name cannot start or end with a dot.".into());
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ' '))
    {
        return Err(
            "The WireGuard config file name may only contain letters, digits, spaces, '.', '_' and '-'."
                .into(),
        );
    }
    Ok(())
}

/// Derives the WireGuard tunnel name from a config path and validates it.
pub fn tunnel_name(config: &Path) -> Result<String, String> {
    if config
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| !ext.eq_ignore_ascii_case("conf"))
    {
        return Err("The WireGuard config must be a .conf file.".into());
    }
    let stem = config
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .unwrap_or("");
    validate_tunnel_name(stem)?;
    Ok(stem.to_owned())
}

/// Validates a full-tunnel WireGuard config and returns its summary. Error text is meant to be
/// shown to the user.
pub fn validate_config(config: &Path, text: &str) -> Result<ConfigSummary, String> {
    let tunnel = tunnel_name(config)?;
    #[derive(PartialEq)]
    enum Section {
        None,
        Interface,
        Peer,
    }
    let mut section = Section::None;
    let mut interface_seen = false;
    let mut private_key = String::new();
    let mut addresses: Vec<String> = Vec::new();
    let mut allowed_ips: Vec<String> = Vec::new();
    let mut peers = 0usize;
    let mut peer_public_key = String::new();
    let mut peer_allowed = false;

    fn finish_peer(
        peers: usize,
        peer_public_key: &mut String,
        peer_allowed: &mut bool,
    ) -> Result<(), String> {
        if peers == 0 {
            return Ok(());
        }
        if peer_public_key.trim().is_empty() {
            return Err(format!("Peer {peers} has no PublicKey."));
        }
        if !*peer_allowed {
            return Err(format!("Peer {peers} has no AllowedIPs."));
        }
        peer_public_key.clear();
        *peer_allowed = false;
        Ok(())
    }

    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let name = line[1..line.len() - 1].trim();
            match name.to_ascii_lowercase().as_str() {
                "interface" => {
                    if section == Section::Peer {
                        finish_peer(peers, &mut peer_public_key, &mut peer_allowed)?;
                    }
                    if interface_seen {
                        return Err("The WireGuard config has more than one [Interface] section.".into());
                    }
                    interface_seen = true;
                    section = Section::Interface;
                }
                "peer" => {
                    if section == Section::Peer {
                        finish_peer(peers, &mut peer_public_key, &mut peer_allowed)?;
                    }
                    peers += 1;
                    section = Section::Peer;
                }
                _ => section = Section::None,
            }
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim();
        match section {
            Section::Interface => match key.as_str() {
                "privatekey" => private_key = value.to_owned(),
                "address" => {
                    addresses.extend(
                        value
                            .split(',')
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned),
                    );
                }
                _ => {}
            },
            Section::Peer => match key.as_str() {
                "publickey" => peer_public_key = value.to_owned(),
                "allowedips" => {
                    let entries: Vec<String> = value
                        .split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .collect();
                    if !entries.is_empty() {
                        peer_allowed = true;
                    }
                    for entry in entries {
                        if !allowed_ips.contains(&entry) {
                            allowed_ips.push(entry);
                        }
                    }
                }
                _ => {}
            },
            Section::None => {}
        }
    }
    if section == Section::Peer {
        finish_peer(peers, &mut peer_public_key, &mut peer_allowed)?;
    }
    if !interface_seen {
        return Err("The WireGuard config has no [Interface] section.".into());
    }
    if private_key.is_empty() {
        return Err("The WireGuard config has no [Interface] PrivateKey.".into());
    }
    if addresses.is_empty() {
        return Err("The WireGuard config has no [Interface] Address.".into());
    }
    if peers == 0 {
        return Err("The WireGuard config has no [Peer] section.".into());
    }
    let default_ipv4 = allowed_ips.iter().any(|entry| entry == "0.0.0.0/0");
    let default_ipv6 = allowed_ips.iter().any(|entry| entry == "::/0");
    if !default_ipv4 {
        return Err(
            "This is not a full-tunnel WireGuard config: AllowedIPs must include 0.0.0.0/0 so all traffic uses the tunnel."
                .into(),
        );
    }
    Ok(ConfigSummary {
        tunnel,
        addresses,
        allowed_ips,
        peers,
        default_ipv4,
        default_ipv6,
    })
}
