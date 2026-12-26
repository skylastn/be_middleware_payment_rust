//! Unified media storage for branding assets and payment method icons.
//!
//! Uses S3-compatible storage (including MinIO over HTTPS) when `MEDIA_DISK=s3`
//! or `FILESYSTEM_DISK=s3`; otherwise falls back to the local `public` disk
//! (`storage/app/public/`).

use std::path::PathBuf;

use laravel::config::filesystems::DiskConfig;

/// Pick the active media disk from `MEDIA_DISK` (falling back to `FILESYSTEM_DISK`).
#[must_use]
pub fn active_media_disk(media_disk_env: Option<&str>, filesystem_disk_env: &str) -> &'static str {
    if let Some(explicit) = media_disk_env.map(str::trim).filter(|v| !v.is_empty()) {
        if explicit.eq_ignore_ascii_case("s3") {
            return "s3";
        }
        return "public";
    }

    if filesystem_disk_env.trim().eq_ignore_ascii_case("s3") {
        "s3"
    } else {
        "public"
    }
}

/// Active media disk name for the running application (`"s3"` or `"public"`).
#[must_use]
pub fn current_disk() -> &'static str {
    let media_env = std::env::var("MEDIA_DISK").ok();
    let config = laravel::config();
    active_media_disk(media_env.as_deref(), config.filesystems.default.as_str())
}

#[must_use]
pub fn is_s3_active() -> bool {
    current_disk() == "s3"
}

/// Compute the public base URL of an S3-compatible / MinIO bucket (no trailing slash).
#[must_use]
pub fn s3_public_base_url(
    bucket: &str,
    region: &str,
    endpoint: Option<&str>,
    public_url: Option<&str>,
    path_style: bool,
) -> Option<String> {
    if let Some(explicit) = public_url.map(str::trim).filter(|v| !v.is_empty()) {
        return Some(explicit.trim_end_matches('/').to_owned());
    }

    let bucket = bucket.trim();
    if bucket.is_empty() {
        return None;
    }

    if let Some(ep) = endpoint.map(str::trim).filter(|v| !v.is_empty()) {
        let ep_clean = ep.trim_end_matches('/');
        if path_style {
            return Some(format!("{ep_clean}/{bucket}"));
        }
        if let Ok(mut parsed) = url::Url::parse(ep_clean)
            && let Some(host) = parsed.host_str().map(ToOwned::to_owned)
        {
            let _ = parsed.set_host(Some(&format!("{bucket}.{host}")));
            return Some(parsed.to_string().trim_end_matches('/').to_owned());
        }
        return Some(format!("{ep_clean}/{bucket}"));
    }

    let region = if region.trim().is_empty() {
        "us-east-1"
    } else {
        region.trim()
    };
    if path_style {
        Some(format!("https://s3.{region}.amazonaws.com/{bucket}"))
    } else {
        Some(format!("https://{bucket}.s3.{region}.amazonaws.com"))
    }
}

/// Extract a managed object key (e.g. `branding/favicon_xxx.png`) from a full S3/MinIO URL.
#[must_use]
pub fn extract_managed_s3_key(url: &str, base_url: &str, required_prefix: &str) -> Option<String> {
    let base = base_url.trim_end_matches('/');
    if base.is_empty() {
        return None;
    }
    let rest = url.strip_prefix(base)?.strip_prefix('/')?;
    if !rest.starts_with(required_prefix) || rest.contains("..") || rest.contains('\\') {
        return None;
    }
    Some(rest.to_owned())
}

/// Local `public` storage directory for a relative subdirectory.
#[must_use]
pub fn local_public_path(relative: &str) -> PathBuf {
    laravel::config()
        .app
        .storage_path(format!("app/public/{}", relative.trim_start_matches('/')))
}

/// Build the configured S3 public base URL from Laravel's `filesystems` config.
#[must_use]
pub fn configured_s3_base_url() -> Option<String> {
    let config = laravel::config();
    let disk = config.filesystems.disks.get("s3")?;
    let DiskConfig::S3(s3) = disk else {
        return None;
    };
    s3_public_base_url(
        &s3.bucket,
        &s3.region,
        s3.endpoint.as_deref(),
        s3.public_url.as_deref(),
        s3.path_style,
    )
}

/// Store bytes under `relative` (e.g. `branding/favicon_1.png` or `payment-methods/pm_1.png`).
///
/// Returns `(stored_url, stored_relative)`:
/// - On `s3`: `(https://minio.../bucket/<relative>, <relative>)`
/// - On `public`: `(/storage/<relative>, <relative>)`
pub async fn put_public_bytes(relative: &str, bytes: Vec<u8>) -> Result<(String, String), String> {
    let relative = relative.trim_start_matches('/').to_owned();

    if is_s3_active() {
        let base_url = configured_s3_base_url()
            .ok_or_else(|| String::from("S3/MinIO storage is selected but AWS_BUCKET is not configured."))?;
        let disk = laravel::storage::disk("s3")
            .map_err(|error| format!("Failed to initialize S3/MinIO disk: {error}"))?;
        disk.put(&relative, bytes)
            .await
            .map_err(|error| format!("Failed to upload file to S3/MinIO: {error}"))?;
        let public_url = format!("{}/{}", base_url.trim_end_matches('/'), relative);
        return Ok((public_url, relative));
    }

    let path = local_public_path(&relative);
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|error| format!("Failed to create storage directory: {error}"))?;
    }
    tokio::fs::write(&path, &bytes)
        .await
        .map_err(|error| format!("Failed to save uploaded file: {error}"))?;

    Ok((format!("/storage/{relative}"), relative))
}

/// Seconds a presigned media URL stays valid.
///
/// The Garage/MinIO bucket behind `AWS_ENDPOINT` disables anonymous access, so every
/// URL handed to a browser must be signed.
#[must_use]
pub fn signed_url_ttl() -> std::time::Duration {
    std::env::var("MEDIA_SIGNED_URL_TTL")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .filter(|seconds| *seconds > 0)
        .map_or_else(|| std::time::Duration::from_secs(3600), std::time::Duration::from_secs)
}

/// Presigned download URL for an object key on the `s3` disk.
pub async fn signed_url(key: &str) -> Option<String> {
    let key = key.trim_start_matches('/');
    if key.is_empty() || key.contains("..") {
        return None;
    }

    configured_s3_base_url()?;

    let disk = laravel::storage::disk("s3").ok()?;
    disk.temporary_url(key, signed_url_ttl()).await.ok()
}

/// Turn a stored media URL/key into a browser-usable URL.
///
/// Stored values are `/storage/<key>` (local disk), a bare key, or a full object URL
/// built from `AWS_URL`; object URLs are re-signed because the bucket is private.
pub async fn resolve_url(value: &str) -> String {
    let value = value.trim();
    if value.is_empty() {
        return String::new();
    }

    if value.starts_with("http://") || value.starts_with("https://") {
        let Some(base_url) = configured_s3_base_url() else {
            return value.to_owned();
        };
        let base = base_url.trim_end_matches('/');
        let Some(key) = value.strip_prefix(base).and_then(|rest| rest.strip_prefix('/')) else {
            return value.to_owned();
        };

        return signed_url(key).await.unwrap_or_else(|| value.to_owned());
    }

    if !is_s3_active() {
        return value.to_owned();
    }

    let key = value.strip_prefix("/storage/").unwrap_or(value);

    signed_url(key).await.unwrap_or_else(|| value.to_owned())
}

/// Best-effort deletion of a managed object on either local `public` disk or `s3`/MinIO.
pub async fn delete_branding_asset(url: &str, storage_prefix: &str, key_prefix: &str) {
    if let Some(filename) = url.strip_prefix(storage_prefix) {
        if !filename.contains("..") && !filename.contains('/') && !filename.contains('\\') {
            let path = local_public_path(&format!("{key_prefix}{filename}"));
            let _ = tokio::fs::remove_file(path).await;
        }
        return;
    }

    if let Some(base_url) = configured_s3_base_url()
        && let Some(key) = extract_managed_s3_key(url, &base_url, key_prefix)
        && let Ok(disk) = laravel::storage::disk("s3")
    {
        let _ = disk.delete(&key).await;
    }
}
