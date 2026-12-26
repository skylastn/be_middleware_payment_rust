use app::support::media_storage::{
    active_media_disk, extract_managed_s3_key, s3_public_base_url,
};

#[test]
fn active_media_disk_honors_explicit_override_and_fallback() {
    assert_eq!(active_media_disk(None, "local"), "public");
    assert_eq!(active_media_disk(None, "public"), "public");
    assert_eq!(active_media_disk(None, "s3"), "s3");
    assert_eq!(active_media_disk(Some("S3"), "local"), "s3");
    assert_eq!(active_media_disk(Some("public"), "s3"), "public");
    assert_eq!(active_media_disk(Some("  "), "s3"), "s3");
}

#[test]
fn s3_public_base_url_supports_minio_https_path_style_and_override() {
    assert_eq!(
        s3_public_base_url(
            "payments",
            "us-east-1",
            Some("https://minio.example.com/"),
            None,
            true
        )
        .as_deref(),
        Some("https://minio.example.com/payments")
    );
    assert_eq!(
        s3_public_base_url(
            "payments",
            "us-east-1",
            Some("https://minio.example.com"),
            None,
            false
        )
        .as_deref(),
        Some("https://payments.minio.example.com")
    );
    assert_eq!(
        s3_public_base_url(
            "payments",
            "us-east-1",
            Some("https://minio.example.com"),
            Some("https://cdn.example.com/media/"),
            true
        )
        .as_deref(),
        Some("https://cdn.example.com/media")
    );
    assert_eq!(
        s3_public_base_url("", "us-east-1", Some("https://minio.example.com"), None, true),
        None
    );
}

#[test]
fn extract_managed_s3_key_guards_prefix_and_traversal() {
    let base = "https://minio.example.com/payments";
    assert_eq!(
        extract_managed_s3_key(
            "https://minio.example.com/payments/branding/favicon_1.png",
            base,
            "branding/"
        )
        .as_deref(),
        Some("branding/favicon_1.png")
    );
    assert_eq!(
        extract_managed_s3_key(
            "https://evil.example.com/payments/branding/favicon_1.png",
            base,
            "branding/"
        ),
        None
    );
    assert_eq!(
        extract_managed_s3_key(
            "https://minio.example.com/payments/other/file.png",
            base,
            "branding/"
        ),
        None
    );
    assert_eq!(
        extract_managed_s3_key(
            "https://minio.example.com/payments/branding/../secret.png",
            base,
            "branding/"
        ),
        None
    );
}
