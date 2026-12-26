use std::collections::HashMap;

use app::services::system::branding_service::{
    BrandingAssetSlot, BrandingConfig, BrandingService, DEFAULT_ACCENT_COLOR, DEFAULT_APP_NAME,
    KEY_ACCENT_COLOR, KEY_APP_NAME, KEY_FAVICON_URL, KEY_SHORT_NAME, content_type_for_filename,
    detect_asset_extension, escape_html, escape_json_for_script, fallback_favicon_svg,
    is_safe_asset_url, is_safe_branding_filename, is_valid_hex_color, sanitize_hex_color,
};

#[test]
fn hex_color_validation_and_sanitization() {
    assert!(is_valid_hex_color("#0284c7"));
    assert!(is_valid_hex_color("#ABCDEF"));
    assert!(!is_valid_hex_color("0284c7"));
    assert!(!is_valid_hex_color("#fff"));
    assert!(!is_valid_hex_color("#12345g"));

    assert_eq!(sanitize_hex_color("#ABCDEF"), "#abcdef");
    assert_eq!(sanitize_hex_color("invalid"), DEFAULT_ACCENT_COLOR);
}

#[test]
fn safe_asset_url_filters_dangerous_values() {
    assert!(is_safe_asset_url(""));
    assert!(is_safe_asset_url("/storage/branding/favicon_1.png"));
    assert!(is_safe_asset_url("https://cdn.example.com/icon.png"));
    assert!(is_safe_asset_url("http://localhost:8000/favicon.ico"));

    assert!(!is_safe_asset_url("javascript:alert(1)"));
    assert!(!is_safe_asset_url("data:image/svg+xml;base64,AAAA"));
    assert!(!is_safe_asset_url("//evil.example.com/a.png"));
    assert!(!is_safe_asset_url("/storage/../secret.png"));
    assert!(!is_safe_asset_url("/storage/branding\\evil.png"));
    assert!(!is_safe_asset_url("https://example.com/a b.png"));
    assert!(!is_safe_asset_url("https://example.com/\nfoo"));
}

#[test]
fn branding_filename_validation_and_mime_mapping() {
    assert!(is_safe_branding_filename("favicon_1234.ico"));
    assert!(is_safe_branding_filename("logo-abc.png"));
    assert_eq!(content_type_for_filename("favicon.ico"), Some("image/x-icon"));
    assert_eq!(content_type_for_filename("logo.webp"), Some("image/webp"));
    assert_eq!(content_type_for_filename("logo.jpg"), Some("image/jpeg"));
    assert_eq!(content_type_for_filename("evil.svg"), None);

    assert!(!is_safe_branding_filename("../secret.png"));
    assert!(!is_safe_branding_filename("sub/logo.png"));
    assert!(!is_safe_branding_filename(".hidden.png"));
    assert!(!is_safe_branding_filename("script.php"));
    assert!(!is_safe_branding_filename("icon.svg"));
}

#[test]
fn magic_bytes_detection_enforces_slot_formats() {
    let ico = [0x00, 0x00, 0x01, 0x00, 0x01, 0x00];
    let png = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00];
    let jpg = [0xFF, 0xD8, 0xFF, 0xE0];
    let webp = b"RIFF1234WEBP";
    let svg = b"<svg xmlns='http://www.w3.org/2000/svg'></svg>";

    assert_eq!(detect_asset_extension(BrandingAssetSlot::Favicon, &ico).unwrap(), "ico");
    assert_eq!(detect_asset_extension(BrandingAssetSlot::Favicon, &png).unwrap(), "png");
    assert_eq!(detect_asset_extension(BrandingAssetSlot::Favicon, webp).unwrap(), "webp");
    assert!(detect_asset_extension(BrandingAssetSlot::Favicon, &jpg).is_err());

    assert_eq!(detect_asset_extension(BrandingAssetSlot::Logo, &png).unwrap(), "png");
    assert_eq!(detect_asset_extension(BrandingAssetSlot::Logo, &jpg).unwrap(), "jpg");
    assert!(detect_asset_extension(BrandingAssetSlot::Logo, &ico).is_err());

    assert_eq!(detect_asset_extension(BrandingAssetSlot::AppleTouchIcon, &png).unwrap(), "png");
    assert!(detect_asset_extension(BrandingAssetSlot::AppleTouchIcon, &jpg).is_err());
    assert!(detect_asset_extension(BrandingAssetSlot::Logo, svg).is_err());
}

#[test]
fn from_pairs_defaults_and_rejects_unsafe_url() {
    let empty = HashMap::new();
    let cfg = BrandingService::from_pairs(&empty);
    assert_eq!(cfg.app_name, DEFAULT_APP_NAME);
    assert_eq!(cfg.short_name, "MP");
    assert_eq!(cfg.accent_color, DEFAULT_ACCENT_COLOR);

    let mut pairs = HashMap::new();
    pairs.insert(KEY_APP_NAME.to_owned(), "  Acme Pay  ".to_owned());
    pairs.insert(KEY_SHORT_NAME.to_owned(), "ACMEPAY".to_owned());
    pairs.insert(KEY_FAVICON_URL.to_owned(), "javascript:alert(1)".to_owned());
    pairs.insert(KEY_ACCENT_COLOR.to_owned(), "#112233".to_owned());
    let custom = BrandingService::from_pairs(&pairs);
    assert_eq!(custom.app_name, "Acme Pay");
    assert_eq!(custom.short_name, "ACME");
    assert_eq!(custom.title, "Backoffice - Acme Pay");
    assert_eq!(custom.favicon_url, "");
    assert_eq!(custom.accent_color, "#112233");
}

#[test]
fn html_script_and_svg_escaping_prevent_injection() {
    let svg = fallback_favicon_svg(&BrandingConfig {
        short_name: "<&".to_owned(),
        accent_color: "#ff0000".to_owned(),
        ..BrandingConfig::default()
    });
    assert!(svg.contains("&lt;&amp;"));
    assert!(svg.contains("#ff0000"));
    assert!(!svg.contains("<&"));

    assert_eq!(escape_html("<a href=\"x\">'</a>"), "&lt;a href=&quot;x&quot;&gt;&#39;&lt;/a&gt;");
    let script = escape_json_for_script("{\"title\":\"</script><x>&\"}");
    assert!(!script.contains("</script>"));
    assert!(script.contains("\\u003c/script\\u003e"));
}
