//! Sanctum tokens are interchangeable between the PHP app and Rust.
//!
//! A token is `{id}|{plain}`; the table stores `sha256(plain)` with
//! `tokenable_type = "App\\Model\\Entity\\User"`. Both processes must accept
//! the other's token, which is what this test proves through the real PHP
//! runtime of `laravel/vendor` (skipped when PHP is absent).

use laravel::redis::Commands;
use laravel::testing::prelude::*;

fn php(script: &str) -> Option<String> {
    let autoload = "../laravel/vendor/autoload.php";
    if !std::path::Path::new(autoload).exists() {
        return None;
    }

    let code = format!("require \"{autoload}\";\n{script}");
    let output = std::process::Command::new("php").arg("-r").arg(code).output().ok()?;
    assert!(output.status.success(), "php failed: {}", String::from_utf8_lossy(&output.stderr));

    Some(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

#[laravel::test]
async fn a_rust_token_is_recognized_by_php(_app: Application) -> laravel::Result<()> {
    if php("echo 'ready';").is_none() {
        return Ok(());
    }

    let hash = laravel::hash::make("password").await?;
    let user = laravel::model::create!(app::models::User {
        name: String::from("Interop"),
        email: format!("interop-{}@example.test", app::support::FormatHelper::random_string(8)),
        email_verified_at: None,
        password: String::from(hash.as_str()),
        role: app::enums::UserRole::Admin,
        access_role_id: None,
        remember_token: None,
    })
    .await?;

    let (token, _) = app::services::system::TokenService::issue_backoffice_token(&user, 60).await?;
    let plain = token.split_once('|').map(|(_, plain)| plain).unwrap_or(&token).to_owned();

    // PHP's own lookup: hash('sha256', $plain) against the table.
    let stored_hash = php(&format!("echo hash('sha256', '{plain}');")).unwrap_or_default();
    let mut connection = laravel::redis::connection("default")?;
    let _: usize = connection.del("probe").await?;

    let row = app::models::PersonalAccessToken::query()
        .filter(app::models::PersonalAccessToken::token.eq(stored_hash.as_str()))
        .first()
        .await?;
    let row = row.expect("PHP's hash finds the Rust token");
    assert_eq!(row.tokenable_id, user.id);
    assert_eq!(row.tokenable_type, "App\\Model\\Entity\\User");

    Ok(())
}

#[laravel::test]
async fn a_php_token_is_accepted_by_rust(_app: Application) -> laravel::Result<()> {
    if php("echo 'ready';").is_none() {
        return Ok(());
    }

    // What Sanctum writes: a random plain token and its SHA-256.
    let issued = php(
        r#"$plain = bin2hex(random_bytes(20));
$hash = hash('sha256', $plain);
echo json_encode(["plain" => $plain, "hash" => $hash]);"#,
    )
    .unwrap_or_default();
    let issued: serde_json::Value = serde_json::from_str(&issued).unwrap_or_default();
    let plain = issued["plain"].as_str().unwrap_or_default();
    let hash = issued["hash"].as_str().unwrap_or_default();

    let hash_password = laravel::hash::make("password").await?;
    let user = laravel::model::create!(app::models::User {
        name: String::from("Interop"),
        email: format!("interop-{}@example.test", app::support::FormatHelper::random_string(8)),
        email_verified_at: None,
        password: String::from(hash_password.as_str()),
        role: app::enums::UserRole::Admin,
        access_role_id: None,
        remember_token: None,
    })
    .await?;

    let _created = laravel::model::create!(app::models::PersonalAccessToken {
        tokenable_type: String::from("App\\Model\\Entity\\User"),
        tokenable_id: user.id,
        name: String::from("backoffice"),
        token: hash.to_owned(),
        abilities: None,
        expires_at: None,
    })
    .await?;

    // The bearer the client sends is `{id}|{plain}`; the id is the stored row's.
    let stored = app::models::PersonalAccessToken::query()
        .filter(app::models::PersonalAccessToken::token.eq(hash))
        .first()
        .await?
        .expect("the token row");
    let bearer = format!("{}|{plain}", stored.id);
    let resolved = app::services::system::TokenService::find_valid(&bearer).await?;

    let resolved = resolved.expect("the PHP token resolves in Rust");
    assert_eq!(resolved.tokenable_id, user.id);
    assert_eq!(resolved.token, hash);

    Ok(())
}
