//! Real 3D models for object3d figures: search free-licence public sources for a matching
//! GLB/glTF (<= 30 MB), download over HTTPS into `%APPDATA%\dev.charlie.app\models3d`, record
//! the SHA-256, validate the file as untrusted data before caching, and serve the verified bytes.

use futures_util::future::join4;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub(crate) const MAX_MODEL_BYTES: u64 = 30 * 1024 * 1024;
const CACHE_DIR: &str = "models3d";
const SEARCH_TIMEOUT: Duration = Duration::from_secs(8);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_ATTEMPTS: usize = 3;
const MAX_QUERY_CHARS: usize = 80;
const SCORE_THRESHOLD: f32 = 0.6;

const POLYHAVEN_ASSETS: &str = "https://api.polyhaven.com/assets?t=models";
const NASA_TREE: &str = "https://api.github.com/repos/nasa/NASA-3D-Resources/git/trees/master?recursive=1";
const SMITHSONIAN_SEARCH: &str = "https://3d-api.si.edu/api/v1.0/content/file/search";
const SKETCHFAB_SEARCH: &str = "https://api.sketchfab.com/v3/search";

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ModelCandidate {
    pub source: &'static str,
    pub id: String,
    pub name: String,
    pub url: String,
    pub format: &'static str,
    pub size: u64,
    pub license: String,
    pub credit: String,
    pub page_url: String,
    pub requires_login: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelMeta {
    pub sha256: String,
    pub name: String,
    pub source: String,
    pub license: String,
    pub license_url: String,
    pub credit: String,
    pub page_url: String,
    pub format: String,
    pub bytes: u64,
    pub url: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct FindResult {
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<ModelMeta>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CacheRecord {
    meta: ModelMeta,
    query: String,
    cached_at_ms: u64,
}

fn normalized_license(license: &str) -> String {
    license.trim().to_ascii_lowercase().replace(['_', ' '], "-")
}

fn cc_license(license: &str) -> bool {
    let license = normalized_license(license);
    matches!(license.as_str(), "cc0" | "cc0-1.0") || license.starts_with("cc-by")
}

fn public_domain_license(license: &str) -> bool {
    let license = normalized_license(license);
    license == "pdm"
        || license == "pdm-1.0"
        || license.contains("public-domain")
        || license.contains("publicdomain")
        || license.contains("nasa")
}

/// Pure: whether a source's licence is free for a locally cached model.
pub(crate) fn license_allowed(source: &str, license: &str) -> bool {
    let license = normalized_license(license);
    if license.is_empty() {
        return false;
    }
    match source {
        "sketchfab" => cc_license(&license),
        "polyhaven" | "smithsonian" => license == "cc0" || license == "cc0-1.0" || public_domain_license(&license),
        "nasa" => public_domain_license(&license) || cc_license(&license),
        _ => false,
    }
}

fn model_format_for_path(path: &str) -> Option<&'static str> {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".glb") {
        Some("glb")
    } else if lower.ends_with(".gltf") {
        Some("gltf")
    } else {
        None
    }
}

fn model_format(url: &str) -> Option<&'static str> {
    let parsed = reqwest::Url::parse(url).ok()?;
    model_format_for_path(parsed.path())
}

fn https_url(url: &str) -> bool {
    reqwest::Url::parse(url).ok().is_some_and(|parsed| {
        parsed.scheme() == "https" && parsed.username().is_empty() && parsed.password().is_none()
    })
}

fn host_allowed(source: &str, url: &str) -> bool {
    let Some(host) = reqwest::Url::parse(url).ok().and_then(|parsed| parsed.host_str().map(str::to_ascii_lowercase)) else {
        return false;
    };
    let allowed: &[&str] = match source {
        "polyhaven" => &["dl.polyhaven.org", "dl.polyhaven.com", "cdn.polyhaven.com", "polyhaven.com"],
        "nasa" => &["raw.githubusercontent.com"],
        "smithsonian" => &["3d-api.si.edu", "ids.si.edu", "3d.si.edu"],
        "sketchfab" => &["media.sketchfab.com", "cdn.sketchfab.com", "sketchfab.com"],
        _ => return false,
    };
    allowed.iter().any(|base| host == *base || host.ends_with(&format!(".{base}")))
}

/// Pure: whether a candidate is a free-licence HTTPS GLB/glTF inside the 30 MB cap.
pub(crate) fn candidate_allowed(candidate: &ModelCandidate) -> bool {
    if !https_url(&candidate.url) || !host_allowed(candidate.source, &candidate.url) {
        return false;
    }
    if !matches!(candidate.format, "glb" | "gltf") || model_format(&candidate.url) != Some(candidate.format) {
        return false;
    }
    if candidate.size > MAX_MODEL_BYTES {
        return false;
    }
    if !license_allowed(candidate.source, &candidate.license) {
        return false;
    }
    match candidate.source {
        "polyhaven" | "nasa" | "smithsonian" => true,
        "sketchfab" => !candidate.requires_login && cc_license(&candidate.license),
        _ => false,
    }
}

fn candidate_score(query: &str, candidate: &ModelCandidate) -> f32 {
    crate::fast_lane::score_text(query, &candidate.name).max(crate::fast_lane::score_text(query, &candidate.id))
}

fn source_rank(source: &str) -> u8 {
    match source {
        "polyhaven" => 0,
        "smithsonian" => 1,
        "nasa" => 2,
        "sketchfab" => 3,
        _ => 4,
    }
}

fn size_rank(size: u64) -> u64 {
    if size == 0 {
        u64::MAX
    } else {
        size
    }
}

/// Pure: eligible candidates ordered by name match, then source preference, size and id.
pub(crate) fn eligible_ranked(query: &str, candidates: impl IntoIterator<Item = ModelCandidate>) -> Vec<ModelCandidate> {
    let mut scored: Vec<(f32, ModelCandidate)> = candidates
        .into_iter()
        .filter(candidate_allowed)
        .filter_map(|candidate| {
            let score = candidate_score(query, &candidate);
            (score >= SCORE_THRESHOLD).then_some((score, candidate))
        })
        .collect();
    scored.sort_by(|(left_score, left), (right_score, right)| {
        right_score
            .partial_cmp(left_score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| source_rank(left.source).cmp(&source_rank(right.source)))
            .then_with(|| size_rank(left.size).cmp(&size_rank(right.size)))
            .then_with(|| left.id.cmp(&right.id))
    });
    scored.into_iter().map(|(_, candidate)| candidate).collect()
}

fn json_u64(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_f64().filter(|number| number.is_finite() && *number >= 0.0).map(|number| number.round() as u64))
}

fn file_stem(url: &str) -> String {
    let path = reqwest::Url::parse(url).map(|parsed| parsed.path().to_string()).unwrap_or_else(|_| url.to_string());
    let name = path.rsplit('/').next().unwrap_or(&path);
    name.rsplit_once('.').map(|(stem, _)| stem).unwrap_or(name).to_string()
}

fn polyhaven_parse_files(id: &str, name: &str, credit: &str, files: &Value) -> Vec<ModelCandidate> {
    fn walk(id: &str, name: &str, credit: &str, value: &Value, out: &mut Vec<ModelCandidate>) {
        match value {
            Value::Object(map) => {
                if let Some(url) = map.get("url").and_then(Value::as_str) {
                    if let Some(format) = model_format(url) {
                        let size = map.get("size").and_then(json_u64).unwrap_or(0);
                        out.push(ModelCandidate {
                            source: "polyhaven",
                            id: id.to_string(),
                            name: name.to_string(),
                            url: url.to_string(),
                            format,
                            size,
                            license: "CC0-1.0".to_string(),
                            credit: credit.to_string(),
                            page_url: format!("https://polyhaven.com/a/{id}"),
                            requires_login: false,
                        });
                        return;
                    }
                }
                for child in map.values() {
                    walk(id, name, credit, child, out);
                }
            }
            Value::Array(items) => {
                for item in items {
                    walk(id, name, credit, item, out);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(id, name, credit, files, &mut out);
    out
}

fn github_url(base: &str, path: &str) -> String {
    let Ok(mut url) = reqwest::Url::parse(base) else {
        return base.to_string();
    };
    if let Ok(mut segments) = url.path_segments_mut() {
        for segment in path.split('/') {
            segments.push(segment);
        }
    }
    url.to_string()
}

fn nasa_parse_tree(body: &Value) -> Vec<ModelCandidate> {
    let Some(entries) = body.get("tree").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries {
        if entry.get("type").and_then(Value::as_str) != Some("blob") {
            continue;
        }
        let Some(path) = entry.get("path").and_then(Value::as_str) else {
            continue;
        };
        let Some(format) = model_format_for_path(path) else {
            continue;
        };
        let size = entry.get("size").and_then(json_u64).unwrap_or(0);
        if size > MAX_MODEL_BYTES {
            continue;
        }
        let filename = path.rsplit('/').next().unwrap_or(path);
        let stem = filename.rsplit_once('.').map(|(stem, _)| stem).unwrap_or(filename);
        let name = stem.replace(['_', '-'], " ");
        let url = github_url("https://raw.githubusercontent.com/nasa/NASA-3D-Resources/master", path);
        let page_url = github_url("https://github.com/nasa/NASA-3D-Resources/blob/master", path);
        out.push(ModelCandidate {
            source: "nasa",
            id: path.to_string(),
            name,
            url,
            format,
            size,
            license: "Public Domain (NASA)".to_string(),
            credit: "NASA 3D Resources".to_string(),
            page_url,
            requires_login: false,
        });
    }
    out
}

fn smithsonian_parse(body: &Value) -> Vec<ModelCandidate> {
    fn push(out: &mut Vec<ModelCandidate>, seen: &mut HashSet<String>, url: &str, name: &str, id: &str, size: u64) {
        let Some(format) = model_format(url) else {
            return;
        };
        if !seen.insert(url.to_string()) {
            return;
        }
        let fallback = file_stem(url);
        let name = if name.trim().is_empty() { fallback.clone() } else { name.trim().to_string() };
        let id = if id.trim().is_empty() { fallback } else { id.trim().to_string() };
        out.push(ModelCandidate {
            source: "smithsonian",
            id: id.clone(),
            name,
            url: url.to_string(),
            format,
            size,
            license: "CC0-1.0".to_string(),
            credit: "Smithsonian Open Access".to_string(),
            page_url: format!("https://3d.si.edu/object/{id}"),
            requires_login: false,
        });
    }
    fn walk(value: &Value, out: &mut Vec<ModelCandidate>, seen: &mut HashSet<String>) {
        match value {
            Value::Array(items) => {
                for item in items {
                    walk(item, out, seen);
                }
            }
            Value::Object(map) => {
                let direct_name = ["name", "title", "label"]
                    .iter()
                    .find_map(|key| map.get(*key).and_then(Value::as_str))
                    .unwrap_or("");
                let nested_name = ["content", "model", "item", "asset", "record"]
                    .iter()
                    .find_map(|key| {
                        map.get(*key).and_then(Value::as_object).and_then(|object| {
                            ["title", "name", "label"].iter().find_map(|name_key| object.get(*name_key).and_then(Value::as_str))
                        })
                    })
                    .unwrap_or("");
                let name = if !direct_name.is_empty() { direct_name } else { nested_name };
                let id = ["id", "content_id", "uid", "guid", "record_id"]
                    .iter()
                    .find_map(|key| map.get(*key).and_then(Value::as_str))
                    .unwrap_or("");
                let mut size = ["size", "file_size", "filesize"].iter().find_map(|key| map.get(*key).and_then(json_u64)).unwrap_or(0);
                if size == 0 {
                    size = ["file", "model", "asset"]
                        .iter()
                        .find_map(|key| {
                            map.get(*key).and_then(Value::as_object).and_then(|object| {
                                object.get("size").or_else(|| object.get("file_size")).and_then(json_u64)
                            })
                        })
                        .unwrap_or(0);
                }
                for key in ["url", "download_url", "file_url", "model_url", "uri", "href"] {
                    if let Some(url) = map.get(key).and_then(Value::as_str) {
                        push(out, seen, url, name, id, size);
                    }
                }
                for container in ["content", "model", "file", "asset", "item"] {
                    if let Some(object) = map.get(container).and_then(Value::as_object) {
                        for key in ["url", "download_url", "file_url", "model_url", "uri", "href"] {
                            if let Some(url) = object.get(key).and_then(Value::as_str) {
                                push(out, seen, url, name, id, size);
                            }
                        }
                    }
                }
                for child in map.values() {
                    walk(child, out, seen);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    walk(body, &mut out, &mut seen);
    out
}

fn sketchfab_parse(body: &Value) -> Vec<ModelCandidate> {
    let Some(results) = body.get("results").and_then(Value::as_array) else {
        return Vec::new();
    };
    results
        .iter()
        .filter_map(|item| {
            let uid = item
                .get("uid")
                .and_then(Value::as_str)
                .or_else(|| item.get("id").and_then(Value::as_str))
                .unwrap_or("")
                .trim();
            let name = item.get("name").and_then(Value::as_str).unwrap_or("").trim();
            let license = item
                .get("license")
                .and_then(|license| license.get("slug").and_then(Value::as_str).or_else(|| license.as_str()))
                .unwrap_or("")
                .trim();
            let credit = item
                .get("user")
                .and_then(|user| user.get("displayName").and_then(Value::as_str).or_else(|| user.get("username").and_then(Value::as_str)))
                .unwrap_or("Sketchfab");
            let downloadable = item.get("isDownloadable").and_then(Value::as_bool).unwrap_or(false);
            let direct = ["download_url", "downloadUrl", "url"]
                .iter()
                .find_map(|key| item.get(*key).and_then(Value::as_str))
                .filter(|url| model_format(url).is_some());
            let format = direct.and_then(model_format).unwrap_or("glb");
            let size = item.get("size").or_else(|| item.get("download_size")).and_then(json_u64).unwrap_or(0);
            Some(ModelCandidate {
                source: "sketchfab",
                id: uid.to_string(),
                name: name.to_string(),
                url: direct.unwrap_or("").to_string(),
                format,
                size,
                license: license.to_string(),
                credit: credit.to_string(),
                page_url: format!("https://sketchfab.com/3d-models/{uid}"),
                requires_login: !(downloadable && direct.is_some()),
            })
        })
        .collect()
}

fn http_client(timeout: Duration) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .user_agent("Charlie/0.1.0")
        .build()
        .map_err(|error| error.to_string())
}

async fn get_json(client: &reqwest::Client, url: &str) -> Result<Value, String> {
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|error| crate::brain::redact(&error.to_string()))?;
    if !response.status().is_success() {
        return Err(format!("HTTP {}", response.status().as_u16()));
    }
    response.json::<Value>().await.map_err(|_| "Unreadable reply.".to_string())
}

async fn fetch_polyhaven(query: &str, client: &reqwest::Client) -> Vec<ModelCandidate> {
    let Ok(body) = get_json(client, POLYHAVEN_ASSETS).await else {
        return Vec::new();
    };
    let Some(assets) = body.as_object() else {
        return Vec::new();
    };
    let mut scored: Vec<(f32, String, String, String)> = Vec::new();
    for (id, asset) in assets {
        let name = asset.get("name").and_then(Value::as_str).unwrap_or(id).trim().to_string();
        let score = crate::fast_lane::score_text(query, &name).max(crate::fast_lane::score_text(query, id));
        if score < SCORE_THRESHOLD {
            continue;
        }
        let credit = asset
            .get("authors")
            .and_then(Value::as_object)
            .map(|authors| authors.keys().cloned().collect::<Vec<_>>().join(", "))
            .filter(|credit| !credit.trim().is_empty())
            .unwrap_or_else(|| "Poly Haven".to_string());
        scored.push((score, id.clone(), name, credit));
    }
    scored.sort_by(|left, right| {
        right
            .0
            .partial_cmp(&left.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| left.1.cmp(&right.1))
    });
    let mut out = Vec::new();
    for (_, id, name, credit) in scored.into_iter().take(MAX_ATTEMPTS) {
        let Ok(files) = get_json(client, &format!("https://api.polyhaven.com/files/{id}")).await else {
            continue;
        };
        out.extend(polyhaven_parse_files(&id, &name, &credit, &files));
    }
    out
}

async fn fetch_nasa(client: &reqwest::Client) -> Vec<ModelCandidate> {
    match get_json(client, NASA_TREE).await {
        Ok(body) => nasa_parse_tree(&body),
        Err(_) => Vec::new(),
    }
}

async fn fetch_smithsonian(query: &str, client: &reqwest::Client) -> Vec<ModelCandidate> {
    let Ok(mut url) = reqwest::Url::parse(SMITHSONIAN_SEARCH) else {
        return Vec::new();
    };
    url.query_pairs_mut().append_pair("q", query);
    match get_json(client, url.as_str()).await {
        Ok(body) => smithsonian_parse(&body),
        Err(_) => Vec::new(),
    }
}

async fn fetch_sketchfab(query: &str, client: &reqwest::Client) -> Vec<ModelCandidate> {
    let Ok(mut url) = reqwest::Url::parse(SKETCHFAB_SEARCH) else {
        return Vec::new();
    };
    url.query_pairs_mut().append_pair("type", "models").append_pair("q", query).append_pair("downloadable", "true");
    match get_json(client, url.as_str()).await {
        Ok(body) => sketchfab_parse(&body),
        Err(_) => Vec::new(),
    }
}

async fn search_candidates(query: &str, client: &reqwest::Client) -> Vec<ModelCandidate> {
    let (polyhaven, nasa, smithsonian, sketchfab) = join4(
        fetch_polyhaven(query, client),
        fetch_nasa(client),
        fetch_smithsonian(query, client),
        fetch_sketchfab(query, client),
    )
    .await;
    [polyhaven, nasa, smithsonian, sketchfab].concat()
}

fn reject_external_uris(value: &Value) -> Result<(), String> {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                if key == "uri" {
                    if let Some(uri) = child.as_str() {
                        let trimmed = uri.trim();
                        let lower = trimmed.to_ascii_lowercase();
                        if !trimmed.is_empty() && !lower.starts_with("data:") {
                            return Err("Model references external resources.".to_string());
                        }
                        if lower.contains("javascript:") || lower.contains("image/svg") || lower.contains("svg+xml") {
                            return Err("Model contains an unsupported data URI.".to_string());
                        }
                    }
                }
                reject_external_uris(child)?;
            }
        }
        Value::Array(items) => {
            for item in items {
                reject_external_uris(item)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn read_u32_le(bytes: &[u8], offset: usize) -> Option<u32> {
    bytes.get(offset..offset + 4).map(|slice| u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

/// Pure: parse and validate an untrusted GLB/glTF before it is cached or loaded (GLTFLoader only, no external URIs).
pub(crate) fn validate_model_bytes(bytes: &[u8], format: &str) -> Result<(), String> {
    if bytes.is_empty() {
        return Err("Model file is empty.".to_string());
    }
    if bytes.len() as u64 > MAX_MODEL_BYTES {
        return Err("Model is larger than 30 MB.".to_string());
    }
    let json_bytes: &[u8] = match format {
        "glb" => {
            if !bytes.starts_with(b"glTF") {
                return Err("Model is not a GLB file.".to_string());
            }
            if read_u32_le(bytes, 4) != Some(2) {
                return Err("Model is not glTF 2.0.".to_string());
            }
            if read_u32_le(bytes, 8) != Some(bytes.len() as u32) {
                return Err("GLB length is invalid.".to_string());
            }
            let chunk_length = read_u32_le(bytes, 12).ok_or_else(|| "GLB header is truncated.".to_string())? as usize;
            if read_u32_le(bytes, 16) != Some(0x4E4F534A) {
                return Err("GLB first chunk is not JSON.".to_string());
            }
            let end = 20usize.checked_add(chunk_length).ok_or_else(|| "GLB chunk length is invalid.".to_string())?;
            if end > bytes.len() {
                return Err("GLB JSON chunk is truncated.".to_string());
            }
            &bytes[20..end]
        }
        "gltf" => bytes,
        _ => return Err("Unsupported model format.".to_string()),
    };
    let value: Value = serde_json::from_slice(json_bytes).map_err(|_| "Model JSON is invalid.".to_string())?;
    let version = value
        .get("asset")
        .and_then(|asset| asset.get("version"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if !version.starts_with('2') {
        return Err("Model is not glTF 2.0.".to_string());
    }
    let has_meshes = value
        .get("meshes")
        .and_then(Value::as_array)
        .is_some_and(|meshes| !meshes.is_empty());
    if !has_meshes {
        return Err("Model has no meshes.".to_string());
    }
    reject_external_uris(&value)?;
    Ok(())
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn cache_dir() -> PathBuf {
    crate::downloads::app_data_dir().join(CACHE_DIR)
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |duration| duration.as_millis() as u64)
}

fn license_url(license: &str) -> String {
    let license = normalized_license(license);
    if license.starts_with("cc0") {
        "https://creativecommons.org/publicdomain/zero/1.0/".to_string()
    } else if license.starts_with("cc-by") {
        "https://creativecommons.org/licenses/".to_string()
    } else if license.contains("nasa") || license.contains("public") {
        "https://www.nasa.gov/nasa-brand-center/images-and-media/".to_string()
    } else {
        String::new()
    }
}

async fn download_and_cache(client: &reqwest::Client, candidate: &ModelCandidate, query: &str) -> Result<ModelMeta, String> {
    if !candidate_allowed(candidate) {
        return Err("Model candidate is not allowed.".to_string());
    }
    let mut response = client
        .get(&candidate.url)
        .timeout(DOWNLOAD_TIMEOUT)
        .send()
        .await
        .map_err(|error| format!("Download failed: {}", crate::brain::redact(&error.to_string())))?;
    if !response.status().is_success() {
        return Err(format!("Download answered HTTP {}.", response.status().as_u16()));
    }
    if response.content_length().is_some_and(|length| length > MAX_MODEL_BYTES) {
        return Err("Model is larger than 30 MB.".to_string());
    }
    let mut bytes: Vec<u8> = Vec::with_capacity(response.content_length().unwrap_or(0).min(MAX_MODEL_BYTES) as usize);
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| format!("Download broke off: {}", crate::brain::redact(&error.to_string())))?
    {
        if bytes.len() as u64 + chunk.len() as u64 > MAX_MODEL_BYTES {
            return Err("Model is larger than 30 MB.".to_string());
        }
        bytes.extend_from_slice(&chunk);
    }
    let dir = cache_dir();
    let temp = dir.join(format!("download-{}-{}.part", std::process::id(), now_ms()));
    let write_dir = dir.clone();
    let write_temp = temp.clone();
    let write_format = candidate.format;
    let (sha256, received) = tauri::async_runtime::spawn_blocking(move || -> Result<(String, u64), String> {
        std::fs::create_dir_all(&write_dir).map_err(|error| format!("Could not create model cache: {error}"))?;
        std::fs::write(&write_temp, &bytes).map_err(|error| format!("Could not write model: {error}"))?;
        let sha256 = sha256_hex(&bytes);
        if let Err(error) = validate_model_bytes(&bytes, write_format) {
            let _ = std::fs::remove_file(&write_temp);
            return Err(error);
        }
        let dest = write_dir.join(format!("{sha256}.{write_format}"));
        std::fs::rename(&write_temp, &dest).map_err(|error| format!("Could not save model: {error}"))?;
        Ok((sha256, bytes.len() as u64))
    })
    .await
    .map_err(|error| error.to_string())??;
    let meta = ModelMeta {
        sha256: sha256.clone(),
        name: candidate.name.trim().chars().take(80).collect(),
        source: candidate.source.to_string(),
        license: candidate.license.clone(),
        license_url: license_url(&candidate.license),
        credit: candidate.credit.trim().chars().take(120).collect(),
        page_url: candidate.page_url.clone(),
        format: candidate.format.to_string(),
        bytes: received,
        url: candidate.url.clone(),
    };
    let record = CacheRecord { meta: meta.clone(), query: query.to_string(), cached_at_ms: now_ms() };
    let record_bytes = serde_json::to_vec_pretty(&record).map_err(|error| error.to_string())?;
    let record_path = dir.join(format!("{sha256}.json"));
    tauri::async_runtime::spawn_blocking(move || crate::platform::keystore::atomic_write(&record_path, &record_bytes))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| format!("{error:?}"))?;
    Ok(meta)
}

fn cached_for_query(query: &str) -> Option<ModelMeta> {
    let dir = cache_dir();
    let entries = std::fs::read_dir(&dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|extension| extension.to_str()) != Some("json") {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let Ok(record) = serde_json::from_slice::<CacheRecord>(&bytes) else {
            continue;
        };
        if !record.query.eq_ignore_ascii_case(query) {
            continue;
        }
        let meta = record.meta;
        if !valid_sha256(&meta.sha256) || !matches!(meta.format.as_str(), "glb" | "gltf") || meta.bytes == 0 || meta.bytes > MAX_MODEL_BYTES {
            continue;
        }
        let model_path = dir.join(format!("{}.{}", meta.sha256, meta.format));
        if std::fs::metadata(&model_path).is_ok_and(|file| file.is_file() && file.len() == meta.bytes) {
            return Some(meta);
        }
    }
    None
}

async fn find_model(query: &str) -> Result<Option<ModelMeta>, String> {
    if let Some(meta) = cached_for_query(query) {
        return Ok(Some(meta));
    }
    let client = http_client(SEARCH_TIMEOUT)?;
    let candidates = search_candidates(query, &client).await;
    for candidate in eligible_ranked(query, candidates).into_iter().take(MAX_ATTEMPTS) {
        match download_and_cache(&client, &candidate, query).await {
            Ok(meta) => return Ok(Some(meta)),
            Err(error) => eprintln!("charlie models3d: {} {} failed: {error}", candidate.source, candidate.id),
        }
    }
    Ok(None)
}

#[cfg(windows)]
fn online() -> bool {
    use windows::Networking::Connectivity::{NetworkConnectivityLevel, NetworkInformation};
    NetworkInformation::GetInternetConnectionProfile()
        .ok()
        .and_then(|profile| profile.GetNetworkConnectivityLevel().ok())
        .is_some_and(|level| level == NetworkConnectivityLevel::InternetAccess)
}

#[cfg(not(windows))]
fn online() -> bool {
    true
}

fn valid_sha256(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

fn cached_model_path(hash: &str) -> Option<PathBuf> {
    let dir = cache_dir();
    ["glb", "gltf"].into_iter().map(|extension| dir.join(format!("{hash}.{extension}"))).find(|path| path.is_file())
}

fn clean_query(query: &str) -> String {
    query.trim().chars().filter(|c| !c.is_control()).take(MAX_QUERY_CHARS).collect()
}

/// Search free-licence 3D sources for `query`, download the best GLB/glTF within 30 MB and cache it with its SHA-256.
#[tauri::command]
pub async fn models3d_find(query: String) -> FindResult {
    let query = clean_query(&query);
    if query.is_empty() {
        return FindResult { status: "none", model: None };
    }
    if !online() {
        return FindResult { status: "offline", model: None };
    }
    match find_model(&query).await {
        Ok(Some(model)) => FindResult { status: "found", model: Some(model) },
        Ok(None) => FindResult { status: "none", model: None },
        Err(error) => {
            eprintln!("charlie models3d: {error}");
            FindResult { status: "none", model: None }
        }
    }
}

/// Verified cached model bytes for the overlay's GLTFLoader (re-hashed before serving).
#[tauri::command]
pub fn models3d_file(sha256: String) -> Result<tauri::ipc::Response, String> {
    if !valid_sha256(&sha256) {
        return Err("Invalid model hash.".to_string());
    }
    let path = cached_model_path(&sha256).ok_or_else(|| "Model is not cached.".to_string())?;
    let bytes = std::fs::read(&path).map_err(|error| format!("Could not read model: {error}"))?;
    if bytes.len() as u64 > MAX_MODEL_BYTES {
        return Err("Model is larger than 30 MB.".to_string());
    }
    if sha256_hex(&bytes) != sha256 {
        return Err("Cached model failed its SHA-256 check.".to_string());
    }
    Ok(tauri::ipc::Response::new(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn candidate(source: &'static str, id: &str, name: &str, url: &str, size: u64, license: &str) -> ModelCandidate {
        let format = model_format(url).unwrap_or("glb");
        ModelCandidate {
            source,
            id: id.to_string(),
            name: name.to_string(),
            url: url.to_string(),
            format,
            size,
            license: license.to_string(),
            credit: "Someone".to_string(),
            page_url: String::new(),
            requires_login: false,
        }
    }

    #[test]
    fn source_licences_accept_only_free_models() {
        assert!(license_allowed("polyhaven", "CC0-1.0"));
        assert!(!license_allowed("polyhaven", "All Rights Reserved"));
        assert!(license_allowed("nasa", "Public Domain (NASA)"));
        assert!(license_allowed("nasa", "CC-BY-4.0"));
        assert!(!license_allowed("nasa", "All Rights Reserved"));
        assert!(license_allowed("smithsonian", "CC0"));
        assert!(license_allowed("sketchfab", "CC-BY-4.0"));
        assert!(license_allowed("sketchfab", "CC BY-NC-SA 4.0"));
        assert!(!license_allowed("sketchfab", "Standard"));
        assert!(!license_allowed("sketchfab", "All Rights Reserved"));
    }

    #[test]
    fn size_cap_https_format_and_sketchfab_login_filter() {
        let within = candidate("polyhaven", "gear", "Gear", "https://dl.polyhaven.org/gear.glb", MAX_MODEL_BYTES, "CC0-1.0");
        assert!(candidate_allowed(&within));
        let too_big = candidate("polyhaven", "gear", "Gear", "https://dl.polyhaven.org/gear.glb", MAX_MODEL_BYTES + 1, "CC0-1.0");
        assert!(!candidate_allowed(&too_big));
        let plain_http = candidate("nasa", "rocket", "Rocket", "http://raw.githubusercontent.com/nasa/rocket.glb", 1024, "Public Domain (NASA)");
        assert!(!candidate_allowed(&plain_http));
        let wrong_format = candidate("nasa", "rocket", "Rocket", "https://raw.githubusercontent.com/nasa/rocket.fbx", 1024, "Public Domain (NASA)");
        assert!(!candidate_allowed(&wrong_format));
        let wrong_host = candidate("nasa", "rocket", "Rocket", "https://example.com/rocket.glb", 1024, "Public Domain (NASA)");
        assert!(!candidate_allowed(&wrong_host));
        let gltf = candidate("smithsonian", "lunar", "Lunar Module", "https://3d-api.si.edu/files/lunar.gltf", 2048, "CC0-1.0");
        assert!(candidate_allowed(&gltf));

        let sketchfab_cc_login = candidate("sketchfab", "s1", "Gear", "https://sketchfab.com/gear.glb", 1024, "CC-BY-4.0");
        let mut login_required = sketchfab_cc_login.clone();
        login_required.requires_login = true;
        assert!(!candidate_allowed(&login_required));
        let direct_cc = candidate("sketchfab", "s2", "Gear", "https://media.sketchfab.com/gear.glb", 1024, "CC-BY-4.0");
        assert!(candidate_allowed(&direct_cc));
        let direct_non_cc = candidate("sketchfab", "s3", "Gear", "https://media.sketchfab.com/gear.glb", 1024, "All Rights Reserved");
        assert!(!candidate_allowed(&direct_non_cc));
    }

    #[test]
    fn selection_prefers_best_name_match_and_skips_ineligible_models() {
        let exact = candidate("nasa", "rocket", "Rocket", "https://raw.githubusercontent.com/nasa/rocket.glb", 5_000_000, "Public Domain (NASA)");
        let partial = candidate("polyhaven", "rocket2", "Red Rocket", "https://dl.polyhaven.org/rocket.glb", 2_000_000, "CC0-1.0");
        let login_only = candidate("sketchfab", "s1", "Rocket", "https://media.sketchfab.com/rocket.glb", 1_000_000, "CC-BY-4.0");
        let mut login_only = login_only;
        login_only.requires_login = true;
        let too_big = candidate("polyhaven", "huge", "Rocket", "https://dl.polyhaven.org/huge.glb", MAX_MODEL_BYTES + 1, "CC0-1.0");
        let selected = eligible_ranked("rocket", vec![partial.clone(), too_big, login_only, exact.clone()]).into_iter().next().expect("selected");
        assert_eq!(selected, exact);

        let gear = candidate("polyhaven", "gear", "Gear", "https://dl.polyhaven.org/gear.glb", 3_000_000, "CC0-1.0");
        let lamp = candidate("nasa", "lamp", "Desk Lamp", "https://raw.githubusercontent.com/nasa/lamp.glb", 2_000_000, "Public Domain (NASA)");
        assert_eq!(eligible_ranked("gear", vec![lamp, gear.clone()]).into_iter().next(), Some(gear));
        assert!(eligible_ranked("submarine", vec![partial]).is_empty());
    }

    #[test]
    fn polyhaven_files_json_extracts_model_urls_and_sizes() {
        let files = json!({
            "gltf": {
                "1k": {
                    "gltf": {
                        "url": "https://dl.polyhaven.org/file/ph-assets/Models/gltf/1k/gear/gear_1k.glb",
                        "size": 123456
                    }
                }
            }
        });
        let parsed = polyhaven_parse_files("gear", "Gear", "Poly Haven", &files);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].name, "Gear");
        assert_eq!(parsed[0].format, "glb");
        assert_eq!(parsed[0].size, 123456);
        assert!(candidate_allowed(&parsed[0]));
    }

    #[test]
    fn nasa_tree_filters_gltf_and_size_cap() {
        let tree = json!({
            "tree": [
                { "path": "3D Models/Rocket/rocket.glb", "type": "blob", "size": 2048 },
                { "path": "3D Models/Huge/huge.glb", "type": "blob", "size": MAX_MODEL_BYTES + 1 },
                { "path": "3D Models/Notes/readme.pdf", "type": "blob", "size": 100 },
                { "path": "3D Models/Engine/engine.gltf", "type": "blob", "size": 4096 }
            ]
        });
        let parsed = nasa_parse_tree(&tree);
        assert_eq!(parsed.len(), 2);
        assert!(parsed.iter().any(|item| item.url.contains("rocket.glb") && item.name == "rocket"));
        assert!(parsed.iter().any(|item| item.url.contains("engine.gltf")));
        assert!(parsed.iter().all(candidate_allowed));
    }

    #[test]
    fn smithsonian_and_sketchfab_parsers_mark_licences_and_login() {
        let smithsonian = json!({
            "rows": [{
                "content": { "id": "3d_package:1", "title": "Apollo Capsule" },
                "file": { "url": "https://3d-api.si.edu/files/apollo.glb", "size": 9_000 }
            }]
        });
        let parsed = smithsonian_parse(&smithsonian);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].name, "Apollo Capsule");
        assert!(candidate_allowed(&parsed[0]));

        let sketchfab = json!({
            "results": [
                { "uid": "a1", "name": "Gear", "license": { "slug": "cc-by-4.0" }, "isDownloadable": true, "user": { "displayName": "Maker" } },
                { "uid": "a2", "name": "Gear Locked", "license": { "slug": "standard" }, "isDownloadable": true, "user": { "displayName": "Maker" } },
                { "uid": "a3", "name": "Gear Direct", "license": { "slug": "cc0" }, "isDownloadable": true, "download_url": "https://media.sketchfab.com/gear.glb", "user": { "displayName": "Maker" } }
            ]
        });
        let parsed = sketchfab_parse(&sketchfab);
        assert_eq!(parsed.len(), 3);
        assert!(parsed[0].requires_login);
        assert!(!candidate_allowed(&parsed[0]));
        assert!(!candidate_allowed(&parsed[1]));
        assert!(candidate_allowed(&parsed[2]));
    }

    fn glb(json: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"glTF");
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&((12 + 8 + json.len()) as u32).to_le_bytes());
        out.extend_from_slice(&(json.len() as u32).to_le_bytes());
        out.extend_from_slice(&0x4E4F534Au32.to_le_bytes());
        out.extend_from_slice(json);
        out
    }

    #[test]
    fn model_bytes_are_validated_as_untrusted_gltf_and_reject_external_uris() {
        let embedded = br#"{"asset":{"version":"2.0"},"meshes":[{}],"buffers":[{"uri":"data:application/octet-stream;base64,AA=="}]}"#;
        assert!(validate_model_bytes(&glb(embedded), "glb").is_ok());
        assert!(validate_model_bytes(embedded, "gltf").is_ok());

        let external = br#"{"asset":{"version":"2.0"},"meshes":[{}],"buffers":[{"uri":"https://example.com/buffer.bin"}]}"#;
        assert!(validate_model_bytes(&glb(external), "glb").is_err());
        assert!(validate_model_bytes(external, "gltf").is_err());

        let svg = br#"{"asset":{"version":"2.0"},"meshes":[{}],"images":[{"uri":"data:image/svg+xml;base64,PHN2Zz4="}]}"#;
        assert!(validate_model_bytes(svg, "gltf").is_err());

        let no_mesh = br#"{"asset":{"version":"2.0"}}"#;
        assert!(validate_model_bytes(no_mesh, "gltf").is_err());
        let mut bad = glb(embedded);
        bad[0] = b'X';
        assert!(validate_model_bytes(&bad, "glb").is_err());
        assert!(validate_model_bytes(&[], "glb").is_err());
        assert!(validate_model_bytes(embedded, "obj").is_err());
    }

    #[test]
    fn sha256_is_recorded_in_metadata_and_file_record_is_stable() {
        let payload = glb(br#"{"asset":{"version":"2.0"},"meshes":[{}]}"#);
        let hash = sha256_hex(&payload);
        assert_eq!(hash.len(), 64);
        assert!(valid_sha256(&hash));
        assert!(!valid_sha256(&hash.to_ascii_uppercase()));
        assert!(!valid_sha256("../escape"));
        let record = CacheRecord {
            meta: ModelMeta {
                sha256: hash.clone(),
                name: "Gear".into(),
                source: "polyhaven".into(),
                license: "CC0-1.0".into(),
                license_url: license_url("CC0-1.0"),
                credit: "Poly Haven".into(),
                page_url: String::new(),
                format: "glb".into(),
                bytes: payload.len() as u64,
                url: "https://dl.polyhaven.org/gear.glb".into(),
            },
            query: "gear".into(),
            cached_at_ms: 1,
        };
        let encoded = serde_json::to_value(&record).unwrap();
        assert_eq!(encoded["meta"]["sha256"], json!(hash));
        assert_eq!(encoded["meta"]["license"], json!("CC0-1.0"));
    }

    #[test]
    fn source_license_and_host_filters_reject_lookalikes_and_unknowns() {
        assert!(license_allowed("polyhaven", " CC0_1.0 "));
        assert!(license_allowed("polyhaven", "Public Domain (PDM)"));
        assert!(!license_allowed("polyhaven", "CC-BY-4.0"));
        assert!(license_allowed("nasa", "PDM 1.0"));
        assert!(license_allowed("nasa", "public_domain"));
        assert!(license_allowed("nasa", "CC_BY_4.0"));
        assert!(!license_allowed("nasa", ""));
        assert!(license_allowed("sketchfab", "cc0"));
        assert!(license_allowed("sketchfab", "CC-BY-NC-4.0"));
        assert!(license_allowed("sketchfab", "CC-BY-SA-4.0"));
        assert!(!license_allowed("sketchfab", "All Rights Reserved"));
        assert!(!license_allowed("unknown", "CC0-1.0"));
        assert!(!license_allowed("", "CC0-1.0"));

        let base = candidate("polyhaven", "gear", "Gear", "https://dl.polyhaven.org/gear.glb", 1024, "CC0-1.0");
        let mut upper = base.clone();
        upper.url = "HTTPS://DL.POLYHAVEN.ORG/Gear.GLB".into();
        assert!(candidate_allowed(&upper), "scheme, host and extension are case-insensitive");
        let mut subdomain = base.clone();
        subdomain.url = "https://eu.cdn.polyhaven.com/gear.glb".into();
        assert!(candidate_allowed(&subdomain));
        for bad_url in [
            "https://evil-polyhaven.com/gear.glb",
            "https://dl.polyhaven.org.evil.test/gear.glb",
            "https://user@dl.polyhaven.org/gear.glb",
            "http://dl.polyhaven.org/gear.glb",
            "https://dl.polyhaven.org/gear.glb.exe",
            "not a url",
            "",
        ] {
            let mut bad = base.clone();
            bad.url = bad_url.into();
            assert!(!candidate_allowed(&bad), "{bad_url}");
        }
        let mut mismatch = base.clone();
        mismatch.format = "gltf";
        assert!(!candidate_allowed(&mismatch));
        let mut unknown_source = base.clone();
        unknown_source.source = "moddb";
        assert!(!candidate_allowed(&unknown_source));
        let mut zero = base.clone();
        zero.size = 0;
        assert!(candidate_allowed(&zero));
        let mut max = base.clone();
        max.size = MAX_MODEL_BYTES;
        assert!(candidate_allowed(&max));
        let mut fixed = base.clone();
        fixed.id = "gear-fixed".into();
        let mut alias = base.clone();
        alias.id = "gear-alias".into();
        let mut smith = candidate("smithsonian", "gear", "Gear", "https://3d-api.si.edu/files/gear.glb", 1024, "CC0-1.0");
        smith.id = "smith".into();
        let ranked = eligible_ranked("gear", vec![zero, fixed.clone(), alias.clone(), smith.clone()]);
        assert_eq!(ranked.len(), 4);
        assert_eq!(ranked[0].id, "gear-alias", "alphabetical id breaks ties");
        assert_eq!(ranked[1].id, "gear-fixed");
        assert_eq!(ranked[2].size, 0, "unknown zero size is ranked last within its source");
        assert_eq!(ranked[3].id, "smith", "source preference ranks Poly Haven before Smithsonian");
    }

    #[test]
    fn gltf_bytes_fail_closed_on_every_header_and_uri_edge() {
        let embedded = br#"{"asset":{"version":"2.0"},"meshes":[{}]}"#;
        assert!(validate_model_bytes(embedded, "gltf").is_ok());
        let valid = glb(embedded);
        assert!(validate_model_bytes(&valid, "glb").is_ok());
        for cut in 0..20 {
            assert!(validate_model_bytes(&valid[..cut], "glb").is_err(), "truncated at {cut}");
        }
        let mut bad_version = valid.clone();
        bad_version[4..8].copy_from_slice(&1u32.to_le_bytes());
        assert!(validate_model_bytes(&bad_version, "glb").is_err());
        let mut bad_length = valid.clone();
        bad_length[8..12].copy_from_slice(&999u32.to_le_bytes());
        assert!(validate_model_bytes(&bad_length, "glb").is_err());
        let mut bad_chunk = valid.clone();
        bad_chunk[16..20].copy_from_slice(&0x12345678u32.to_le_bytes());
        assert!(validate_model_bytes(&bad_chunk, "glb").is_err());
        let mut huge_chunk = valid.clone();
        huge_chunk[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(validate_model_bytes(&huge_chunk, "glb").is_err());
        assert!(validate_model_bytes(b"\xff\xfe", "gltf").is_err());
        for bad_doc in [
            r#"{"asset":{"version":"1.0"},"meshes":[{}]}"#,
            r#"{"asset":{"version":"2.0"},"meshes":[]}"#,
            r#"{"asset":{"version":"2.0"}}"#,
            r#"{bad json"#,
            r#"[]"#,
            r#"{"asset":{"version":"2.0"},"meshes":[{}],"buffers":[{"uri":"buffer.bin"}]}"#,
            r#"{"asset":{"version":"2.0"},"meshes":[{}],"images":[{"uri":"DATA:IMAGE/SVG+XML;base64,PHN2Zz4="}]}"#,
            r#"{"asset":{"version":"2.0"},"meshes":[{}],"extras":[{"uri":"javascript:alert(1)"}]}"#,
        ] {
            assert!(validate_model_bytes(bad_doc.as_bytes(), "gltf").is_err(), "{bad_doc}");
        }
        let ok_uri = br#"{"asset":{"version":"2.0"},"meshes":[{}],"buffers":[{"uri":""},{"uri":"data:application/octet-stream;base64,AA=="},{"uri":5}]}"#;
        assert!(validate_model_bytes(ok_uri, "gltf").is_ok());
        let big = vec![0u8; (MAX_MODEL_BYTES as usize) + 1];
        assert_eq!(validate_model_bytes(&big, "gltf").unwrap_err(), "Model is larger than 30 MB.");
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn queries_are_trimmed_control_stripped_and_capped() {
        assert_eq!(clean_query("  Saturn V  "), "Saturn V");
        assert_eq!(clean_query("a\0b\nc\u{7}"), "abc");
        assert_eq!(clean_query("   "), "");
        assert_eq!(clean_query(&"é".repeat(100)).chars().count(), 80);
        assert_eq!(clean_query("café"), "café");
    }
}
