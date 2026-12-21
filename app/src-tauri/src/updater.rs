//! Signed update manifest checks, scheduled checks and verified installer downloads.

use base64::Engine;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tauri::Emitter;

const FILE: &str = "update.json";
const ANNOUNCED_FILE: &str = "update-announced.json";
const MAX_MANIFEST_BYTES: usize = 64 * 1024;
const MAX_RELEASES_BYTES: usize = 1024 * 1024;
const MAX_INSTALLER_BYTES: u64 = 512 * 1024 * 1024;
pub(crate) const DEFAULT_MANIFEST_URL: &str = "https://github.com/ItisPhoenix/Charlie/releases/latest/download/latest.json";
pub(crate) const BETA_RELEASES_URL: &str = "https://api.github.com/repos/ItisPhoenix/Charlie/releases";
pub(crate) const DEFAULT_PUBLIC_KEY: &str = "d8WDajB0JdV80s4lysnm7x8bpqSCprPXt2XZJEBto+U=";
const START_DELAY: Duration = Duration::from_secs(60);
const CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
const UPDATE_AVAILABLE_EVENT: &str = "update://available";
const UPDATE_PILL_EVENT: &str = "update://pill";

static READY: Mutex<Option<UpdateInfo>> = Mutex::new(None);
static ANNOUNCED: Mutex<Option<String>> = Mutex::new(None);
static INSTALLING: AtomicBool = AtomicBool::new(false);

fn default_automatic() -> bool {
    true
}

/// Which release line the updater follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    #[default]
    Stable,
    Beta,
}

impl<'de> Deserialize<'de> for Channel {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ChannelVisitor;
        impl serde::de::Visitor<'_> for ChannelVisitor {
            type Value = Channel;
            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("stable or beta")
            }
            fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Channel, E> {
                Ok(if value.trim().eq_ignore_ascii_case("beta") { Channel::Beta } else { Channel::Stable })
            }
        }
        deserializer.deserialize_str(ChannelVisitor)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct UpdateConfig {
    #[serde(default)]
    manifest_url: String,
    #[serde(default)]
    public_key: String,
    #[serde(default = "default_automatic")]
    automatic: bool,
    #[serde(default)]
    channel: Channel,
}

impl Default for UpdateConfig {
    fn default() -> Self {
        Self { manifest_url: String::new(), public_key: String::new(), automatic: true, channel: Channel::Stable }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateConfigView {
    manifest_url: String,
    public_key: String,
    current_version: String,
    automatic: bool,
    channel: Channel,
    ready: Option<UpdateInfo>,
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

/// Where the manifest comes from before any network request: an explicit user URL wins over the channel default.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ManifestTarget {
    Url(String),
    BetaApi,
}

fn manifest_target(config: &UpdateConfig) -> ManifestTarget {
    let override_url = config.manifest_url.trim();
    if !override_url.is_empty() {
        return ManifestTarget::Url(override_url.to_string());
    }
    match config.channel {
        Channel::Stable => ManifestTarget::Url(DEFAULT_MANIFEST_URL.to_string()),
        Channel::Beta => ManifestTarget::BetaApi,
    }
}

/// The embedded key is used until the user saves an override in `update.json`.
fn effective_public_key(config: &UpdateConfig) -> String {
    let override_key = config.public_key.trim();
    if override_key.is_empty() { DEFAULT_PUBLIC_KEY.to_string() } else { override_key.to_string() }
}

/// Pure: the first check waits a minute after launch; later checks wait a day.
pub(crate) fn next_check_delay(first: bool) -> Duration {
    if first { START_DELAY } else { CHECK_INTERVAL }
}

/// Pure: the notch pill announces each version at most once.
pub(crate) fn should_show_update_pill(version: &str, last_shown: Option<&str>) -> bool {
    let version = version.trim();
    !version.is_empty() && last_shown.map(str::trim) != Some(version)
}

/// Pure: picks the `latest.json` asset URL from the GitHub releases API list.
/// The first non-draft release wins, including prereleases; drafts are skipped.
pub(crate) fn beta_manifest_url(releases: &Value) -> Result<String, String> {
    let list = releases.as_array().ok_or_else(|| "The GitHub releases list is not valid.".to_string())?;
    let release = list
        .iter()
        .find(|release| !release.get("draft").and_then(Value::as_bool).unwrap_or(false))
        .ok_or_else(|| "No published GitHub release was found.".to_string())?;
    let asset = release
        .get("assets")
        .and_then(Value::as_array)
        .and_then(|assets| assets.iter().find(|asset| asset.get("name").and_then(Value::as_str) == Some("latest.json")))
        .ok_or_else(|| "The GitHub release has no latest.json asset.".to_string())?;
    let url = asset.get("browser_download_url").and_then(Value::as_str).map(str::trim).unwrap_or_default();
    if !url.to_ascii_lowercase().starts_with("https://") {
        return Err("The update manifest address must be HTTPS.".into());
    }
    Ok(url.to_string())
}

fn path() -> PathBuf {
    crate::downloads::app_data_dir().join(FILE)
}

fn announced_path() -> PathBuf {
    crate::downloads::app_data_dir().join(ANNOUNCED_FILE)
}

fn load() -> UpdateConfig {
    std::fs::read(path()).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

fn save(config: &UpdateConfig) -> Result<(), String> {
    let path = path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let bytes = serde_json::to_vec_pretty(config).map_err(|error| error.to_string())?;
    crate::platform::keystore::atomic_write(&path, &bytes).map_err(|error| error.to_string())
}

fn view(config: UpdateConfig, ready: Option<UpdateInfo>) -> UpdateConfigView {
    UpdateConfigView {
        manifest_url: config.manifest_url,
        public_key: config.public_key,
        current_version: env!("CARGO_PKG_VERSION").to_string(),
        automatic: config.automatic,
        channel: config.channel,
        ready,
    }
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

fn ready_info() -> Option<UpdateInfo> {
    crate::lock_recovering(&READY).clone()
}

pub(crate) fn ready_version() -> Option<String> {
    crate::lock_recovering(&READY).as_ref().map(|info| info.version.clone())
}

fn init_announced() {
    let version = std::fs::read(announced_path())
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|value| value.get("version").and_then(Value::as_str).map(str::to_string));
    *crate::lock_recovering(&ANNOUNCED) = version;
}

fn announce_pill(app: &tauri::AppHandle, version: &str) {
    let notify = {
        let mut announced = crate::lock_recovering(&ANNOUNCED);
        if should_show_update_pill(version, announced.as_deref()) {
            *announced = Some(version.to_string());
            true
        } else {
            false
        }
    };
    if !notify {
        return;
    }
    let body = serde_json::json!({ "version": version }).to_string();
    let _ = crate::platform::keystore::atomic_write(&announced_path(), body.as_bytes());
    let _ = app.emit(UPDATE_PILL_EVENT, serde_json::json!({ "version": version }));
}

fn publish_result(app: &tauri::AppHandle, info: &UpdateInfo) {
    *crate::lock_recovering(&READY) = info.available.then(|| info.clone());
    let _ = app.emit(UPDATE_AVAILABLE_EVENT, info);
    crate::tray::refresh(app);
    if info.available {
        announce_pill(app, &info.version);
    }
}

/// Starts the background loop: first check 60 s after launch, then every 24 h while running.
/// Offline or failed checks only log and retry on the next cycle; nothing installs without a click.
pub fn start(app: tauri::AppHandle) {
    init_announced();
    tauri::async_runtime::spawn(async move {
        let mut first = true;
        loop {
            tokio::time::sleep(next_check_delay(first)).await;
            first = false;
            let config = load();
            if !config.automatic {
                continue;
            }
            match fetch_manifest(&config).await {
                Ok((info, _)) => publish_result(&app, &info),
                Err(error) => eprintln!("charlie update check: {}", crate::brain::redact(&error)),
            }
        }
    });
}

#[tauri::command]
pub fn update_get() -> UpdateConfigView {
    view(load(), ready_info())
}

#[tauri::command]
pub fn update_save(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    automatic: Option<bool>,
    channel: Option<Channel>,
) -> Result<UpdateConfigView, String> {
    crate::require_window(&window, &["island"])?;
    let mut config = load();
    let previous_channel = config.channel;
    if let Some(automatic) = automatic {
        config.automatic = automatic;
    }
    if let Some(channel) = channel {
        config.channel = channel;
    }
    save(&config)?;
    if config.channel != previous_channel {
        *crate::lock_recovering(&READY) = None;
        crate::tray::refresh(&app);
    }
    Ok(view(config, ready_info()))
}

fn validate_manifest_url(value: &str) -> Result<String, String> {
    let text = value.trim();
    if text.is_empty() || text.len() > 2048 || !text.to_ascii_lowercase().starts_with("https://") || crate::brain::endpoint(text).is_err() {
        return Err("The update manifest address must be HTTPS.".into());
    }
    Ok(text.to_string())
}

/// GitHub release downloads redirect from github.com to its asset host; other redirects stay refused.
fn allowed_redirect(url: &reqwest::Url) -> bool {
    url.scheme() == "https"
        && matches!(
            url.host_str(),
            Some("github.com" | "api.github.com" | "objects.githubusercontent.com" | "release-assets.githubusercontent.com")
        )
}

fn update_client(timeout: Duration) -> Result<reqwest::Client, String> {
    let policy = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() > 10 {
            attempt.error("too many redirects")
        } else if allowed_redirect(attempt.url()) {
            attempt.follow()
        } else {
            attempt.error("redirect target is not an allowed GitHub HTTPS host")
        }
    });
    reqwest::Client::builder().redirect(policy).timeout(timeout).user_agent("Charlie").build().map_err(|error| error.to_string())
}

async fn fetch_beta_manifest_url() -> Result<String, String> {
    let client = update_client(Duration::from_secs(10))?;
    let response = client
        .get(BETA_RELEASES_URL)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .map_err(|error| format!("GitHub releases could not be fetched: {}", crate::brain::redact(&error.to_string())))?;
    if !response.status().is_success() {
        return Err(format!("GitHub releases answered {}.", response.status()));
    }
    if response.content_length().is_some_and(|length| length > MAX_RELEASES_BYTES as u64) {
        return Err("The GitHub releases list is too large.".into());
    }
    let bytes = response.bytes().await.map_err(|error| error.to_string())?;
    if bytes.len() > MAX_RELEASES_BYTES {
        return Err("The GitHub releases list is too large.".into());
    }
    let releases: Value = serde_json::from_slice(&bytes).map_err(|_| "The GitHub releases list is not valid JSON.".to_string())?;
    beta_manifest_url(&releases)
}

async fn resolve_manifest_url(config: &UpdateConfig) -> Result<String, String> {
    match manifest_target(config) {
        ManifestTarget::Url(url) => validate_manifest_url(&url),
        ManifestTarget::BetaApi => fetch_beta_manifest_url().await.and_then(|url| validate_manifest_url(&url)),
    }
}

async fn fetch_manifest_from(manifest_url: &str, public_key: &str) -> Result<UpdateInfo, String> {
    let client = update_client(Duration::from_secs(10))?;
    let response = client
        .get(manifest_url)
        .send()
        .await
        .map_err(|error| format!("Update manifest could not be fetched: {}", crate::brain::redact(&error.to_string())))?;
    if !response.status().is_success() {
        return Err(format!("Update manifest answered {}.", response.status()));
    }
    if response.content_length().is_some_and(|length| length > MAX_MANIFEST_BYTES as u64) {
        return Err("Update manifest is too large.".into());
    }
    let bytes = response.bytes().await.map_err(|error| error.to_string())?;
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err("Update manifest is too large.".into());
    }
    let manifest: Value = serde_json::from_slice(&bytes).map_err(|_| "Update manifest is not valid JSON.".to_string())?;
    verify_manifest(&manifest, public_key)
}

async fn fetch_manifest(config: &UpdateConfig) -> Result<(UpdateInfo, String), String> {
    let manifest_url = resolve_manifest_url(config).await?;
    let info = fetch_manifest_from(&manifest_url, &effective_public_key(config)).await?;
    Ok((info, manifest_url))
}

#[tauri::command]
pub async fn update_check(app: tauri::AppHandle) -> Result<UpdateInfo, String> {
    let config = load();
    let (info, _) = fetch_manifest(&config).await?;
    publish_result(&app, &info);
    Ok(info)
}

async fn download_verified(info: &UpdateInfo, manifest_url: &str) -> Result<PathBuf, String> {
    let manifest_host = reqwest::Url::parse(manifest_url).ok().and_then(|url| url.host_str().map(str::to_string));
    let installer_host = reqwest::Url::parse(&info.url).ok().and_then(|url| url.host_str().map(str::to_string));
    if manifest_host.is_none() || manifest_host != installer_host {
        return Err("The update installer must come from the same host as the manifest.".into());
    }
    let client = update_client(Duration::from_secs(120))?;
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
async fn install_update(app: tauri::AppHandle) -> Result<String, String> {
    if INSTALLING.swap(true, Ordering::AcqRel) {
        return Err("An update is already installing.".into());
    }
    let outcome = install_update_inner(&app).await;
    if outcome.is_err() {
        INSTALLING.store(false, Ordering::Release);
    }
    outcome
}

/// Pure: the hidden `cmd` arguments that run the installer silently, wait for it, then reopen Charlie.
fn update_command(installer: &std::path::Path, relaunch: &std::path::Path) -> Vec<std::ffi::OsString> {
    let mut args: Vec<std::ffi::OsString> = ["/C", "start", "", "/wait"].iter().map(Into::into).collect();
    args.push(installer.into());
    args.extend(["/S", "&&", "start", ""].iter().map(Into::into));
    args.push(relaunch.into());
    args
}

async fn install_update_inner(app: &tauri::AppHandle) -> Result<String, String> {
    let config = load();
    let (info, manifest_url) = fetch_manifest(&config).await?;
    if !info.available {
        return Err("Charlie is already up to date.".into());
    }
    let installer = download_verified(&info, &manifest_url).await?;
    let relaunch = std::env::current_exe().map_err(|error| error.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut command = std::process::Command::new("cmd");
        command.args(update_command(&installer, &relaunch));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        command.spawn().map(|_| ())
    })
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| format!("The installer could not start: {error}"))?;
    app.exit(0);
    Ok(info.version)
}

#[tauri::command]
pub async fn update_install(window: tauri::WebviewWindow, app: tauri::AppHandle) -> Result<String, String> {
    crate::require_window(&window, &["island"])?;
    install_update(app).await
}

pub(crate) fn install_from_tray(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        if let Err(error) = install_update(app).await {
            eprintln!("charlie update: {}", crate::brain::redact(&error));
        }
    });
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
    fn an_update_installs_silently_then_reopens_charlie() {
        let args = update_command(std::path::Path::new("C:/tmp/Charlie setup.exe"), std::path::Path::new("C:/Apps/Charlie/charlie.exe"));
        let args: Vec<String> = args.iter().map(|arg| arg.to_string_lossy().into_owned()).collect();
        assert_eq!(args, ["/C", "start", "", "/wait", "C:/tmp/Charlie setup.exe", "/S", "&&", "start", "", "C:/Apps/Charlie/charlie.exe"]);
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

    #[test]
    fn default_config_uses_the_built_in_manifest_url_and_public_key() {
        let config = UpdateConfig::default();
        assert!(config.automatic);
        assert_eq!(config.channel, Channel::Stable);
        assert_eq!(manifest_target(&config), ManifestTarget::Url(DEFAULT_MANIFEST_URL.to_string()));
        assert_eq!(
            DEFAULT_MANIFEST_URL,
            "https://github.com/ItisPhoenix/Charlie/releases/latest/download/latest.json"
        );
        assert_eq!(effective_public_key(&config), DEFAULT_PUBLIC_KEY);
        assert_eq!(DEFAULT_PUBLIC_KEY, "d8WDajB0JdV80s4lysnm7x8bpqSCprPXt2XZJEBto+U=");
        assert!(verify_public_key(DEFAULT_PUBLIC_KEY).is_ok());
    }

    #[test]
    fn user_overrides_win_over_built_in_defaults_and_legacy_files_keep_defaults() {
        let overridden: UpdateConfig = serde_json::from_str(
            r#"{"manifest_url":"https://example.com/latest.json","public_key":"custom-key","automatic":false,"channel":"beta"}"#,
        )
        .unwrap();
        assert_eq!(manifest_target(&overridden), ManifestTarget::Url("https://example.com/latest.json".to_string()));
        assert_eq!(effective_public_key(&overridden), "custom-key");
        assert!(!overridden.automatic);
        assert_eq!(overridden.channel, Channel::Beta);
        assert_eq!(manifest_target(&UpdateConfig::default()), ManifestTarget::Url(DEFAULT_MANIFEST_URL.to_string()));

        let legacy: UpdateConfig = serde_json::from_str(r#"{"manifest_url":"https://example.com/latest.json"}"#).unwrap();
        assert!(legacy.automatic);
        assert_eq!(legacy.channel, Channel::Stable);
        assert_eq!(effective_public_key(&legacy), DEFAULT_PUBLIC_KEY);
        assert_eq!(manifest_target(&legacy), ManifestTarget::Url("https://example.com/latest.json".to_string()));
    }

    #[test]
    fn channel_parsing_and_beta_release_selection_use_the_first_non_draft_release() {
        let stable: UpdateConfig = serde_json::from_str(r#"{"channel":"stable"}"#).unwrap();
        assert_eq!(stable.channel, Channel::Stable);
        let beta: UpdateConfig = serde_json::from_str(r#"{"channel":"beta"}"#).unwrap();
        assert_eq!(beta.channel, Channel::Beta);
        assert_eq!(manifest_target(&beta), ManifestTarget::BetaApi);
        assert_eq!(BETA_RELEASES_URL, "https://api.github.com/repos/ItisPhoenix/Charlie/releases");

        let releases = serde_json::json!([
            {
                "tag_name": "v0.3.0-beta.2",
                "draft": true,
                "prerelease": true,
                "assets": [
                    {"name": "latest.json", "browser_download_url": "https://github.com/ItisPhoenix/Charlie/releases/download/v0.3.0-beta.2/latest.json"}
                ]
            },
            {
                "tag_name": "v0.3.0-beta.1",
                "draft": false,
                "prerelease": true,
                "assets": [
                    {"name": "Charlie_0.3.0-beta.1_x64-setup.exe", "browser_download_url": "https://github.com/ItisPhoenix/Charlie/releases/download/v0.3.0-beta.1/Charlie_0.3.0-beta.1_x64-setup.exe"},
                    {"name": "latest.json", "browser_download_url": "https://github.com/ItisPhoenix/Charlie/releases/download/v0.3.0-beta.1/latest.json"}
                ]
            },
            {
                "tag_name": "v0.2.0",
                "draft": false,
                "prerelease": false,
                "assets": [
                    {"name": "latest.json", "browser_download_url": "https://github.com/ItisPhoenix/Charlie/releases/download/v0.2.0/latest.json"}
                ]
            }
        ]);
        assert_eq!(
            beta_manifest_url(&releases).unwrap(),
            "https://github.com/ItisPhoenix/Charlie/releases/download/v0.3.0-beta.1/latest.json"
        );
        let no_asset = serde_json::json!([{"draft": false, "prerelease": false, "assets": []}]);
        assert!(beta_manifest_url(&no_asset).unwrap_err().contains("latest.json"));
        let http_asset = serde_json::json!([{
            "draft": false,
            "assets": [{"name": "latest.json", "browser_download_url": "http://example.com/latest.json"}]
        }]);
        assert!(beta_manifest_url(&http_asset).is_err());
    }

    #[test]
    fn update_redirects_only_follow_github_https_hosts() {
        assert!(allowed_redirect(&reqwest::Url::parse("https://github.com/ItisPhoenix/Charlie/releases/download/v0.2.0/latest.json").unwrap()));
        assert!(allowed_redirect(&reqwest::Url::parse("https://release-assets.githubusercontent.com/asset").unwrap()));
        assert!(!allowed_redirect(&reqwest::Url::parse("http://github.com/asset").unwrap()));
        assert!(!allowed_redirect(&reqwest::Url::parse("https://example.com/asset").unwrap()));
    }

    #[test]
    fn schedule_checks_after_a_start_delay_then_daily() {
        assert_eq!(START_DELAY, Duration::from_secs(60));
        assert_eq!(CHECK_INTERVAL, Duration::from_secs(24 * 60 * 60));
        assert_eq!(next_check_delay(true), Duration::from_secs(60));
        assert_eq!(next_check_delay(false), Duration::from_secs(24 * 60 * 60));
    }

    #[test]
    fn the_notch_pill_is_shown_once_per_version() {
        assert!(should_show_update_pill("0.2.0", None));
        assert!(should_show_update_pill("0.2.0", Some("0.1.0")));
        assert!(!should_show_update_pill("0.2.0", Some("0.2.0")));
        assert!(!should_show_update_pill("", None));
        let mut announced: Option<String> = None;
        for _ in 0..3 {
            if should_show_update_pill("0.2.0", announced.as_deref()) {
                announced = Some("0.2.0".to_string());
            }
        }
        assert_eq!(announced.as_deref(), Some("0.2.0"));
        assert!(should_show_update_pill("0.3.0", announced.as_deref()));
    }
}
