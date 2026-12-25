//! `AuthenticateClientPaymentToken` (`app/Http/Middleware/AuthenticateClientPaymentToken.php`).


/// Authenticates a checkout client by the single-use token in its `Token`
/// header (`AuthenticateClientPaymentToken`).
///
/// The token is a Redis entry created when an order is made; it names the
/// project and the reference it was issued for, so a token cannot read another
/// order.
pub struct AuthenticateClientPaymentToken;

impl laravel::http::Middleware for AuthenticateClientPaymentToken {
    async fn handle(
        &self,
        mut request: laravel::http::Request,
        next: laravel::http::Next,
    ) -> laravel::Result<laravel::http::Response> {
        use laravel::prelude::IntoResponse as _;

        let Some(token) = request.header("Token").map(str::to_owned) else {
            return Ok(crate::support::ApiResponse::failed_simple(
                serde_json::json!("Unauthorized: Missing Token header"),
                "Unauthorized",
                401,
            )
            .into_response());
        };

        let stored = crate::services::RedisService::get_payment_token(&token).await?;
        let Some(stored) = stored.filter(|stored| {
            stored.get("project_id").is_some_and(|id| !id.is_null())
        }) else {
            return Ok(crate::support::ApiResponse::failed_simple(
                serde_json::json!("Token expired or invalid"),
                "Unauthorized",
                401,
            )
            .into_response());
        };

        // A token issued for one order cannot read or pay for another (check
        // both the query string and request body, matching PHP's middleware).
        // Middleware must call `load_input` before `request.content()` is set.
        let query_reference = request
            .uri()
            .query()
            .and_then(|query| {
                url::form_urlencoded::parse(query.as_bytes())
                    .find(|(key, _)| key == "reference")
                    .map(|(_, value)| value.into_owned())
            })
            .filter(|reference| !reference.is_empty());

        let reference = if query_reference.is_some() {
            query_reference
        } else if !matches!(request.method().as_str(), "GET" | "HEAD") {
            request.load_input().await?;
            request
                .content()
                .and_then(|bytes| {
                    serde_json::from_slice::<serde_json::Value>(bytes)
                        .ok()
                        .and_then(|body| {
                            body.get("reference")
                                .and_then(serde_json::Value::as_str)
                                .map(str::to_owned)
                        })
                        .or_else(|| {
                            url::form_urlencoded::parse(bytes)
                                .find(|(key, _)| key == "reference")
                                .map(|(_, value)| value.into_owned())
                        })
                })
                .filter(|reference| !reference.is_empty())
        } else {
            None
        };
        let token_reference = stored.get("reference").and_then(serde_json::Value::as_str).unwrap_or_default();
        if let Some(reference) = reference
            && !token_reference.is_empty()
            && token_reference != reference
        {
            return Ok(crate::support::ApiResponse::failed_simple(
                serde_json::json!("Token reference mismatch"),
                "Forbidden",
                403,
            )
            .into_response());
        }

        let project_id = stored.get("project_id").and_then(serde_json::Value::as_i64).unwrap_or_default();
        let Some(project) = crate::models::Project::find(project_id).await? else {
            return Ok(crate::support::ApiResponse::failed_simple(
                serde_json::json!("Project not found"),
                "Unauthorized",
                401,
            )
            .into_response());
        };

        request.extensions_mut().insert(project);

        Ok(next.run(request).await)
    }
}
