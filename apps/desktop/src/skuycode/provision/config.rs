//! Non-destructive merging of SKUYCODE's default MCP servers and plugin into the engine config.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::skuycode::api_keys::Provider;

const CONFIG_SCHEMA: &str = "https://opencode.ai/config.json";
const SUPERPOWERS_PACKAGE: &str = "superpowers";
const BRIDGE_ARG: &str = "mcp-bridge";

pub(super) fn config_path(engine: &Path) -> PathBuf {
    engine.join("config").join("opencode").join("opencode.json")
}

/// The legacy remote entries earlier SKUYCODE releases wrote; only these exact values are
/// migrated to the local bridge that reads `EXA_API_KEY` / `SERPAPI_API_KEY` from the keyring.
fn legacy_entry(provider: Provider) -> Value {
    match provider {
        Provider::Exa => json!({
            "type": "remote",
            "url": "https://mcp.exa.ai/mcp",
            "oauth": false,
            "headers": { "x-api-key": "{env:EXA_API_KEY}" }
        }),
        Provider::SerpApi => json!({
            "type": "remote",
            "url": "https://mcp.serpapi.com/mcp",
            "oauth": false,
            "headers": { "Authorization": "Bearer {env:SERPAPI_API_KEY}" }
        }),
    }
}

fn bridge_exe() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| {
        PathBuf::from(if cfg!(windows) { "SKUYCODE.exe" } else { "skuycode" })
    })
}

fn bridge_entry_for(exe: &Path, provider: Provider) -> Value {
    json!({
        "type": "local",
        "command": [
            exe.to_string_lossy().into_owned(),
            BRIDGE_ARG,
            provider.arg()
        ]
    })
}

/// Default `(name, entry)` pairs for the Exa and SerpApi local stdio bridges.
pub(super) fn bridge_defaults() -> Vec<(&'static str, Value)> {
    let exe = bridge_exe();
    Provider::ALL
        .iter()
        .map(|provider| (provider.arg(), bridge_entry_for(&exe, *provider)))
        .collect()
}

fn is_bridge_entry(entry: &Value, provider: Provider) -> bool {
    entry.get("type").and_then(Value::as_str) == Some("local")
        && entry.get("command").and_then(Value::as_array).is_some_and(|command| {
            command.len() == 3
                && command[0].is_string()
                && command[1].as_str() == Some(BRIDGE_ARG)
                && command[2].as_str() == Some(provider.arg())
        })
}

/// Replaces our exact legacy remote Exa/SerpApi defaults with the local bridge entry and
/// refreshes an existing bridge entry's executable path. User-customized entries and legacy
/// top-level `mcp.<name>` entries are left untouched; invalid JSON is reported, never rewritten.
pub(super) fn migrate_bridge(engine: &Path) -> Result<bool, String> {
    let (mut value, _) = read_config(engine)?;
    let root = value
        .as_object_mut()
        .ok_or_else(|| "opencode.json top-level value is not an object".to_owned())?;
    let Some(mcp) = root.get_mut("mcp").and_then(Value::as_object_mut) else {
        return Ok(false);
    };
    let legacy: [bool; 2] = [mcp.contains_key("exa"), mcp.contains_key("serpapi")];
    let Some(servers) = mcp.get_mut("servers").and_then(Value::as_object_mut) else {
        return Ok(false);
    };
    let exe = bridge_exe();
    let exe_text = exe.to_string_lossy().into_owned();
    let mut changed = false;
    for provider in Provider::ALL {
        if legacy[provider.index()] {
            continue;
        }
        let Some(entry) = servers.get_mut(provider.arg()) else {
            continue;
        };
        if *entry == legacy_entry(provider) {
            *entry = bridge_entry_for(&exe, provider);
            changed = true;
        } else if is_bridge_entry(entry, provider)
            && let Some(command) = entry.get_mut("command").and_then(Value::as_array_mut)
            && command[0].as_str() != Some(exe_text.as_str())
        {
            command[0] = Value::String(exe_text.clone());
            changed = true;
        }
    }
    if changed {
        write_config(engine, &value)?;
    }
    Ok(changed)
}

/// A V2 `mcp.servers.<name>` local server entry.
pub(super) fn local_entry(program: &Path, args: &[&Path], env_key: &str, env_value: &str) -> Value {
    let mut command = vec![Value::String(program.to_string_lossy().into_owned())];
    for arg in args {
        command.push(Value::String(arg.to_string_lossy().into_owned()));
    }
    let mut environment = Map::new();
    environment.insert(env_key.to_owned(), Value::String(env_value.to_owned()));
    let mut entry = Map::new();
    entry.insert("type".into(), Value::String("local".into()));
    entry.insert("command".into(), Value::Array(command));
    entry.insert("environment".into(), Value::Object(environment));
    Value::Object(entry)
}

/// Matches the entry `browse install` writes under `mcp.servers.browse`.
pub(super) fn browse_entry(exe: &Path, home: &str) -> Value {
    let mut command = vec![
        Value::String(exe.to_string_lossy().into_owned()),
        Value::String("mcp".into()),
    ];
    let mut environment = Map::new();
    environment.insert("OPENCODE_BROWSER_RUNTIME".into(), Value::String("auto-update".into()));
    let mut entry = Map::new();
    entry.insert("type".into(), Value::String("local".into()));
    entry.insert("command".into(), Value::Array(std::mem::take(&mut command)));
    if !home.is_empty() {
        entry.insert("cwd".into(), Value::String(home.to_owned()));
    }
    entry.insert("pool".into(), Value::Bool(true));
    entry.insert("environment".into(), Value::Object(environment));
    Value::Object(entry)
}

fn read_config(engine: &Path) -> Result<(Value, bool), String> {
    let path = config_path(engine);
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            if text.trim().is_empty() {
                return Ok((json!({ "$schema": CONFIG_SCHEMA }), true));
            }
            let value: Value =
                serde_json::from_str(&text).map_err(|err| format!("{}: invalid JSON: {err}", path.display()))?;
            if !value.is_object() {
                return Err(format!("{}: top-level value is not an object", path.display()));
            }
            Ok((value, true))
        }
        Err(err) if err.kind() == ErrorKind::NotFound => Ok((json!({ "$schema": CONFIG_SCHEMA }), false)),
        Err(err) => Err(format!("could not read {}: {err}", path.display())),
    }
}

/// Adds each missing MCP server under `mcp.servers` (or skips it when a legacy `mcp.<name>` entry
/// already exists), preserving every other key in the file.
pub(super) fn merge_servers(engine: &Path, entries: &[(&str, Value)]) -> Result<bool, String> {
    if entries.is_empty() {
        return Ok(false);
    }
    let (mut value, _) = read_config(engine)?;
    let root = value
        .as_object_mut()
        .ok_or_else(|| "opencode.json top-level value is not an object".to_owned())?;
    let missing: Vec<(&str, &Value)> = {
        let mcp = match root.get("mcp") {
            Some(Value::Object(map)) => Some(map),
            Some(_) => return Err("opencode.json: mcp is not an object".into()),
            None => None,
        };
        let servers = match mcp.and_then(|map| map.get("servers")) {
            Some(Value::Object(map)) => Some(map),
            Some(_) => return Err("opencode.json: mcp.servers is not an object".into()),
            None => None,
        };
        entries
            .iter()
            .filter(|(name, _)| {
                let legacy = mcp.is_some_and(|map| map.contains_key(*name));
                let modern = servers.is_some_and(|map| map.contains_key(*name));
                !legacy && !modern
            })
            .map(|(name, entry)| (*name, entry))
            .collect()
    };
    if missing.is_empty() {
        return Ok(false);
    }
    if !root.contains_key("mcp") {
        root.insert("mcp".into(), Value::Object(Map::new()));
    }
    let mcp = root
        .get_mut("mcp")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| "opencode.json: mcp is not an object".to_owned())?;
    if !mcp.contains_key("servers") {
        mcp.insert("servers".into(), Value::Object(Map::new()));
    }
    let servers = mcp
        .get_mut("servers")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| "opencode.json: mcp.servers is not an object".to_owned())?;
    for (name, entry) in missing {
        servers.insert(name.to_owned(), entry.clone());
    }
    write_config(engine, &value)?;
    Ok(true)
}

/// Whether `name` exists under either the V2 `mcp.servers` map or the legacy top-level `mcp` map.
pub(super) fn has_server(engine: &Path, name: &str) -> Result<bool, String> {
    let path = config_path(engine);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(format!("could not read {}: {err}", path.display())),
    };
    if text.trim().is_empty() {
        return Ok(false);
    }
    let value: Value = serde_json::from_str(&text).map_err(|err| format!("{}: invalid JSON: {err}", path.display()))?;
    let Some(root) = value.as_object() else {
        return Err(format!("{}: top-level value is not an object", path.display()));
    };
    let Some(mcp) = root.get("mcp").and_then(Value::as_object) else {
        return Ok(false);
    };
    if mcp.contains_key(name) {
        return Ok(true);
    }
    Ok(mcp
        .get("servers")
        .and_then(Value::as_object)
        .is_some_and(|servers| servers.contains_key(name)))
}

fn is_superpowers(spec: &str) -> bool {
    spec == SUPERPOWERS_PACKAGE || spec.starts_with("superpowers@")
}

/// Appends the Superpowers plugin spec to the root `plugins` array unless a Superpowers entry is
/// already there; never overwrites another plugin or a non-array value.
pub(super) fn ensure_superpowers(engine: &Path, spec: &str) -> Result<bool, String> {
    let (mut value, _) = read_config(engine)?;
    let root = value
        .as_object_mut()
        .ok_or_else(|| "opencode.json top-level value is not an object".to_owned())?;
    if !root.contains_key("plugins") {
        root.insert("plugins".into(), Value::Array(vec![Value::String(spec.to_owned())]));
    } else {
        match root.get_mut("plugins") {
            Some(Value::Array(items)) => {
                let present = items
                    .iter()
                    .any(|item| item.as_str().is_some_and(is_superpowers));
                if present {
                    return Ok(false);
                }
                items.push(Value::String(spec.to_owned()));
            }
            _ => return Err("opencode.json: plugins is not an array".into()),
        }
    }
    write_config(engine, &value)?;
    Ok(true)
}

fn write_config(engine: &Path, value: &Value) -> Result<(), String> {
    let path = config_path(engine);
    let parent = path
        .parent()
        .ok_or_else(|| format!("invalid config path: {}", path.display()))?;
    std::fs::create_dir_all(parent).map_err(|err| format!("could not create {}: {err}", parent.display()))?;
    let mut bytes = serde_json::to_vec_pretty(value).map_err(|err| format!("could not encode config: {err}"))?;
    bytes.push(b'\n');
    let tmp = parent.join(format!(".opencode.json.{}.tmp", std::process::id()));
    if let Err(err) = std::fs::write(&tmp, &bytes) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("could not write {}: {err}", path.display()));
    }
    if let Err(err) = std::fs::rename(&tmp, &path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("could not replace {}: {err}", path.display()));
    }
    Ok(())
}
