//! Project management and per-project log tables.

use app::enums::UserRole;
use app::http::controllers::admin::project_log_controller::{ensure_log_table, parse_log_value};
use app::models::{Project, User};
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

async fn admin_token(_app: &Application) -> laravel::Result<String> {
    let hash = laravel::hash::make("password").await?;
    let user = create!(User {
        name: String::from("Admin"),
        email: format!("proj-{}@example.test", app::support::FormatHelper::random_string(8)),
        email_verified_at: None,
        password: String::from(hash.as_str()),
        role: UserRole::Admin,
        access_role_id: None,
        remember_token: None,
    })
    .await?;
    let (token, _) = app::services::TokenService::issue_backoffice_token(&user, 60).await?;

    Ok(token)
}

async fn project(_app: &Application) -> laravel::Result<Project> {
    create!(Project {
        name: String::from("Log Project"),
        r#type: format!("LP{}", app::support::FormatHelper::random_string(10).to_uppercase()),
        key: String::from("key"),
        slug: String::from("duitku"),
        secure: String::from("secure"),
        value: format!("token-{}", app::support::FormatHelper::random_string(20)),
        callback: String::from("https://merchant.invalid/callback"),
    })
    .await
}

#[laravel::test]
async fn projects_are_listed_with_credentials_for_admins(_app: Application) -> laravel::Result<()> {
    let token = admin_token(&_app).await?;
    let project = project(&_app).await?;

    // The token is not unique across runs, but the type is: search narrows
    // the list to this project.
    let response = _app
        .get(format!("/api/admin/projects?search={}", project.r#type))
        .header("Authorization", format!("Bearer {token}"))
        .await;
    response.assert_ok();

    let body: serde_json::Value = response.json();
    let rows = body["data"].as_array().expect("a list");
    let row = rows
        .iter()
        .find(|row| row["id"] == json!(project.id))
        .expect("the project is listed");
    // An admin sees the credentials.
    assert_eq!(row["value"], json!(project.value));
    assert_eq!(row["key"], json!("key"));

    Ok(())
}

#[laravel::test]
async fn a_project_show_hides_credentials_from_a_sub_role(_app: Application) -> laravel::Result<()> {
    let project = project(&_app).await?;

    let role = create!(app::models::AccessRole {
        name: String::from("Project Reader"),
        key: format!("pr-{}", app::support::FormatHelper::random_string(8)),
        description: None,
        is_active: true,
    })
    .await?;
    create!(app::models::AccessRolePermission {
        access_role_id: role.id,
        resource: app::enums::AccessResource::Project,
        scope: app::enums::AccessScope::All,
        can_write: false,
    })
    .await?;
    let hash = laravel::hash::make("password").await?;
    let user = create!(User {
        name: String::from("Sub"),
        email: format!("sub-{}@example.test", app::support::FormatHelper::random_string(8)),
        email_verified_at: None,
        password: String::from(hash.as_str()),
        role: UserRole::User,
        access_role_id: Some(role.id),
        remember_token: None,
    })
    .await?;
    let (token, _) = app::services::TokenService::issue_backoffice_token(&user, 60).await?;

    let response = _app
        .get(format!("/api/admin/projects/{}", project.id))
        .header("Authorization", format!("Bearer {token}"))
        .await;
    response.assert_ok();

    let body: serde_json::Value = response.json();
    assert_eq!(body["data"]["name"], json!("Log Project"));
    assert_eq!(body["data"]["value"], json!(null), "credentials are admin-only");
    assert_eq!(body["data"]["key"], json!(null));

    Ok(())
}

#[laravel::test]
async fn project_logs_are_read_and_cleared(_app: Application) -> laravel::Result<()> {
    let token = admin_token(&_app).await?;
    let auth = format!("Bearer {token}");
    let project = project(&_app).await?;

    let table = ensure_log_table(project.id).await?;
    let marker = format!("marker-{}", app::support::FormatHelper::random_string(10));
    laravel::db::table(table.as_str())
        .insert(laravel::db::values! {
            "key": "callback_order_duitku",
            "value": json!({"reference": marker, "status": "SUCCESS"}).to_string(),
            "ip": "127.0.0.1",
        })
        .await?;

    let listed = _app
        .get(format!("/api/admin/projects/{}/logs?search={marker}", project.id))
        .header("Authorization", &auth)
        .await;
    listed.assert_ok();
    let body: serde_json::Value = listed.json();
    let rows = body["data"].as_array().expect("a list");
    assert_eq!(rows.len(), 1);
    // The stored JSON is decoded for the client.
    assert_eq!(rows[0]["value"]["reference"], json!(marker));
    assert_eq!(rows[0]["key"], json!("callback_order_duitku"));

    let keys = _app
        .get(format!("/api/admin/projects/{}/log-keys", project.id))
        .header("Authorization", &auth)
        .await;
    keys.assert_ok();
    let body: serde_json::Value = keys.json();
    assert!(body["data"].as_array().unwrap_or(&Vec::new()).contains(&json!("callback_order_duitku")));

    let cleared = _app
        .delete(format!("/api/admin/projects/{}/logs", project.id))
        .header("Authorization", &auth)
        .await;
    cleared.assert_ok();

    let after = _app
        .get(format!("/api/admin/projects/{}/logs?search={marker}", project.id))
        .header("Authorization", &auth)
        .await;
    let body: serde_json::Value = after.json();
    assert!(body["data"].as_array().unwrap_or(&Vec::new()).is_empty());

    Ok(())
}

#[laravel::test]
async fn an_unknown_project_is_404(_app: Application) -> laravel::Result<()> {
    let token = admin_token(&_app).await?;

    let response = _app
        .get("/api/admin/projects/99999999")
        .header("Authorization", format!("Bearer {token}"))
        .await;

    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert_eq!(body["code"], json!(404));

    Ok(())
}

#[laravel::test]
async fn a_non_numeric_project_id_is_404(_app: Application) -> laravel::Result<()> {
    let token = admin_token(&_app).await?;

    // A crafted id can never reach the dynamic table name.
    let response = _app
        .get("/api/admin/projects/1%20OR%201=1/logs")
        .header("Authorization", format!("Bearer {token}"))
        .await;

    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert_eq!(body["code"], json!(404));

    Ok(())
}

#[test]
fn log_values_are_decoded_like_the_php_resource() {
    // Plain JSON is decoded.
    assert_eq!(parse_log_value(r#"{"a":1}"#), json!({"a": 1}));
    // A double-encoded object is decoded twice.
    assert_eq!(parse_log_value(r#""{\"a\":1}""#), json!({"a": 1}));
    // A plain string stays a string.
    assert_eq!(parse_log_value("hello"), json!("hello"));
    // Empty and null become null.
    assert_eq!(parse_log_value(""), json!(null));
    assert_eq!(parse_log_value("null"), json!(null));
    // A double-encoded scalar stays the inner string.
    assert_eq!(parse_log_value(r#""hello""#), json!("hello"));
    // Numbers and arrays decode.
    assert_eq!(parse_log_value("42"), json!(42));
    assert_eq!(parse_log_value("[1,2]"), json!([1, 2]));
}

#[laravel::test]
async fn missing_log_tables_are_synced(_app: Application) -> laravel::Result<()> {
    let token = admin_token(&_app).await?;
    let project = project(&_app).await?;

    // Drop the table to simulate a project created without one.
    let table = format!("z__log__{}", project.id);
    let _ = laravel::db::connection("mysql")?
        .query(laravel::db::AssertSqlSafe(format!("DROP TABLE IF EXISTS `{table}`")))
        .statement()
        .await;

    let response = _app
        .post("/api/admin/projects/sync-missing-log")
        .header("Authorization", format!("Bearer {token}"))
        .await;
    response.assert_ok();

    let body: serde_json::Value = response.json();
    assert!(body["data"]["checked"].as_u64().unwrap_or(0) >= 1);
    // The PHP `syncMissingLogTables()` shape: counts plus the created tables.
    assert!(body["data"]["created"].is_number(), "{}", body["data"]);
    assert!(body["data"]["existing"].is_number(), "{}", body["data"]);
    let created = body["data"]["tables"].as_array().cloned().unwrap_or_default();
    assert!(created.contains(&serde_json::json!(table)), "the missing table is created");

    // A second run finds nothing missing for this project.
    let again = _app
        .post("/api/admin/projects/sync-missing-log")
        .header("Authorization", format!("Bearer {token}"))
        .await;
    let body: serde_json::Value = again.json();
    let created = body["data"]["tables"].as_array().cloned().unwrap_or_default();
    assert!(!created.contains(&serde_json::json!(table)));

    Ok(())
}

#[laravel::test]
async fn an_admin_creates_a_project_with_generated_credentials(_app: Application) -> laravel::Result<()> {
    let token = admin_token(&_app).await?;
    let auth = format!("Bearer {token}");
    let project_type = format!("NEW{}", app::support::FormatHelper::random_string(8).to_uppercase());

    let created = _app
        .post("/api/admin/projects/create")
        .header("Authorization", &auth)
        .json(json!({
            "name": "Created Project",
            "type": project_type,
            "slug": "duitku",
            "callback": "https://merchant.example.test/callback",
        }))
        .await;
    created.assert_ok();
    let body: serde_json::Value = created.json();
    assert_eq!(body["code"], json!(200));
    assert_eq!(body["message"], json!("Success Create Project"));
    assert_eq!(body["data"]["name"], json!("Created Project"));
    assert_eq!(body["data"]["slug"], json!("duitku"));

    // The credentials are generated, with the PHP lengths.
    let key = body["data"]["key"].as_str().expect("a key");
    let secure = body["data"]["secure"].as_str().expect("a secure");
    let value = body["data"]["value"].as_str().expect("a value");
    assert_eq!(key.len(), 10);
    assert_eq!(secure.len(), 20);
    assert_eq!(value.len(), 60);

    let id = body["data"]["id"].as_i64().expect("an id");
    let stored = Project::find(id).await?.expect("the project is stored");
    assert_eq!(stored.value, value);
    // The project's own log table exists right away.
    let table = format!("z__log__{id}");
    let count: u64 = laravel::db::connection("mysql")?
        .query(laravel::db::AssertSqlSafe(format!(
            "select count(*) from information_schema.tables where table_schema = database() and table_name = '{table}'"
        )))
        .scalar::<u64>()
        .await?
        .unwrap_or(0);
    assert_eq!(count, 1, "the log table is created");

    // Clean up: the route has no cascade, so drop the log table then the row.
    let _ = laravel::db::connection("mysql")?
        .query(laravel::db::AssertSqlSafe(format!("DROP TABLE IF EXISTS `{table}`")))
        .statement()
        .await;
    stored.delete().await?;

    Ok(())
}

#[laravel::test]
async fn a_project_update_keeps_credentials_and_clears_the_token_cache(_app: Application) -> laravel::Result<()> {
    let token = admin_token(&_app).await?;
    let auth = format!("Bearer {token}");
    let project = project(&_app).await?;

    // A cached token row as PHP's middleware would store it (prefixed key).
    use sha2::Digest as _;
    let cache_key = app::services::RedisService::key(&format!(
        "project:token:{}",
        hex::encode(sha2::Sha256::digest(project.value.as_bytes()))
    ));
    let mut connection = laravel::redis::connection("default")?;
    use laravel::redis::Commands as _;
    let _: () = connection.set(cache_key.as_str(), "cached").await?;

    let updated = _app
        .put(format!("/api/admin/projects/{}", project.id))
        .header("Authorization", &auth)
        .json(json!({
            "name": "Renamed Project",
            "type": project.r#type,
            "slug": "xendit",
            "callback": "https://merchant.example.test/updated",
            // Credentials in the body must be ignored.
            "key": "changedkey",
            "secure": "changedsecure",
            "value": "changedvalue",
        }))
        .await;
    updated.assert_ok();
    let body: serde_json::Value = updated.json();
    assert_eq!(body["message"], json!("Success"));
    assert_eq!(body["data"]["name"], json!("Renamed Project"));
    assert_eq!(body["data"]["slug"], json!("xendit"));

    let stored = Project::find(project.id).await?.expect("still there");
    assert_eq!(stored.key, project.key, "key is not editable");
    assert_eq!(stored.secure, project.secure, "secure is not editable");
    assert_eq!(stored.value, project.value, "value is not editable");

    // The cached token lookup was dropped.
    let cached: Option<String> = connection.get(cache_key.as_str()).await?;
    assert!(cached.is_none(), "the project token cache is cleared");

    Ok(())
}

#[laravel::test]
async fn a_project_is_deleted_and_returns_its_payload(_app: Application) -> laravel::Result<()> {
    let token = admin_token(&_app).await?;
    let auth = format!("Bearer {token}");
    let project = project(&_app).await?;

    let deleted = _app
        .delete(format!("/api/admin/projects/{}", project.id))
        .header("Authorization", &auth)
        .await;
    deleted.assert_ok();
    let body: serde_json::Value = deleted.json();
    assert_eq!(body["message"], json!("Success"));
    assert_eq!(body["data"]["id"], json!(project.id));
    assert_eq!(body["data"]["key"], json!(project.key));

    assert!(Project::find(project.id).await?.is_none(), "the row is gone");

    // Deleting again is the PHP "Project not found".
    let again = _app
        .delete(format!("/api/admin/projects/{}", project.id))
        .header("Authorization", &auth)
        .await;
    again.assert_status(400);
    let body: serde_json::Value = again.json();
    assert_eq!(body["code"], json!(404));

    Ok(())
}

#[laravel::test]
async fn a_project_write_validates_the_slug_and_body(_app: Application) -> laravel::Result<()> {
    let token = admin_token(&_app).await?;
    let auth = format!("Bearer {token}");

    let response = _app
        .post("/api/admin/projects/create")
        .header("Authorization", &auth)
        .json(json!({
            "name": "Bad Slug",
            "type": "BADSLUG",
            "slug": "not-a-gateway",
            "callback": "https://merchant.example.test/callback",
        }))
        .await;
    response.assert_status(400);
    let body: serde_json::Value = response.json();
    assert_eq!(body["code"], json!(422), "an unknown slug is a validation error");

    let missing = _app
        .post("/api/admin/projects/create")
        .header("Authorization", &auth)
        .json(json!({"name": "No Slug"}))
        .await;
    missing.assert_status(400);
    let body: serde_json::Value = missing.json();
    assert_eq!(body["code"], json!(422));

    let unknown = _app
        .put("/api/admin/projects/99999999")
        .header("Authorization", &auth)
        .json(json!({
            "name": "Ghost",
            "type": "GHOST",
            "slug": "duitku",
            "callback": "https://merchant.example.test/callback",
        }))
        .await;
    unknown.assert_status(400);
    let body: serde_json::Value = unknown.json();
    assert_eq!(body["code"], json!(404));

    Ok(())
}

#[laravel::test]
async fn a_project_sub_role_cannot_mutate_projects(_app: Application) -> laravel::Result<()> {
    // PHP puts `admin` on every project mutation. A sub-role with project
    // read access cannot create, update, delete, or sync.
    let project = project(&_app).await?;
    let role = create!(app::models::AccessRole {
        name: String::from("Project Reader"),
        key: format!("pr-w-{}", app::support::FormatHelper::random_string(8)),
        description: None,
        is_active: true,
    })
    .await?;
    create!(app::models::AccessRolePermission {
        access_role_id: role.id,
        resource: app::enums::AccessResource::Project,
        scope: app::enums::AccessScope::All,
        can_write: true,
    })
    .await?;
    let hash = laravel::hash::make("password").await?;
    let user = create!(User {
        name: String::from("Sub Writer"),
        email: format!("subw-{}@example.test", app::support::FormatHelper::random_string(8)),
        email_verified_at: None,
        password: String::from(hash.as_str()),
        role: UserRole::User,
        access_role_id: Some(role.id),
        remember_token: None,
    })
    .await?;
    let (token, _) = app::services::TokenService::issue_backoffice_token(&user, 60).await?;
    let auth = format!("Bearer {token}");

    let create = _app
        .post("/api/admin/projects/create")
        .header("Authorization", &auth)
        .json(json!({"name": "Nope", "type": "NOPE", "slug": "duitku", "callback": "https://x.test"}))
        .await;
    create.assert_forbidden();

    let update = _app
        .put(format!("/api/admin/projects/{}", project.id))
        .header("Authorization", &auth)
        .json(json!({"name": "Nope", "type": project.r#type, "slug": "duitku", "callback": "https://x.test"}))
        .await;
    update.assert_forbidden();

    let delete = _app
        .delete(format!("/api/admin/projects/{}", project.id))
        .header("Authorization", &auth)
        .await;
    delete.assert_forbidden();

    let sync = _app
        .post("/api/admin/projects/sync-missing-log")
        .header("Authorization", &auth)
        .await;
    sync.assert_forbidden();

    Ok(())
}
