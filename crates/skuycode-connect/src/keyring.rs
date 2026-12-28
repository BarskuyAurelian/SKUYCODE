//! OS keyring access for provider tokens and the Google OAuth client secret.
//! Secrets never touch `state.json`, logs, prompts or tool arguments.

use rune::credentials::Credentials;

use crate::state::TokenSet;

const SERVICE: &str = "skuycode.connect";

fn store() -> Credentials {
    Credentials::system()
}

fn cleanup(mut bytes: Vec<u8>) {
    bytes.fill(0);
}

/// Reads a UTF-8 secret from the OS keyring; fails closed if the keyring is unavailable.
pub fn read_secret(account: &str) -> Result<Option<String>, String> {
    let cred = store()
        .read_account(SERVICE, account)
        .map_err(|e| format!("OS keyring is unavailable ({e})."))?;
    match cred {
        Some(cred) => {
            let bytes = cred.secret().to_vec();
            let result = String::from_utf8(bytes.clone()).map_err(|_| "Stored secret is not valid UTF-8.".to_owned());
            cleanup(bytes);
            result.map(Some)
        }
        None => Ok(None),
    }
}

pub fn write_secret(account: &str, value: &str) -> Result<(), String> {
    store()
        .write_account(SERVICE, account, value.as_bytes())
        .map_err(|e| format!("Could not save to the OS keyring ({e})."))
}

pub fn delete_secret(account: &str) -> Result<(), String> {
    store()
        .delete_account(SERVICE, account)
        .map_err(|e| format!("Could not remove from the OS keyring ({e})."))
        .map(|_| ())
}

pub fn has_secret(account: &str) -> bool {
    matches!(read_secret(account), Ok(Some(_)))
}

fn provider_account(provider: &str) -> String {
    format!("provider.{provider}")
}

pub fn read_token(provider: &str) -> Result<Option<TokenSet>, String> {
    let Some(raw) = read_secret(&provider_account(provider))? else {
        return Ok(None);
    };
    serde_json::from_str::<TokenSet>(&raw)
        .map(Some)
        .map_err(|_| "Stored provider token is unreadable; reconnect the service.".to_owned())
}

pub fn write_token(provider: &str, token: &TokenSet) -> Result<(), String> {
    let raw = serde_json::to_string(token).map_err(|e| e.to_string())?;
    write_secret(&provider_account(provider), &raw)
}

pub fn delete_token(provider: &str) -> Result<(), String> {
    delete_secret(&provider_account(provider))
}

pub fn read_google_client() -> Result<Option<(String, String)>, String> {
    let Some(raw) = read_secret("google.client")? else {
        return Ok(None);
    };
    let parsed: serde_json::Value = serde_json::from_str(&raw).map_err(|_| "Stored Google client is unreadable.".to_owned())?;
    let id = parsed["client_id"].as_str().unwrap_or("").to_owned();
    let secret = parsed["client_secret"].as_str().unwrap_or("").to_owned();
    if id.is_empty() || secret.is_empty() {
        return Ok(None);
    }
    Ok(Some((id, secret)))
}

pub fn write_google_client(client_id: &str, client_secret: &str) -> Result<(), String> {
    let raw = serde_json::json!({ "client_id": client_id, "client_secret": client_secret }).to_string();
    write_secret("google.client", &raw)
}

pub fn delete_google_client() -> Result<(), String> {
    delete_secret("google.client")
}
