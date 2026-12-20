//! Signed update manifest checks and verified installer downloads.

use base64::Engine;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::time::Duration;

const FILE: &str = "update.json";
const MAX_MANIFEST_BYTES: usize = 64 * 1024;
const MAX_INSTALLER_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct UpdateConfig {
    #[serde(default)]
    manifest_url: String,
    #[serde(default)]
    public_key: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateConfigView {
    manifest_url: String,
    public_key: String,
    current_version: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateInfo {
    available: bool,
    current_version: String,
    version: String,
    notes: String,
    url: String,
    sha256: String,
    published_at: String,
}

fn path() -> PathBuf {
    crate::downloads::app_data_dir().join(FILE)
}

fn load() -> UpdateConfig {
    std::fs::read(path()).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

fn view(config: UpdateConfig) -> UpdateConfigView {
    UpdateConfigView { manifest_url: config.manifest_url, public_key: config.public_key, current_version: env!("CARGO_PKG_VERSION").to_string() }
}

fn decode_base64(text: &str) -> Result<Vec<u8>, String> {
    base64::engine::general_purpose::STANDARD.decode(text.trim()).map_err(|_| "Expected base64 bytes.".to_string())
}

fn verify_public_key(public_key: &str) -> Result<[u8; 32], String> {
    let bytes = decode_base64(public_key)?;
    bytes.try_into().map_err(|_| "The update public key must be 32 bytes.".to_string())
}

fn canonical(version: &str, notes: &str, url: &str, sha256_hex: &str, published_at: &str) -> String {
    format!("charlie-update-v1\n{version}\n{notes}\n{url}\n{sha256_hex}\n{published_at}")
}

fn valid_sha256(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub(crate) fn verify_manifest(manifest: &Value, public_key: &str) -> Result<UpdateInfo, String> {
    let field = |name: &str| manifest.get(name).and_then(Value::as_str).map(str::trim).unwrap_or_default().to_string();
    let version = field("version");
    let notes = field("notes");
    let url = field("url");
    let sha256 = field("sha256").to_ascii_lowercase();
    let published_at = field("published_at");
    let signature_text = field("signature");
    if version.is_empty() || version.len() > 40 || !version.chars().all(|c| c.is_ascii_digit() || c == '.' || c == '-' || c.is_ascii_alphabetic()) {
        return Err("The update manifest has no valid version.".into());
    }
    if url.is_empty() || url.len() > 2048 || crate::brain::endpoint(&url).is_err() || !url.to_ascii_lowercase().starts_with("https://") {
        return Err("The update installer address must be HTTPS.".into());
    }
    if !valid_sha256(&sha256) {
        return Err("The update manifest has no valid SHA-256.".into());
    }
    if notes.chars().count() > 2000 || published_at.len() > 40 {
        return Err("The update manifest is too long.".into());
    }
    let key_bytes = verify_public_key(public_key)?;
    let key = VerifyingKey::from_bytes(&key_bytes).map_err(|_| "The update public key is invalid.".to_string())?;
    let signature_bytes: [u8; 64] = decode_base64(&signature_text)?.try_into().map_err(|_| "The update signature must be 64 bytes.".to_string())?;
    let signature = Signature::from_bytes(&signature_bytes);
    let message = canonical(&version, &notes, &url, &sha256, &published_at);
    key.verify(message.as_bytes(), &signature).map_err(|_| "The update manifest signature is not valid.".to_string())?;
    let available = is_newer(&version, env!("CARGO_PKG_VERSION"));
    Ok(UpdateInfo { available, current_version: env!("CARGO_PKG_VERSION").to_string(), version, notes, url, sha256, published_at })
}

fn version_parts(version: &str) -> (u64, u64, u64) {
    let mut parts = version.split(['.', '-']);
    let number = |part: Option<&str>| part.and_then(|p| p.parse::<u64>().ok()).unwrap_or(0);
    (number(parts.next()), number(parts.next()), number(parts.next()))
}

/// Pure: `remote` is a strictly newer numeric version than `current`.
pub(crate) fn is_newer(remote: &str, current: &str) -> bool {
    version_parts(remote) > version_parts(current)
}

#[tauri::command]
pub fn update_get() -> UpdateConfigView {
    view(load())
}

async fn fetch_manifest(config: &UpdateConfig) -> Result<UpdateInfo, String> {
    if config.manifest_url.is_empty() {
        return Err("Set an update manifest address in Settings → About first.".into());
    }
    if config.public_key.is_empty() {
        return Err("Set the update public key in Settings → About first.".into());
    }
    let client = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).timeout(Duration::from_secs(10)).build().map_err(|error| error.to_string())?;
    let response = client.get(config.manifest_url.trim()).send().await.map_err(|error| format!("Update manifest could not be fetched: {}", crate::brain::redact(&error.to_string())))?;
    if !response.status().is_success() {
        return Err(format!("Update manifest answered {}.", response.status()));
    }
    let bytes = response.bytes().await.map_err(|error| error.to_string())?;
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err("Update manifest is too large.".into());
    }
    let manifest: Value = serde_json::from_slice(&bytes).map_err(|_| "Update manifest is not valid JSON.".to_string())?;
    verify_manifest(&manifest, &config.public_key)
}

#[tauri::command]
pub async fn update_check() -> Result<UpdateInfo, String> {
    fetch_manifest(&load()).await
}

async fn download_verified(info: &UpdateInfo, manifest_url: &str) -> Result<PathBuf, String> {
    let manifest_host = reqwest::Url::parse(manifest_url).ok().and_then(|url| url.host_str().map(str::to_string));
    let installer_host = reqwest::Url::parse(&info.url).ok().and_then(|url| url.host_str().map(str::to_string));
    if manifest_host.is_none() || manifest_host != installer_host {
        return Err("The update installer must come from the same host as the manifest.".into());
    }
    let client = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).timeout(Duration::from_secs(120)).build().map_err(|error| error.to_string())?;
    let mut response = client.get(&info.url).send().await.map_err(|error| format!("Update download failed: {}", crate::brain::redact(&error.to_string())))?;
    if !response.status().is_success() {
        return Err(format!("Update download answered {}.", response.status()));
    }
    if response.content_length().is_some_and(|length| length > MAX_INSTALLER_BYTES) {
        return Err("Update installer is too large.".into());
    }
    let dir = std::env::temp_dir();
    let dest = dir.join(format!("Charlie-update-{}.exe", info.version.replace(|c: char| !c.is_ascii_alphanumeric() && c != '.', "-")));
    let temp = dest.with_extension("exe.part");
    let temp_for_open = temp.clone();
    let mut output = tauri::async_runtime::spawn_blocking(move || std::fs::File::create(&temp_for_open))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())?;
    let mut hasher = Sha256::new();
    let mut pending: Vec<u8> = Vec::with_capacity(crate::downloads::DOWNLOAD_BUFFER_BYTES);
    let mut received = 0u64;
    while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
        received += chunk.len() as u64;
        if received > MAX_INSTALLER_BYTES {
            drop(output);
            let _ = std::fs::remove_file(&temp);
            return Err("Update installer is too large.".into());
        }
        pending.extend_from_slice(&chunk);
        if pending.len() >= crate::downloads::DOWNLOAD_BUFFER_BYTES {
            let batch = std::mem::take(&mut pending);
            let (next_output, next_hasher) = crate::downloads::write_and_hash(output, hasher, batch).await.map_err(|error| error.to_string())?;
            output = next_output;
            hasher = next_hasher;
        }
    }
    if !pending.is_empty() {
        let (next_output, next_hasher) = crate::downloads::write_and_hash(output, hasher, pending).await.map_err(|error| error.to_string())?;
        output = next_output;
        hasher = next_hasher;
    }
    let hasher = tauri::async_runtime::spawn_blocking(move || -> Result<Sha256, String> {
        use std::io::Write;
        output.flush().map_err(|error| error.to_string())?;
        drop(output);
        Ok(hasher)
    })
    .await
    .map_err(|error| error.to_string())??;
    let actual: String = hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
    if actual != info.sha256 {
        let _ = std::fs::remove_file(&temp);
        return Err("The downloaded update failed its SHA-256 check and was removed.".into());
    }
    let temp_for_rename = temp.clone();
    let dest_for_rename = dest.clone();
    tauri::async_runtime::spawn_blocking(move || std::fs::rename(&temp_for_rename, &dest_for_rename))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())?;
    Ok(dest)
}

/// Re-verifies the signed manifest, downloads the installer, checks its SHA-256 and launches it, then quits.
#[tauri::command]
pub async fn update_install(window: tauri::WebviewWindow, app: tauri::AppHandle) -> Result<String, String> {
    crate::require_window(&window, &["island"])?;
    let config = load();
    let info = fetch_manifest(&config).await?;
    if !info.available {
        return Err("Charlie is already up to date.".into());
    }
    let installer = download_verified(&info, &config.manifest_url).await?;
    let installer_path = installer.clone();
    tauri::async_runtime::spawn_blocking(move || std::process::Command::new(&installer_path).arg("/S").spawn().map(|_| ()))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| format!("The installer could not start: {error}"))?;
    app.exit(0);
    Ok(info.version)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    fn signed_manifest() -> (Value, String) {
        let signing = SigningKey::from_bytes(&[7u8; 32]);
        let verifying = signing.verifying_key();
        let version = "9.9.9";
        let notes = "Fixes and polish.";
        let url = "https://example.com/Charlie_9.9.9_x64-setup.exe";
        let sha = "a".repeat(64);
        let published = "2026-12-17";
        let signature = signing.sign(canonical(version, notes, url, &sha, published).as_bytes());
        let public_key = base64::engine::general_purpose::STANDARD.encode(verifying.to_bytes());
        let manifest = serde_json::json!({
            "version": version,
            "notes": notes,
            "url": url,
            "sha256": sha,
            "published_at": published,
            "signature": base64::engine::general_purpose::STANDARD.encode(signature.to_bytes()),
        });
        (manifest, public_key)
    }

    #[test]
    fn a_signed_manifest_is_accepted_and_tampering_is_refused() {
        let (manifest, public_key) = signed_manifest();
        let info = verify_manifest(&manifest, &public_key).expect("valid manifest");
        assert_eq!(info.version, "9.9.9");
        assert!(info.available);
        let mut tampered = manifest.clone();
        tampered["url"] = serde_json::json!("https://example.com/evil.exe");
        assert!(verify_manifest(&tampered, &public_key).unwrap_err().contains("signature"));
        let mut wrong_key = manifest.clone();
        wrong_key["signature"] = serde_json::json!(base64::engine::general_purpose::STANDARD.encode([0u8; 64]));
        assert!(verify_manifest(&wrong_key, &public_key).is_err());
        let mut http = manifest.clone();
        http["url"] = serde_json::json!("http://example.com/Charlie.exe");
        assert!(verify_manifest(&http, &public_key).is_err());
    }

    #[test]
    fn version_comparison_detects_newer_versions_only() {
        assert!(is_newer("0.2.0", "0.1.0"));
        assert!(is_newer("0.1.10", "0.1.9"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.0.9", "0.1.0"));
    }

    #[test]
    fn public_keys_and_installers_are_validated_before_any_network_call() {
        assert!(verify_public_key("not base64!").is_err());
        assert!(verify_public_key(&base64::engine::general_purpose::STANDARD.encode([1u8; 16])).is_err());
        assert!(valid_sha256(&"A".repeat(64)));
        assert!(!valid_sha256("abc"));
    }
}
