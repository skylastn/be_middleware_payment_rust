//! Each project's own log table (`ProjectController` log actions).


use laravel::http::{Request, Response};
use laravel::prelude::*;

use crate::http::controllers::admin::helpers::{
    failed, not_found, page, per_page, query,
};
use crate::http::controllers::admin::project_controller::project_accessible;
use crate::models::Project;

use crate::support::ApiResponse;

pub async fn logs(Params(id): Params<String>, request: Request) -> Response {
    let Some(project_id) = id.parse::<i64>().ok() else {
        return not_found("Project not found");
    };
    if !project_accessible(&request, project_id).await {
        return not_found("Project not found");
    }

    let per_page = per_page(&request, 20);
    let page = page(&request);
    let search = query(&request, "search");
    let key = query(&request, "key");
    let date_from = query(&request, "date_from");
    let date_to = query(&request, "date_to");

    let table = match ensure_log_table(project_id).await {
        Ok(table) => table,
        Err(error) => return failed(&error.to_string()),
    };

    let mut query = laravel::db::table(table.as_str());
    if let Some(search) = search.as_deref().filter(|search| !search.is_empty()) {
        let pattern = format!("%{search}%");
        query = query.filter(
            laravel::db::col("key").like(&pattern)
                | laravel::db::col("value").like(&pattern)
                | laravel::db::col("ip").like(&pattern),
        );
    }
    if let Some(key) = key.as_deref().filter(|key| !key.is_empty() && *key != "all") {
        query = query.filter(laravel::db::col("key").eq(key));
    }
    if let Some(date_from) = date_from.as_deref().filter(|value| !value.is_empty()) {
        if let Some(timestamp) = parse_log_date_bound(date_from, false) {
            query = query.filter(laravel::db::col("created_at").ge(timestamp));
        } else {
            let lower = if date_from.contains(':') || date_from.contains(' ') {
                date_from.to_owned()
            } else {
                format!("{date_from} 00:00:00")
            };
            query = query.filter(laravel::db::col("created_at").ge(lower));
        }
    }
    if let Some(date_to) = date_to.as_deref().filter(|value| !value.is_empty()) {
        if let Some(timestamp) = parse_log_date_bound(date_to, true) {
            query = query.filter(laravel::db::col("created_at").le(timestamp));
        } else {
            let upper = if date_to.contains(':') || date_to.contains(' ') {
                date_to.to_owned()
            } else {
                format!("{date_to} 23:59:59")
            };
            query = query.filter(laravel::db::col("created_at").le(upper));
        }
    }

    let total = match query.clone().count().await {
        Ok(total) => total,
        Err(error) => return failed(&error.to_string()),
    };
    let rows = match query
        .order_by(laravel::db::col("id").desc())
        .offset((page - 1) * per_page)
        .limit(per_page)
        .get::<LogRow>()
        .await
    {
        Ok(rows) => rows,
        Err(error) => return failed(&error.to_string()),
    };

    let data: Vec<serde_json::Value> = rows
        .into_iter()
        .map(|row| {
            serde_json::json!({
                "id": row.id,
                "key": row.key,
                "value": parse_log_value(&row.value),
                "ip": row.ip,
                "created_at": row.created_at.map(crate::support::FormatHelper::format_timestamp),
                "updated_at": row.updated_at.map(crate::support::FormatHelper::format_timestamp),
            })
        })
        .collect();

    ApiResponse::pagination(total, per_page, page, serde_json::json!(data)).into_response()
}

pub async fn log_keys(Params(id): Params<String>, request: Request) -> Response {
    let Some(project_id) = id.parse::<i64>().ok() else {
        return not_found("Project not found");
    };
    if !project_accessible(&request, project_id).await {
        return not_found("Project not found");
    }

    let table = match ensure_log_table(project_id).await {
        Ok(table) => table,
        Err(error) => return failed(&error.to_string()),
    };

    match laravel::db::table(table.as_str())
        .distinct()
        .pluck::<Option<String>>(laravel::db::col("key"))
        .await
    {
        Ok(keys) => {
            let keys: Vec<String> = keys.into_iter().flatten().filter(|key| !key.is_empty()).collect();
            ApiResponse::success(serde_json::json!(keys), "Success Get Project Log Keys", 200)
                .into_response()
        }
        Err(error) => failed(&error.to_string()),
    }
}

pub async fn clear_logs(Params(id): Params<String>, request: Request) -> Response {
    let Some(project_id) = id.parse::<i64>().ok() else {
        return not_found("Project not found");
    };
    if !project_accessible(&request, project_id).await {
        return not_found("Project not found");
    }

    let table = match ensure_log_table(project_id).await {
        Ok(table) => table,
        Err(error) => return failed(&error.to_string()),
    };

    match laravel::db::table(table.as_str()).truncate().await {
        Ok(()) => ApiResponse::success(serde_json::json!(null), "Success Clear Project Logs", 200)
            .into_response(),
        Err(error) => failed(&error.to_string()),
    }
}

pub async fn sync_missing_log() -> Response {
    let projects = match Project::query().order_by(Project::id.asc()).get().await {
        Ok(projects) => projects,
        Err(error) => return failed(&error.to_string()),
    };

    // One query lists every log table, so synchronizing thousands of
    // projects costs one round trip plus a create per missing table.
    let schema_filter = if is_postgres() {
        laravel::db::raw!("current_schema()")
    } else {
        laravel::db::raw!("DATABASE()")
    };
    let existing: std::collections::HashSet<String> = match laravel::db::table("information_schema.tables")
        .filter(laravel::db::col("table_schema").eq(schema_filter))
        .filter(laravel::db::col("table_name").like("z__log__%"))
        .pluck::<String>(laravel::db::col("table_name"))
        .await
    {
        Ok(names) => names.into_iter().collect(),
        Err(error) => return failed(&error.to_string()),
    };

    let mut checked = 0u64;
    let mut created = Vec::new();

    for project in projects {
        checked += 1;
        let table = format!("z__log__{}", project.id);
        if existing.contains(&table) {
            continue;
        }
        match ensure_log_table(project.id).await {
            Ok(_) => created.push(table),
            Err(error) => return failed(&error.to_string()),
        }
    }

    ApiResponse::success(
        serde_json::json!({
            "checked": checked,
            "created": created.len(),
            "existing": checked.saturating_sub(created.len() as u64),
            "tables": created,
        }),
        "Success Sync Missing Project Logs",
        200,
    )
    .into_response()
}

/// A row of a project log table.
#[derive(Debug, Clone, laravel::db::FromRow)]
struct LogRow {
    id: i64,
    key: String,
    value: String,
    ip: String,
    created_at: Option<laravel::time::Timestamp>,
    updated_at: Option<laravel::time::Timestamp>,
}

/// Ensure the project's log table exists, renaming the legacy one when found.
///
/// The table name comes from a numeric id, so it is safe to interpolate.
pub async fn ensure_log_table(project_id: i64) -> laravel::Result<String> {
    let table = format!("z__log__{project_id}");

    if table_exists(&table).await? {
        return Ok(table);
    }

    let db = laravel::db::default_connection()?;
    let postgres = db.driver() == laravel::db::Driver::Postgres;

    let legacy = format!("log__{project_id}");
    if table_exists(&legacy).await? {
        // The names are built from a numeric id, never from user text.
        let rename_sql = if postgres {
            format!("ALTER TABLE \"{legacy}\" RENAME TO \"{table}\"")
        } else {
            format!("RENAME TABLE `{legacy}` TO `{table}`")
        };
        let rename = laravel::db::AssertSqlSafe(rename_sql);
        db.query(rename).statement().await?;

        return Ok(table);
    }

    let create_sql = if postgres {
        format!(
            "CREATE TABLE \"{table}\" (
                id BIGINT GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
                \"key\" VARCHAR(255) NOT NULL,
                \"value\" TEXT NOT NULL,
                ip TEXT NOT NULL,
                created_at TIMESTAMP NULL,
                updated_at TIMESTAMP NULL
            )"
        )
    } else {
        format!(
            "CREATE TABLE `{table}` (
                id INT UNSIGNED AUTO_INCREMENT PRIMARY KEY,
                `key` VARCHAR(255) NOT NULL,
                `value` TEXT NOT NULL,
                ip TEXT NOT NULL,
                created_at TIMESTAMP NULL,
                updated_at TIMESTAMP NULL
            )"
        )
    };
    let create = laravel::db::AssertSqlSafe(create_sql);
    db.query(create).statement().await?;

    Ok(table)
}

/// Whether a table exists in the current database.
/// Decode a stored log value, as `ProjectLogResource::parseLogValue`.
pub fn parse_log_value(value: &str) -> serde_json::Value {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed == "null" {
        return serde_json::Value::Null;
    }

    match serde_json::from_str::<serde_json::Value>(trimmed) {
        Ok(serde_json::Value::String(inner)) => {
            let inner = inner.trim();
            match serde_json::from_str::<serde_json::Value>(inner) {
                Ok(decoded @ (serde_json::Value::Array(_) | serde_json::Value::Object(_))) => decoded,
                _ => serde_json::Value::String(inner.to_owned()),
            }
        }
        Ok(decoded) => decoded,
        Err(_) => serde_json::Value::String(trimmed.to_owned()),
    }
}


/// Whether a table exists in the current database.
async fn table_exists(table: &str) -> laravel::Result<bool> {
    let schema_filter = if is_postgres() {
        laravel::db::raw!("current_schema()")
    } else {
        laravel::db::raw!("DATABASE()")
    };
    let count = laravel::db::table("information_schema.tables")
        .filter(laravel::db::col("table_schema").eq(schema_filter))
        .filter(laravel::db::col("table_name").eq(table))
        .count()
        .await?;

    Ok(count > 0)
}

fn is_postgres() -> bool {
    laravel::db::default_connection()
        .map(|connection| connection.driver() == laravel::db::Driver::Postgres)
        .unwrap_or(false)
}

fn parse_log_date_bound(value: &str, is_end: bool) -> Option<laravel::time::Timestamp> {
    let value = value.trim();
    let candidate = if value.contains(':') {
        value.replace(' ', "T")
    } else {
        let time = if is_end { "23:59:59" } else { "00:00:00" };
        format!("{value}T{time}")
    };

    for format in ["%Y-%m-%dT%H:%M:%S", "%Y-%m-%dT%H:%M", "%Y-%m-%dT%H:%M:%S%.f"] {
        if let Ok(date_time) = jiff::civil::DateTime::strptime(format, &candidate) {
            let zoned = date_time
                .to_zoned_datetime(crate::support::FormatHelper::app_timezone())
                .ok()?;
            return Some(zoned.timestamp());
        }
    }

    value.parse::<jiff::Timestamp>().ok()
}
