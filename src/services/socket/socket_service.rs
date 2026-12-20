//! Realtime notifications (`MiddlewareSocketService` + `SocketNetworkService`).
//!
//! The socket service is optional: when `SOCKET_API_URL` is unset, notifications
//! are skipped and logged, exactly as the PHP service does.

use laravel::redis::Commands;

use crate::config::services::Services;
use crate::models::Order;

pub struct SocketService;

impl SocketService {
    /// Notify the realtime service that an order changed, as
    /// `NotificationService::sendNotification`.
    pub async fn send_order_notification(reference: &str) -> laravel::Result<()> {
        let socket_url = laravel::config().section::<Services>().socket_api_url.clone();
        let Some(socket_url) = socket_url.filter(|url| !url.is_empty()) else {
            tracing::info!(reference, "SOCKET_API_URL not configured, skipping socket notification");

            return Ok(());
        };

        let order = Order::query()
            .filter(Order::reference.eq(reference))
            .order_by(Order::id.desc())
            .first()
            .await?;

        let body = serde_json::json!({
            "type": "order",
            "data": order,
        });

        let url = format!("{}/api/payment/notification", socket_url.trim_end_matches('/'));

        Self::send(&url, &body).await
    }

    /// POST a JSON body to the socket service and decode its answer.
    pub async fn send(url: &str, body: &serde_json::Value) -> laravel::Result<()> {
        let response = laravel::http::client::post(url)
            .header("Accept", "application/json")
            .json(body)
            .send()
            .await
            .map_err(|error| laravel::Error::msg(format!("socket request failed: {error}")))?;

        let status = response.status();
        if status != laravel::http::StatusCode::OK && status != laravel::http::StatusCode::CREATED {
            let answer = response.text().to_string();
            tracing::info!(url, %status, response = %answer, "SocketNetworkService: Error sendNotif");

            return Err(laravel::Error::msg("error sendNotif to socket service"));
        }

        Ok(())
    }

    /// Store a value under a key, for services that cache tokens in Redis.
    pub async fn cache_token(key: &str, value: &str, ttl_seconds: u64) -> laravel::Result<()> {
        laravel::redis::connection("default")?
            .set_ex(key, value, ttl_seconds)
            .await?;

        Ok(())
    }
}
