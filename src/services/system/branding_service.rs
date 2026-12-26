//! Project branding configuration backed by the `settings` table.
//!
//! No schema migration is required: all keys use the `branding_` prefix inside
//! the shared `settings` table and are cached in Redis under `branding:config`.

use std::collections::HashMap;
use std::path::PathBuf;

use base64::Engine as _;
use serde::{Deserialize, Serialize};

use crate::repositories::system::setting_repository::SettingRepository;
use crate::services::RedisService;
use crate::support::media_storage;

pub const BRANDING_CACHE_KEY: &str = "branding:config";
pub const BRANDING_CACHE_TTL_SECONDS: u64 = 300;
pub const BRANDING_STORAGE_PREFIX: &str = "/storage/branding/";
pub const MAX_ASSET_BYTES: usize = 512 * 1024;

pub const KEY_APP_NAME: &str = "branding_app_name";
pub const KEY_SHORT_NAME: &str = "branding_short_name";
pub const KEY_TITLE: &str = "branding_title";
pub const KEY_TAGLINE: &str = "branding_tagline";
pub const KEY_FAVICON_URL: &str = "branding_favicon_url";
pub const KEY_LOGO_URL: &str = "branding_logo_url";
pub const KEY_APPLE_TOUCH_ICON_URL: &str = "branding_apple_touch_icon_url";
pub const KEY_ACCENT_COLOR: &str = "branding_accent_color";

pub const BRANDING_KEYS: &[&str] = &[
    KEY_APP_NAME,
    KEY_SHORT_NAME,
    KEY_TITLE,
    KEY_TAGLINE,
    KEY_FAVICON_URL,
    KEY_LOGO_URL,
    KEY_APPLE_TOUCH_ICON_URL,
    KEY_ACCENT_COLOR,
];

pub const DEFAULT_APP_NAME: &str = "Middleware Payment";
pub const DEFAULT_SHORT_NAME: &str = "MP";
pub const DEFAULT_TITLE: &str = "Backoffice - Middleware Payment";
pub const DEFAULT_TAGLINE: &str = "Payment Gateway Middleware";
pub const DEFAULT_ACCENT_COLOR: &str = "#0284c7";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BrandingConfig {
    pub app_name: String,
    pub short_name: String,
    pub title: String,
    pub tagline: String,
    pub favicon_url: String,
    pub logo_url: String,
    pub apple_touch_icon_url: String,
    pub accent_color: String,
}

impl Default for BrandingConfig {
    fn default() -> Self {
        Self {
            app_name: DEFAULT_APP_NAME.to_owned(),
            short_name: DEFAULT_SHORT_NAME.to_owned(),
            title: DEFAULT_TITLE.to_owned(),
            tagline: DEFAULT_TAGLINE.to_owned(),
            favicon_url: String::new(),
            logo_url: String::new(),
            apple_touch_icon_url: String::new(),
            accent_color: DEFAULT_ACCENT_COLOR.to_owned(),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct BrandingUpdateInput {
    pub app_name: Option<String>,
    pub short_name: Option<String>,
    pub title: Option<String>,
    pub tagline: Option<String>,
    pub favicon_url: Option<String>,
    pub logo_url: Option<String>,
    pub apple_touch_icon_url: Option<String>,
    pub accent_color: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrandingAssetSlot {
    Favicon,
    Logo,
    AppleTouchIcon,
}

impl BrandingAssetSlot {
    pub fn prefix(self) -> &'static str {
        match self {
            Self::Favicon => "favicon",
            Self::Logo => "logo",
            Self::AppleTouchIcon => "apple-touch-icon",
        }
    }

    pub fn setting_key(self) -> &'static str {
        match self {
            Self::Favicon => KEY_FAVICON_URL,
            Self::Logo => KEY_LOGO_URL,
            Self::AppleTouchIcon => KEY_APPLE_TOUCH_ICON_URL,
        }
    }
}

pub struct BrandingService;

impl BrandingService {
    /// Directory where uploaded branding assets live (`storage/app/public/branding`).
    pub fn branding_dir() -> PathBuf {
        laravel::config().app.storage_path("app/public/branding")
    }

    /// Build a normalized [`BrandingConfig`] from raw `settings` pairs.
    #[must_use]
    pub fn from_pairs(pairs: &HashMap<String, String>) -> BrandingConfig {
        let app_name = pairs
            .get(KEY_APP_NAME)
            .map(|v| v.trim())
            .filter(|v| !v.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| DEFAULT_APP_NAME.to_owned());

        let short_name = pairs
            .get(KEY_SHORT_NAME)
            .map(|v| v.trim())
            .filter(|v| !v.is_empty())
            .map(|v| v.chars().take(4).collect::<String>())
            .unwrap_or_else(|| DEFAULT_SHORT_NAME.to_owned());

        let title = pairs
            .get(KEY_TITLE)
            .map(|v| v.trim())
            .filter(|v| !v.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| format!("Backoffice - {app_name}"));

        let tagline = pairs
            .get(KEY_TAGLINE)
            .map(|v| v.trim().to_owned())
            .unwrap_or_else(|| DEFAULT_TAGLINE.to_owned());

        let favicon_url = pairs
            .get(KEY_FAVICON_URL)
            .map(|v| v.trim())
            .filter(|v| is_safe_asset_url(v))
            .unwrap_or("")
            .to_owned();

        let logo_url = pairs
            .get(KEY_LOGO_URL)
            .map(|v| v.trim())
            .filter(|v| is_safe_asset_url(v))
            .unwrap_or("")
            .to_owned();

        let apple_touch_icon_url = pairs
            .get(KEY_APPLE_TOUCH_ICON_URL)
            .map(|v| v.trim())
            .filter(|v| is_safe_asset_url(v))
            .unwrap_or("")
            .to_owned();

        let accent_color = sanitize_hex_color(
            pairs.get(KEY_ACCENT_COLOR).map(String::as_str).unwrap_or(""),
        );

        BrandingConfig {
            app_name,
            short_name,
            title,
            tagline,
            favicon_url,
            logo_url,
            apple_touch_icon_url,
            accent_color,
        }
    }

    /// Fetch the active branding config (Redis-cached; fails open to defaults).
    ///
    /// Stored asset URLs point at a private bucket, so they are re-signed on the way out.
    pub async fn get() -> BrandingConfig {
        if let Ok(Some(cached)) = RedisService::get_json::<BrandingConfig>(BRANDING_CACHE_KEY).await {
            return Self::sign_asset_urls(cached).await;
        }

        let config = Self::load_from_db().await;
        let _ = RedisService::set_json(
            BRANDING_CACHE_KEY,
            &config,
            Some(BRANDING_CACHE_TTL_SECONDS),
        )
        .await;

        Self::sign_asset_urls(config).await
    }

    async fn sign_asset_urls(mut config: BrandingConfig) -> BrandingConfig {
        if !media_storage::is_s3_active() {
            return config;
        }

        config.favicon_url = media_storage::resolve_url(&config.favicon_url).await;
        config.logo_url = media_storage::resolve_url(&config.logo_url).await;
        config.apple_touch_icon_url = media_storage::resolve_url(&config.apple_touch_icon_url).await;

        config
    }

    /// Fetch directly from the database, failing open to defaults on DB error.
    pub async fn load_from_db() -> BrandingConfig {
        let rows = match SettingRepository::by_prefix("branding_").await {
            Ok(rows) => rows,
            Err(error) => {
                tracing::warn!("Failed to load branding settings; using defaults: {error}");
                return BrandingConfig::default();
            }
        };

        let mut pairs = HashMap::new();
        for row in rows {
            if BRANDING_KEYS.contains(&row.key.as_str()) {
                pairs.entry(row.key).or_insert(row.value);
            }
        }

        Self::from_pairs(&pairs)
    }

    pub async fn invalidate_cache() {
        let _ = RedisService::delete(&[BRANDING_CACHE_KEY]).await;
    }

    /// Validate, persist uploaded assets, update `settings`, and invalidate cache.
    pub async fn update(input: BrandingUpdateInput) -> Result<BrandingConfig, String> {
        let current = Self::load_from_db().await;
        let mut updates: Vec<(&'static str, String)> = Vec::new();
        let mut next = current.clone();
        let mut replaced_local_files: Vec<String> = Vec::new();

        if let Some(raw) = input.app_name {
            let trimmed = raw.trim();
            let value = if trimmed.is_empty() {
                DEFAULT_APP_NAME
            } else if trimmed.chars().count() > 80 {
                return Err(String::from("App name must be 80 characters or fewer."));
            } else {
                trimmed
            };
            next.app_name = value.to_owned();
            updates.push((KEY_APP_NAME, next.app_name.clone()));
        }

        if let Some(raw) = input.short_name {
            let trimmed = raw.trim();
            let value = if trimmed.is_empty() {
                DEFAULT_SHORT_NAME
            } else if trimmed.chars().count() > 4 {
                return Err(String::from("Short mark must be 4 characters or fewer."));
            } else {
                trimmed
            };
            next.short_name = value.to_owned();
            updates.push((KEY_SHORT_NAME, next.short_name.clone()));
        }

        if let Some(raw) = input.title {
            let trimmed = raw.trim();
            let value = if trimmed.is_empty() {
                format!("Backoffice - {}", next.app_name)
            } else if trimmed.chars().count() > 120 {
                return Err(String::from("Browser title must be 120 characters or fewer."));
            } else {
                trimmed.to_owned()
            };
            next.title = value;
            updates.push((KEY_TITLE, next.title.clone()));
        }

        if let Some(raw) = input.tagline {
            let trimmed = raw.trim();
            if trimmed.chars().count() > 160 {
                return Err(String::from("Tagline must be 160 characters or fewer."));
            }
            next.tagline = trimmed.to_owned();
            updates.push((KEY_TAGLINE, next.tagline.clone()));
        }

        if let Some(raw) = input.accent_color {
            let trimmed = raw.trim();
            if !trimmed.is_empty() && !is_valid_hex_color(trimmed) {
                return Err(String::from("Accent color must be a valid hex code (e.g. #0284c7)."));
            }
            next.accent_color = sanitize_hex_color(trimmed);
            updates.push((KEY_ACCENT_COLOR, next.accent_color.clone()));
        }

        for (slot, raw_opt, current_val) in [
            (BrandingAssetSlot::Favicon, input.favicon_url, current.favicon_url.clone()),
            (BrandingAssetSlot::Logo, input.logo_url, current.logo_url.clone()),
            (
                BrandingAssetSlot::AppleTouchIcon,
                input.apple_touch_icon_url,
                current.apple_touch_icon_url.clone(),
            ),
        ] {
            if let Some(raw) = raw_opt {
                let processed = Self::process_asset(slot, raw.trim()).await?;
                if processed != current_val && !current_val.is_empty() {
                    replaced_local_files.push(current_val);
                }
                match slot {
                    BrandingAssetSlot::Favicon => next.favicon_url = processed.clone(),
                    BrandingAssetSlot::Logo => next.logo_url = processed.clone(),
                    BrandingAssetSlot::AppleTouchIcon => next.apple_touch_icon_url = processed.clone(),
                }
                updates.push((slot.setting_key(), processed));
            }
        }

        for (key, value) in updates {
            SettingRepository::upsert(key, &value)
                .await
                .map_err(|error| format!("Failed to save branding setting: {error}"))?;
        }

        let still_used = [
            next.favicon_url.as_str(),
            next.logo_url.as_str(),
            next.apple_touch_icon_url.as_str(),
        ];
        for old_url in replaced_local_files {
            if !still_used.contains(&old_url.as_str()) {
                Self::remove_local_asset(&old_url).await;
            }
        }

        Self::invalidate_cache().await;
        Ok(next)
    }

    /// Remove all custom branding settings and uploaded files, restoring defaults.
    pub async fn reset() -> Result<BrandingConfig, String> {
        let current = Self::load_from_db().await;
        SettingRepository::delete_keys(BRANDING_KEYS)
            .await
            .map_err(|error| format!("Failed to reset branding settings: {error}"))?;

        for url in [
            current.favicon_url,
            current.logo_url,
            current.apple_touch_icon_url,
        ] {
            Self::remove_local_asset(&url).await;
        }

        Self::invalidate_cache().await;
        Ok(BrandingConfig::default())
    }

    /// Resolve a safe local branding filename to a file on disk inside `branding_dir()`.
    pub async fn resolve_asset_file(filename: &str) -> Option<(PathBuf, &'static str)> {
        if !is_safe_branding_filename(filename) {
            return None;
        }

        let content_type = content_type_for_filename(filename)?;
        let dir = Self::branding_dir();
        let path = dir.join(filename);
        if path.is_file() {
            Some((path, content_type))
        } else {
            None
        }
    }

    async fn process_asset(slot: BrandingAssetSlot, raw: &str) -> Result<String, String> {
        if raw.is_empty() {
            return Ok(String::new());
        }

        if raw.starts_with("data:") {
            let Some((header, encoded)) = raw.split_once(";base64,") else {
                return Err(String::from("Invalid image upload payload."));
            };
            let header_lower = header.to_ascii_lowercase();
            if header_lower.contains("svg") {
                return Err(String::from(
                    "SVG uploads are not allowed. Use ICO, PNG, JPG, or WebP.",
                ));
            }
            if !header_lower.starts_with("data:image/") {
                return Err(String::from("Only image uploads are allowed."));
            }

            let bytes = base64::engine::general_purpose::STANDARD
                .decode(encoded.trim())
                .map_err(|_| String::from("Invalid base64 image data."))?;

            if bytes.is_empty() {
                return Err(String::from("Uploaded image is empty."));
            }
            if bytes.len() > MAX_ASSET_BYTES {
                return Err(String::from("Image size must be 512 KB or smaller."));
            }

            let ext = detect_asset_extension(slot, &bytes)?;
            let filename = format!("{}_{}.{}", slot.prefix(), uuid::Uuid::new_v4(), ext);
            let relative = format!("branding/{filename}");
            let (stored_url, _) = media_storage::put_public_bytes(&relative, bytes).await?;

            return Ok(stored_url);
        }

        if raw.len() > 500 {
            return Err(String::from("Asset URL must be 500 characters or fewer."));
        }
        if !is_safe_asset_url(raw) {
            return Err(String::from(
                "Invalid asset URL. Use an uploaded image, a relative /storage/... path, or an http(s):// URL.",
            ));
        }

        Ok(raw.to_owned())
    }

    async fn remove_local_asset(url: &str) {
        media_storage::delete_branding_asset(url, BRANDING_STORAGE_PREFIX, "branding/").await;
    }
}

/// Accept only `#RRGGBB` hex color codes.
#[must_use]
pub fn is_valid_hex_color(value: &str) -> bool {
    value.len() == 7
        && value.starts_with('#')
        && value.as_bytes()[1..].iter().all(|b| b.is_ascii_hexdigit())
}

/// Normalize a hex color or fall back to [`DEFAULT_ACCENT_COLOR`].
#[must_use]
pub fn sanitize_hex_color(value: &str) -> String {
    let trimmed = value.trim();
    if is_valid_hex_color(trimmed) {
        trimmed.to_ascii_lowercase()
    } else {
        DEFAULT_ACCENT_COLOR.to_owned()
    }
}

/// Accept empty string, safe single-slash relative paths, or `http(s)://` URLs.
#[must_use]
pub fn is_safe_asset_url(value: &str) -> bool {
    if value.is_empty() {
        return true;
    }
    if value.chars().any(|c| c.is_control() || c.is_whitespace()) || value.contains('\\') {
        return false;
    }
    if value.starts_with('/') {
        return !value.starts_with("//") && !value.contains("..");
    }
    if let Ok(parsed) = url::Url::parse(value) {
        return matches!(parsed.scheme(), "http" | "https") && parsed.host_str().is_some();
    }
    false
}

/// Restrict local branding filenames to simple safe basenames and image extensions.
#[must_use]
pub fn is_safe_branding_filename(filename: &str) -> bool {
    if filename.is_empty()
        || filename.len() > 120
        || filename.contains("..")
        || filename.contains('/')
        || filename.contains('\\')
    {
        return false;
    }
    let Some(first) = filename.as_bytes().first() else {
        return false;
    };
    if !first.is_ascii_alphanumeric() {
        return false;
    }
    if !filename
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return false;
    }
    content_type_for_filename(filename).is_some()
}

/// Map an allowed branding filename extension to a strict MIME type.
#[must_use]
pub fn content_type_for_filename(filename: &str) -> Option<&'static str> {
    let (_, ext) = filename.rsplit_once('.')?;
    match ext.to_ascii_lowercase().as_str() {
        "ico" => Some("image/x-icon"),
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

/// Verify image magic bytes against the formats allowed for each slot.
pub fn detect_asset_extension(slot: BrandingAssetSlot, bytes: &[u8]) -> Result<&'static str, String> {
    let detected = if bytes.starts_with(&[0x00, 0x00, 0x01, 0x00]) {
        Some("ico")
    } else if bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    };

    let allowed: &[&str] = match slot {
        BrandingAssetSlot::Favicon => &["ico", "png", "webp"],
        BrandingAssetSlot::Logo => &["png", "jpg", "webp"],
        BrandingAssetSlot::AppleTouchIcon => &["png", "webp"],
    };

    match detected {
        Some(ext) if allowed.contains(&ext) => Ok(ext),
        _ => Err(format!(
            "Unsupported image format for {}. Allowed: {}.",
            slot.prefix(),
            allowed.join(", ").to_uppercase()
        )),
    }
}

/// Render a built-in fallback SVG icon for `/favicon.ico` when no custom favicon is set.
#[must_use]
pub fn fallback_favicon_svg(branding: &BrandingConfig) -> String {
    let accent = sanitize_hex_color(&branding.accent_color);
    let label = escape_html(
        &branding
            .short_name
            .chars()
            .take(2)
            .collect::<String>()
            .to_uppercase(),
    );
    let font_size = if label.len() <= 1 { 34 } else { 26 };

    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" width="64" height="64">
  <defs>
    <linearGradient id="bg" x1="0%" y1="0%" x2="100%" y2="100%">
      <stop offset="0%" stop-color="{accent}"/>
      <stop offset="100%" stop-color="#6366f1"/>
    </linearGradient>
  </defs>
  <rect width="64" height="64" rx="16" fill="url(#bg)"/>
  <text x="50%" y="54%" dominant-baseline="middle" text-anchor="middle" fill="#ffffff" font-family="-apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,sans-serif" font-size="{font_size}" font-weight="800" letter-spacing="-1">{label}</text>
</svg>"##
    )
}

/// Escape text/attributes for safe HTML interpolation.
#[must_use]
pub fn escape_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// Escape serialized JSON so it can never break out of an inline `<script>` tag.
#[must_use]
pub fn escape_json_for_script(json: &str) -> String {
    json.replace('&', "\\u0026")
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}
