//! One-time import of the legacy Go helper's encrypted `links.dat` (Windows/DPAPI only).

#[cfg(target_os = "windows")]
use std::collections::BTreeMap;

#[cfg(target_os = "windows")]
use serde::Deserialize;

use crate::state::StateV2;
#[cfg(target_os = "windows")]
use crate::state::{AccountV2, TokenSet};
#[cfg(target_os = "windows")]
use crate::{keyring, paths};

#[cfg(target_os = "windows")]
#[derive(Deserialize)]
struct LegacyAccount {
    #[serde(rename = "Refresh", default)]
    refresh: String,
    #[serde(rename = "Login", default)]
    login: String,
    #[serde(rename = "Grants", default)]
    grants: BTreeMap<String, String>,
}

#[cfg(target_os = "windows")]
#[derive(Deserialize)]
struct LegacyState {
    #[serde(rename = "ID", default)]
    id: String,
    #[serde(rename = "Secret", default)]
    secret: String,
    #[serde(rename = "Accounts", default)]
    accounts: BTreeMap<String, LegacyAccount>,
    #[serde(rename = "Remote", default)]
    remote: BTreeMap<String, String>,
}

pub(super) fn migrate_legacy() -> Result<Option<StateV2>, String> {
    #[cfg(not(target_os = "windows"))]
    {
        Ok(None)
    }
    #[cfg(target_os = "windows")]
    {
        let Some(path) = paths::legacy_state_file() else {
            return Ok(None);
        };
        if !path.exists() {
            return Ok(None);
        }
        let protected = std::fs::read(&path).map_err(|e| format!("Could not read legacy connections: {e}"))?;
        let plain = dpapi_unprotect(&protected)?;
        let legacy: LegacyState = serde_json::from_slice(&plain)
            .map_err(|_| "Cannot unlock saved connections. Open SKUYCODE under your original Windows login.".to_owned())?;

        let mut state = StateV2 {
            migrated_from_legacy: true,
            remote: legacy.remote,
            ..StateV2::default()
        };
        state.google_client_id = legacy.id.clone();
        if !legacy.id.is_empty() && !legacy.secret.is_empty() {
            keyring::write_google_client(&legacy.id, &legacy.secret)?;
        }
        for (provider, account) in legacy.accounts {
            let connected_at_ms = crate::state::now_ms();
            let label = if account.login.is_empty() {
                if provider == "github" { "GitHub".to_owned() } else { "Google".to_owned() }
            } else {
                account.login.clone()
            };
            let is_google = crate::providers::ProviderId::parse(&provider)
                .is_some_and(crate::providers::ProviderId::is_google);
            let auth = if provider == "github" { "github" } else { "google-oauth" };
            let mut read_tools = BTreeMap::new();
            for (tool, grant) in &account.grants {
                if grant == "off" {
                    read_tools.insert(tool.clone(), false);
                }
            }
            if is_google && !account.refresh.is_empty() {
                keyring::write_token(
                    &provider,
                    &TokenSet {
                        refresh_token: account.refresh,
                        token_type: "Bearer".to_owned(),
                        ..TokenSet::default()
                    },
                )?;
            }
            state.accounts.insert(
                provider,
                AccountV2 {
                    connected: true,
                    label,
                    auth: auth.to_owned(),
                    connected_at_ms,
                    checked_at_ms: 0,
                    read_tools,
                    write_auto_allow: BTreeMap::new(),
                    scopes: Vec::new(),
                },
            );
        }
        Ok(Some(state))
    }
}

#[cfg(target_os = "windows")]
fn dpapi_unprotect(data: &[u8]) -> Result<Vec<u8>, String> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CryptUnprotectData};

    if data.is_empty() {
        return Err("Legacy connections file is empty.".to_owned());
    }
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    // SAFETY: input points to a live slice; output is a valid out-parameter; no optional entropy,
    // prompt or reserved pointer is supplied; LocalFree releases the Crypt32 allocation below.
    let ok = unsafe { CryptUnprotectData(&input, std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), 0, &mut output) };
    if ok == 0 {
        return Err("Cannot unlock saved connections. Open SKUYCODE under your original Windows login.".to_owned());
    }
    // SAFETY: output.pbData/cbData describe the buffer allocated by CryptUnprotectData.
    let result = unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec() };
    // SAFETY: output.pbData was allocated by CryptUnprotectData and is freed exactly once.
    unsafe {
        LocalFree(output.pbData.cast());
    }
    Ok(result)
}
