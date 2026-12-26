//! Log viewer API compatible with the backoffice React UI (`opcodesio/log-viewer`).
//!
//! Endpoints (registered under `/log-viewer/api`):
//! - `GET /files`
//! - `GET /logs`
//! - `POST /files/{identifier}/clear-cache`
//! - `DELETE /files/{identifier}`
//! - `GET /files/{identifier}/download`
//!
//! Authentication matches PHP's `LogViewerTokenAuth`: accepts either an
//! `Authorization: Bearer <token>` header or the `log_viewer_token` cookie,
//! and requires an admin user.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Instant, UNIX_EPOCH};

use laravel::http::{File, Json, Request, Response, StatusCode};
use laravel::prelude::*;
use serde::Serialize;

use crate::models::User;
use crate::services::system::token_service::TokenService;
use crate::support::FormatHelper;

const MAX_READ_BYTES: u64 = 8 * 1024 * 1024;
const ALL_LEVELS: [&str; 8] = [
    "EMERGENCY",
    "ALERT",
    "CRITICAL",
    "ERROR",
    "WARNING",
    "NOTICE",
    "INFO",
    "DEBUG",
];

#[derive(Debug, Clone, Serialize)]
pub struct LogFileType {
    pub value: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct LogFileInfo {
    pub identifier: String,
    pub name: String,
    pub path: String,
    pub size: u64,
    pub size_in_mb: f64,
    pub size_formatted: String,
    pub download_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub earliest_timestamp: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest_timestamp: Option<u64>,
    pub can_download: bool,
    pub can_delete: bool,
    pub r#type: LogFileType,
}

#[derive(Debug, Clone, Serialize)]
pub struct LogEntryExtra {
    pub log_size: u64,
    pub log_size_formatted: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LogEntry {
    pub index: usize,
    pub file_identifier: String,
    pub level: String,
    pub level_name: String,
    pub level_class: String,
    pub datetime: String,
    pub time: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<serde_json::Value>,
    pub extra: LogEntryExtra,
    pub full_text: String,
}

#[derive(Debug, Clone, Serialize)]
struct LogLevelCount {
    level: String,
    level_name: String,
    level_class: String,
    count: usize,
    selected: bool,
}

#[derive(Debug, Clone, Serialize)]
struct LogPagination {
    current_page: usize,
    last_page: usize,
    per_page: usize,
    total: usize,
    from: usize,
    to: usize,
    first_page_url: String,
    last_page_url: String,
    next_page_url: Option<String>,
    prev_page_url: Option<String>,
}

/// `GET /log-viewer/api/files`
pub async fn files(request: Request) -> Response {
    let (_user, sync_cookie) = match require_admin(&request).await {
        Ok(auth) => auth,
        Err(response) => return response,
    };

    let response = match list_log_files().await {
        Ok(list) => Json(list).into_response(),
        Err(error) => {
            tracing::error!(%error, "Failed to list log files");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "message": error })),
            )
                .into_response()
        }
    };

    with_optional_cookie(response, sync_cookie)
}

/// `GET /log-viewer/api/logs`
pub async fn logs(request: Request) -> Response {
    let started = Instant::now();
    let (_user, sync_cookie) = match require_admin(&request).await {
        Ok(auth) => auth,
        Err(response) => return response,
    };

    let params = parse_log_query(&request);
    let available = match list_log_files().await {
        Ok(list) => list,
        Err(error) => {
            tracing::error!(%error, "Failed to list log files for log query");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "message": error })),
            )
                .into_response();
        }
    };

    let selected_file = match params.file.as_deref().filter(|value| !value.is_empty()) {
        Some(identifier) => {
            if !is_safe_log_identifier(identifier) {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(serde_json::json!({ "message": "Invalid log file identifier." })),
                )
                    .into_response();
            }
            match available.into_iter().find(|file| file.identifier == identifier) {
                Some(file) => file,
                None => {
                    return (
                        StatusCode::NOT_FOUND,
                        Json(serde_json::json!({ "message": "Log file not found." })),
                    )
                        .into_response();
                }
            }
        }
        None => match available.into_iter().next() {
            Some(file) => file,
            None => {
                return with_optional_cookie(
                    Json(serde_json::json!({
                        "levelCounts": [],
                        "logs": [],
                        "pagination": {
                            "current_page": 1,
                            "last_page": 1,
                            "per_page": params.per_page,
                            "total": 0,
                            "from": 0,
                            "to": 0,
                        },
                        "percentScanned": 100,
                        "performance": {
                            "memoryUsage": "-",
                            "requestTime": format!("{} ms", started.elapsed().as_millis()),
                            "version": env!("CARGO_PKG_VERSION"),
                        },
                    }))
                    .into_response(),
                    sync_cookie,
                );
            }
        },
    };

    let path = match resolve_safe_log_path(&selected_file.identifier).await {
        Ok(path) => path,
        Err((status, msg)) => return (status, Json(serde_json::json!({ "message": msg }))).into_response(),
    };

    let (contents, percent_scanned) = match read_log_tail(&path, selected_file.size).await {
        Ok(data) => data,
        Err(error) => {
            tracing::error!(%error, file = %selected_file.identifier, "Failed to read log file");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "message": error })),
            )
                .into_response();
        }
    };

    let mut entries = parse_log_entries(
        &contents,
        &selected_file.identifier,
        selected_file.size,
        &selected_file.size_formatted,
    );

    let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    for entry in &entries {
        if let Some(canonical) = ALL_LEVELS.iter().copied().find(|lvl| *lvl == entry.level) {
            *counts.entry(canonical).or_insert(0) += 1;
        }
    }

    let level_counts: Vec<LogLevelCount> = ALL_LEVELS
        .iter()
        .filter_map(|&level| {
            let count = *counts.get(level)?;
            Some(LogLevelCount {
                level: level.to_owned(),
                level_name: level_label(level).to_owned(),
                level_class: level_class(level).to_owned(),
                count,
                selected: !params.exclude_levels.contains(level),
            })
        })
        .collect();

    if !params.exclude_levels.is_empty() {
        entries.retain(|entry| !params.exclude_levels.contains(entry.level.as_str()));
    }

    if let Some(query) = params.query.as_deref() {
        let needle = query.to_ascii_lowercase();
        entries.retain(|entry| {
            entry.message.to_ascii_lowercase().contains(&needle)
                || entry.full_text.to_ascii_lowercase().contains(&needle)
                || entry.level.to_ascii_lowercase().contains(&needle)
                || entry
                    .context
                    .as_ref()
                    .is_some_and(|ctx| ctx.to_string().to_ascii_lowercase().contains(&needle))
        });
    }

    if params.direction == "desc" {
        entries.reverse();
    }

    let total = entries.len();
    let per_page = params.per_page;
    let last_page = total.div_ceil(per_page).max(1);
    let current_page = params.page.clamp(1, last_page);
    let start = (current_page - 1) * per_page;
    let end = (start + per_page).min(total);
    let page_logs = if start < total {
        entries[start..end].to_vec()
    } else {
        Vec::new()
    };

    let from = if total == 0 { 0 } else { start + 1 };
    let to = if total == 0 { 0 } else { end };

    let page_url = |p: usize| format!("/log-viewer/api/logs?file={}&page={p}&per_page={per_page}", selected_file.identifier);
    let pagination = LogPagination {
        current_page,
        last_page,
        per_page,
        total,
        from,
        to,
        first_page_url: page_url(1),
        last_page_url: page_url(last_page),
        next_page_url: (current_page < last_page).then(|| page_url(current_page + 1)),
        prev_page_url: (current_page > 1).then(|| page_url(current_page - 1)),
    };

    with_optional_cookie(
        Json(serde_json::json!({
            "file": selected_file,
            "levelCounts": level_counts,
            "logs": page_logs,
            "pagination": pagination,
            "percentScanned": percent_scanned,
            "performance": {
                "memoryUsage": "-",
                "requestTime": format!("{} ms", started.elapsed().as_millis()),
                "version": env!("CARGO_PKG_VERSION"),
            },
        }))
        .into_response(),
        sync_cookie,
    )
}

/// `POST /log-viewer/api/files/{identifier}/clear-cache`
pub async fn clear_cache(Params(identifier): Params<String>, request: Request) -> Response {
    if let Err(response) = require_admin(&request).await {
        return response;
    }

    if let Err((status, msg)) = resolve_safe_log_path(&identifier).await {
        return (status, Json(serde_json::json!({ "message": msg }))).into_response();
    }

    Json(serde_json::json!({ "message": "Cache cleared." })).into_response()
}

/// `DELETE /log-viewer/api/files/{identifier}`
pub async fn delete_file(Params(identifier): Params<String>, request: Request) -> Response {
    if let Err(response) = require_admin(&request).await {
        return response;
    }

    let path = match resolve_safe_log_path(&identifier).await {
        Ok(path) => path,
        Err((status, msg)) => return (status, Json(serde_json::json!({ "message": msg }))).into_response(),
    };

    if let Err(error) = tokio::fs::remove_file(&path).await {
        tracing::error!(%error, file = %identifier, "Failed to delete log file");
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "message": error.to_string() })),
        )
            .into_response();
    }

    Json(serde_json::json!({ "message": "Log file deleted." })).into_response()
}

/// `GET /log-viewer/api/files/{identifier}/download`
pub async fn download_file(Params(identifier): Params<String>, request: Request) -> Response {
    if let Err(response) = require_admin(&request).await {
        return response;
    }

    let path = match resolve_safe_log_path(&identifier).await {
        Ok(path) => path,
        Err((status, msg)) => return (status, Json(serde_json::json!({ "message": msg }))).into_response(),
    };

    File::download(path).name(identifier).into_response()
}

async fn require_admin(request: &Request) -> Result<(User, Option<laravel::cookie::Cookie>), Response> {
    let bearer = request.bearer_token().map(str::to_owned);
    let cookie_token = request.cookie("log_viewer_token");
    let token = bearer.clone().or_else(|| cookie_token.clone());

    let Some(plain) = token.filter(|value| !value.is_empty()) else {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "message": "Unauthorized." })),
        )
            .into_response());
    };

    let access_token = TokenService::find_valid(&plain)
        .await
        .ok()
        .flatten()
        .ok_or_else(|| {
            (
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({ "message": "Unauthorized." })),
            )
                .into_response()
        })?;

    let user = User::find(access_token.tokenable_id)
        .await
        .ok()
        .flatten()
        .ok_or_else(|| {
            (
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({ "message": "Unauthorized." })),
            )
                .into_response()
        })?;

    let _ = TokenService::touch(&access_token).await;

    if !user.is_admin() {
        return Err((
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "message": "Admin access required." })),
        )
            .into_response());
    }

    // Keep the unencrypted `log_viewer_token` cookie in sync when an admin
    // authenticates via Bearer token (e.g. after PHP -> Rust cutover), so
    // `window.open(.../download)` works without sending an Authorization header.
    let sync_cookie = if bearer.as_deref() == Some(plain.as_str())
        && cookie_token.as_deref() != Some(plain.as_str())
    {
        let mut cookie = laravel::cookie::Cookie::new("log_viewer_token", plain)
            .path("/")
            .http_only(true)
            .same_site(laravel::cookie::SameSite::Lax)
            .secure(request.is_secure());
        if let Some(expires_at) = access_token.expires_at {
            cookie = cookie.expires(expires_at);
        }
        Some(cookie)
    } else {
        None
    };

    Ok((user, sync_cookie))
}

fn with_optional_cookie(response: Response, cookie: Option<laravel::cookie::Cookie>) -> Response {
    match cookie {
        Some(cookie) => response.with_cookie(cookie),
        None => response,
    }
}

fn logs_dir() -> PathBuf {
    laravel::config().app.storage_path("logs")
}

/// Only allow simple `.log` basenames without separators or traversal tokens.
#[must_use]
pub fn is_safe_log_identifier(identifier: &str) -> bool {
    !identifier.is_empty()
        && identifier.ends_with(".log")
        && !identifier.contains('/')
        && !identifier.contains('\\')
        && !identifier.contains("..")
        && !identifier.contains('\0')
}

async fn resolve_safe_log_path(identifier: &str) -> Result<PathBuf, (StatusCode, &'static str)> {
    if !is_safe_log_identifier(identifier) {
        return Err((StatusCode::BAD_REQUEST, "Invalid log file identifier."));
    }

    let dir = logs_dir();
    let canonical_dir = tokio::fs::canonicalize(&dir)
        .await
        .map_err(|_| (StatusCode::NOT_FOUND, "Log file not found."))?;
    let candidate = dir.join(identifier);
    let canonical_file = tokio::fs::canonicalize(&candidate)
        .await
        .map_err(|_| (StatusCode::NOT_FOUND, "Log file not found."))?;

    if !canonical_file.starts_with(&canonical_dir) || !canonical_file.is_file() {
        return Err((StatusCode::NOT_FOUND, "Log file not found."));
    }

    Ok(canonical_file)
}

async fn list_log_files() -> Result<Vec<LogFileInfo>, String> {
    let dir = logs_dir();
    let mut entries = match tokio::fs::read_dir(&dir).await {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.to_string()),
    };

    let mut files = Vec::new();
    while let Some(entry) = entries.next_entry().await.map_err(|error| error.to_string())? {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !is_safe_log_identifier(&name) {
            continue;
        }
        let Ok(metadata) = entry.metadata().await else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }

        let size = metadata.len();
        let latest_timestamp = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|duration| duration.as_secs());
        let earliest_timestamp = metadata
            .created()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|duration| duration.as_secs())
            .or(latest_timestamp);

        files.push(LogFileInfo {
            identifier: name.clone(),
            path: entry.path().to_string_lossy().into_owned(),
            size,
            size_in_mb: ((size as f64 / (1024.0 * 1024.0)) * 100.0).round() / 100.0,
            size_formatted: format_size(size),
            download_url: format!("/log-viewer/api/files/{name}/download"),
            earliest_timestamp,
            latest_timestamp,
            can_download: true,
            can_delete: true,
            r#type: LogFileType {
                value: String::from("laravel"),
                name: String::from("Laravel"),
            },
            name,
        });
    }

    files.sort_by(|a, b| {
        b.latest_timestamp
            .cmp(&a.latest_timestamp)
            .then_with(|| b.name.cmp(&a.name))
    });

    Ok(files)
}

async fn read_log_tail(path: &Path, total_size: u64) -> Result<(String, u8), String> {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};

    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|error| error.to_string())?;

    if total_size <= MAX_READ_BYTES {
        let mut bytes = Vec::with_capacity(total_size as usize);
        file.read_to_end(&mut bytes)
            .await
            .map_err(|error| error.to_string())?;
        return Ok((String::from_utf8_lossy(&bytes).into_owned(), 100));
    }

    let offset = total_size - MAX_READ_BYTES;
    file.seek(std::io::SeekFrom::Start(offset))
        .await
        .map_err(|error| error.to_string())?;
    let mut bytes = Vec::with_capacity(MAX_READ_BYTES as usize);
    file.read_to_end(&mut bytes)
        .await
        .map_err(|error| error.to_string())?;

    // Align to the next full line so we don't parse a truncated first record.
    let slice = match bytes.iter().position(|&b| b == b'\n') {
        Some(pos) => &bytes[pos + 1..],
        None => &bytes[..],
    };
    let percent = ((MAX_READ_BYTES as f64 / total_size as f64) * 100.0)
        .round()
        .clamp(1.0, 99.0) as u8;
    Ok((String::from_utf8_lossy(slice).into_owned(), percent))
}

struct LogQuery {
    file: Option<String>,
    query: Option<String>,
    exclude_levels: HashSet<String>,
    page: usize,
    per_page: usize,
    direction: String,
}

fn parse_log_query(request: &Request) -> LogQuery {
    let mut file = None;
    let mut query = None;
    let mut exclude_levels = HashSet::new();
    let mut page = 1_usize;
    let mut per_page = 25_usize;
    let mut direction = String::from("desc");

    if let Some(raw_query) = request.uri().query() {
        for (key, value) in url::form_urlencoded::parse(raw_query.as_bytes()) {
            match key.as_ref() {
                "file" => {
                    if !value.is_empty() {
                        file = Some(value.into_owned());
                    }
                }
                "query" => {
                    let trimmed = value.trim();
                    if !trimmed.is_empty() {
                        query = Some(trimmed.to_owned());
                    }
                }
                "exclude_levels[]" | "exclude_levels" => {
                    for part in value.split(',') {
                        let lvl = normalize_level(part);
                        if !lvl.is_empty() {
                            exclude_levels.insert(lvl.to_owned());
                        }
                    }
                }
                "page" => {
                    if let Ok(parsed) = value.parse::<usize>() {
                        page = parsed.max(1);
                    }
                }
                "per_page" => {
                    if let Ok(parsed) = value.parse::<usize>() {
                        per_page = parsed.clamp(1, 200);
                    }
                }
                "direction" => {
                    if value.eq_ignore_ascii_case("asc") {
                        direction = String::from("asc");
                    } else if value.eq_ignore_ascii_case("desc") {
                        direction = String::from("desc");
                    }
                }
                _ => {}
            }
        }
    }

    LogQuery {
        file,
        query,
        exclude_levels,
        page,
        per_page,
        direction,
    }
}

/// Format byte sizes in a human-readable string matching `opcodesio/log-viewer`.
#[must_use]
pub fn format_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;

    let size = bytes as f64;
    if size >= GB {
        format!("{:.2} GB", size / GB)
    } else if size >= MB {
        format!("{:.2} MB", size / MB)
    } else if size >= KB {
        format!("{:.2} KB", size / KB)
    } else {
        format!("{bytes} B")
    }
}

/// Parse `laravel-rust` JSON lines, `tracing` text lines, and Laravel PHP
/// Monolog lines into structured entries for the backoffice UI.
#[must_use]
pub fn parse_log_entries(
    contents: &str,
    file_identifier: &str,
    file_size: u64,
    size_formatted: &str,
) -> Vec<LogEntry> {
    let mut entries: Vec<LogEntry> = Vec::new();

    for raw_line in contents.lines() {
        let cleaned = strip_ansi(raw_line);
        let trimmed = cleaned.trim();
        if trimmed.is_empty() {
            continue;
        }

        let parsed = parse_json_line(trimmed)
            .or_else(|| parse_monolog_line(trimmed))
            .or_else(|| parse_tracing_text_line(trimmed));

        if let Some((raw_datetime, level, env, message, context)) = parsed {
            let index = entries.len();
            let (datetime, time) = format_log_datetime(&raw_datetime, &FormatHelper::app_timezone());
            entries.push(LogEntry {
                index,
                file_identifier: file_identifier.to_owned(),
                level: level.to_owned(),
                level_name: level_label(level).to_owned(),
                level_class: level_class(level).to_owned(),
                datetime,
                time,
                message,
                context,
                extra: LogEntryExtra {
                    log_size: file_size,
                    log_size_formatted: size_formatted.to_owned(),
                    environment: env,
                },
                full_text: cleaned.clone(),
            });
        } else if let Some(last) = entries.last_mut() {
            last.full_text.push('\n');
            last.full_text.push_str(&cleaned);
        } else {
            let index = entries.len();
            entries.push(LogEntry {
                index,
                file_identifier: file_identifier.to_owned(),
                level: String::from("INFO"),
                level_name: String::from("Info"),
                level_class: String::from("info"),
                datetime: String::new(),
                time: String::new(),
                message: cleaned.clone(),
                context: None,
                extra: LogEntryExtra {
                    log_size: file_size,
                    log_size_formatted: size_formatted.to_owned(),
                    environment: None,
                },
                full_text: cleaned,
            });
        }
    }

    entries
}

type ParsedLine = (
    String,
    &'static str,
    Option<String>,
    String,
    Option<serde_json::Value>,
);

fn parse_json_line(line: &str) -> Option<ParsedLine> {
    if !line.starts_with('{') || !line.ends_with('}') {
        return None;
    }
    let value: serde_json::Value = serde_json::from_str(line).ok()?;
    let obj = value.as_object()?;
    let datetime = obj.get("time").and_then(serde_json::Value::as_str)?.to_owned();
    let raw_level = obj.get("level").and_then(serde_json::Value::as_str)?;
    let level = normalize_level(raw_level);
    let message = obj
        .get("message")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let mut ctx = serde_json::Map::new();
    for key in ["target", "fields", "context", "error", "request", "job", "command"] {
        if let Some(val) = obj.get(key) {
            ctx.insert(key.to_owned(), val.clone());
        }
    }
    let context = (!ctx.is_empty()).then_some(serde_json::Value::Object(ctx));
    Some((datetime, level, None, message, context))
}

fn parse_monolog_line(line: &str) -> Option<ParsedLine> {
    let rest = line.strip_prefix('[')?;
    let (datetime, after_bracket) = rest.split_once("] ")?;
    let (env_and_level, msg) = after_bracket.split_once(": ")?;
    let (env, raw_level) = env_and_level.rsplit_once('.')?;
    let level = normalize_level(raw_level);
    if !ALL_LEVELS.contains(&level) {
        return None;
    }
    Some((
        datetime.to_owned(),
        level,
        Some(env.to_owned()),
        msg.to_owned(),
        None,
    ))
}

fn parse_tracing_text_line(line: &str) -> Option<ParsedLine> {
    let (datetime, rest) = line.split_once(char::is_whitespace)?;
    if datetime.len() < 19 || !datetime.contains('T') || !datetime.as_bytes()[0].is_ascii_digit() {
        return None;
    }
    let trimmed = rest.trim_start();
    let (raw_level, message) = trimmed.split_once(char::is_whitespace)?;
    let level = normalize_level(raw_level);
    if !ALL_LEVELS.contains(&level) {
        return None;
    }
    Some((
        datetime.to_owned(),
        level,
        None,
        message.trim_start().to_owned(),
        None,
    ))
}

fn normalize_level(raw: &str) -> &'static str {
    match raw.trim().to_ascii_uppercase().as_str() {
        "EMERGENCY" | "EMERG" => "EMERGENCY",
        "ALERT" => "ALERT",
        "CRITICAL" | "CRIT" => "CRITICAL",
        "ERROR" | "ERR" => "ERROR",
        "WARNING" | "WARN" => "WARNING",
        "NOTICE" => "NOTICE",
        "INFO" => "INFO",
        "DEBUG" | "TRACE" => "DEBUG",
        _ => "",
    }
}

fn level_label(level: &str) -> &'static str {
    match level {
        "EMERGENCY" => "Emergency",
        "ALERT" => "Alert",
        "CRITICAL" => "Critical",
        "ERROR" => "Error",
        "WARNING" => "Warning",
        "NOTICE" => "Notice",
        "INFO" => "Info",
        _ => "Debug",
    }
}

fn level_class(level: &str) -> &'static str {
    match level {
        "EMERGENCY" | "ALERT" | "CRITICAL" | "ERROR" => "danger",
        "WARNING" => "warning",
        "NOTICE" | "INFO" => "info",
        _ => "default",
    }
}

/// Convert RFC 3339 timestamps (such as `laravel-rust`'s UTC `...Z` lines)
/// into `tz` (`YYYY-MM-DDTHH:MM:SS+HH:MM`), leaving already-local or non-RFC
/// strings untouched.
#[must_use]
pub fn format_log_datetime(raw: &str, tz: &jiff::tz::TimeZone) -> (String, String) {
    if let Ok(ts) = raw.trim().parse::<jiff::Timestamp>() {
        let formatted = FormatHelper::format_timestamp_in_tz(ts, tz);
        let time = extract_time(&formatted);
        return (formatted, time);
    }

    let owned = raw.to_owned();
    let time = extract_time(&owned);
    (owned, time)
}

fn extract_time(datetime: &str) -> String {
    datetime
        .split_once('T')
        .or_else(|| datetime.split_once(' '))
        .map(|(_, time)| time.chars().take(8).collect())
        .unwrap_or_default()
}

fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for next in chars.by_ref() {
                if ('@'..='~').contains(&next) {
                    break;
                }
            }
        } else {
            out.push(ch);
        }
    }
    out
}
