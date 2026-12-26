//! One-time codes are interchangeable between the PHP app and Rust.
//!
//! Both write `admin_otp:{purpose}:{email}` = `{code_hash, attempts}` with a
//! bcrypt (`$2y$`) hash, so a code issued by one process verifies in the other.
//! The PHP side runs through `laravel/vendor` and is skipped when PHP is absent.

use laravel::redis::Commands;
use laravel::testing::prelude::*;

fn php(script: &str) -> Option<String> {
    let autoload = "../laravel/vendor/autoload.php";
    if !std::path::Path::new(autoload).exists() {
        return None;
    }

    let code = format!(
        r#"require "{autoload}";
{script}"#
    );
    let output = std::process::Command::new("php").arg("-r").arg(code).output().ok()?;
    assert!(output.status.success(), "php failed: {}", String::from_utf8_lossy(&output.stderr));

    Some(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

#[laravel::test]
async fn an_otp_written_by_php_is_verified_by_rust(_app: Application) -> laravel::Result<()> {
    if php("echo 'ready';").is_none() {
        return Ok(());
    }

    let email = format!("otp-{}@example.test", app::support::FormatHelper::random_string(8)).to_lowercase();
    // PHP hashes the code with bcrypt and stores {code_hash, attempts}.
    let stored = php(
        r#"$hash = password_hash("123456", PASSWORD_BCRYPT);
$payload = json_encode(["code_hash" => $hash, "attempts" => 0]);
echo $payload;"#,
    )
    .unwrap_or_default();
    let payload: serde_json::Value = serde_json::from_str(&stored).unwrap_or_default();
    let code_hash = payload["code_hash"].as_str().unwrap_or_default().to_owned();

    let mut connection = laravel::redis::connection("default")?;
    let key = app::services::system::redis_service::RedisService::key(&format!("admin_otp:admin_login:{email}"));
    let _: () = connection.set(key.as_str(), stored).await?;

    let stored = app::repositories::system::admin_otp_repository::AdminOtpRepository::get(&email, app::enums::OtpPurpose::AdminLogin)
        .await?
        .expect("the code is stored");
    let ok = laravel::hash::check("123456", &laravel::hash::PasswordHash::from(code_hash)).await;
    assert!(ok, "a PHP hash verifies in Rust");
    assert_eq!(stored.attempts, 0);

    // The wrong code does not verify.
    let wrong = laravel::hash::check("000000", &laravel::hash::PasswordHash::from(stored.code_hash)).await;
    assert!(!wrong);

    let _: usize = connection.del(key.as_str()).await?;

    Ok(())
}

#[laravel::test]
async fn an_otp_written_by_rust_is_verified_by_php(_app: Application) -> laravel::Result<()> {
    if php("echo 'ready';").is_none() {
        return Ok(());
    }

    let email = format!("otp-{}@example.test", app::support::FormatHelper::random_string(8)).to_lowercase();
    let code = String::from("654321");
    let code_hash = laravel::hash::make(&code).await?;
    app::repositories::system::admin_otp_repository::AdminOtpRepository::put(
        &email,
        app::enums::OtpPurpose::AdminLogin,
        code_hash.as_str(),
        600,
    )
    .await?;

    let mut connection = laravel::redis::connection("default")?;
    let key = app::services::system::redis_service::RedisService::key(&format!("admin_otp:admin_login:{email}"));
    let stored: Option<String> = connection.get(key.as_str()).await?;
    let stored = stored.unwrap_or_default();

    let verified = php(&format!(
        r#"$payload = json_decode(<<<'JSON'
{stored}
JSON, true);
echo password_verify('{code}', $payload["code_hash"]) ? "yes" : "no";"#
    ))
    .unwrap_or_default();
    assert_eq!(verified, "yes", "a Rust hash verifies in PHP");

    let _: usize = connection.del(key.as_str()).await?;

    Ok(())
}
