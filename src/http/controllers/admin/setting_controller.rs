//! Settings in the backoffice (`PaymentController` setting actions).

use laravel::http::{Request, Response};
use crate::models::request::payment::CreateSettingRequest;
use laravel::prelude::*;

use crate::http::controllers::admin::helpers::{
    failed, not_found, page, per_page, query, validation_failed,
};
use crate::models::Setting;
use crate::repositories::system::setting_repository::SettingRepository;
use crate::support::ApiResponse;

pub async fn list_settings(request: Request) -> Response {
    let per_page = per_page(&request, 10);
    let page = page(&request);
    let search = query(&request, "search");

    match SettingRepository::paginated(search.as_deref(), per_page, page).await {
        Ok((total, rows)) => ApiResponse::pagination(
            total,
            per_page,
            page,
            serde_json::json!(rows.iter().map(setting_payload).collect::<Vec<_>>()),
        )
        .into_response(),
        Err(error) => failed(&error.to_string()),
    }
}

pub async fn show_setting(Params(id): Params<String>) -> Response {
    let Some(setting) = find_setting(&id).await else {
        return not_found("Setting Not Found");
    };

    ApiResponse::success(serde_json::json!(setting_payload(&setting)), "Success", 200).into_response()
}

pub async fn create_setting(request: Request) -> Response {
    let Ok(input) = request.validate::<CreateSettingRequest>().await else {
        return validation_failed();
    };

    match SettingRepository::create(input.key, input.value).await {
        Ok(setting) => ApiResponse::success(
            serde_json::json!(setting_payload(&setting)),
            "Success Create Setting",
            201,
        )
        .into_response(),
        Err(error) => failed(&error.to_string()),
    }
}

pub async fn update_setting(Params(id): Params<String>, request: Request) -> Response {
    let Ok(input) = request.validate::<CreateSettingRequest>().await else {
        return validation_failed();
    };

    let Some(setting) = find_setting(&id).await else {
        return not_found("Setting Not Found");
    };

    let mut setting = setting;
    match setting.update().key(input.key).value(input.value).await {
        Ok(()) => ApiResponse::success(serde_json::json!(setting_payload(&setting)), "Success", 200)
            .into_response(),
        Err(error) => failed(&error.to_string()),
    }
}

pub async fn delete_setting(Params(id): Params<String>) -> Response {
    let Some(setting) = find_setting(&id).await else {
        return not_found("Setting Not Found");
    };

    match setting.delete().await {
        Ok(()) => ApiResponse::success(serde_json::json!(null), "Success Delete Setting", 200).into_response(),
        Err(error) => failed(&error.to_string()),
    }
}
/// The setting shape the backoffice consumes.
fn setting_payload(setting: &Setting) -> serde_json::Value {
    serde_json::json!({
        "id": setting.id,
        "key": setting.key,
        "value": setting.value,
        "created_at": setting.created_at.map(crate::support::FormatHelper::format_timestamp),
        "updated_at": setting.updated_at.map(crate::support::FormatHelper::format_timestamp),
    })
}

async fn find_setting(id: &str) -> Option<Setting> {
    let id: i64 = id.parse().ok()?;

    SettingRepository::find(id).await.ok().flatten()
}
