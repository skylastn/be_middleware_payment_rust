//! Persist an AGI callback outside the HTTP request (`ProcessAgiCallbackJob`).
//!
//! The PHP app hands the order update and its history to this job after the
//! response is sent, so the bank doesn't wait on row locks. The constructor
//! fields match PHP's: the raw callback body, the order id, and the mapped
//! order status.

use laravel::queue::{Queueable, job};

use crate::enums::OrderStatus;
use crate::models::Order;
use crate::services::payment::callback_service::CallbackService;
use crate::services::payment::order_service::OrderService;

#[derive(Queueable)]
pub struct ProcessAgiCallbackJob {
    pub raw_body: String,
    pub order_id: String,
    pub status: OrderStatus,
}

#[job(tries = 5, backoff = [2.seconds(), 5.seconds(), 10.seconds(), 30.seconds()])]
impl ProcessAgiCallbackJob {
    async fn handle(self) -> laravel::Result<()> {
        let connection = laravel::db::default_connection()?;

        connection
            .transaction_with_attempts(3, async |_connection| {
                let Some(mut order) = Order::query()
                    .filter(Order::id.eq(self.order_id.clone()))
                    .lock_for_update()
                    .first()
                    .await?
                else {
                    return Ok(());
                };

                let previous_status = order.status;
                if should_ignore_status_transition(previous_status, Some(self.status)) {
                    return Ok(());
                }

                laravel::model::update!(order {
                    status: Some(self.status),
                    callback: Some(self.raw_body.clone()),
                })
                .await?;

                let payload: serde_json::Value = serde_json::from_str(&self.raw_body)
                    .unwrap_or(serde_json::Value::Null);
                OrderService::log_history(
                    &order,
                    self.status,
                    "WEBHOOK_AGI",
                    Some("AGI notification received"),
                    Some(&payload),
                    previous_status,
                )
                .await?;

                if let Some(project) = CallbackService::project_for_reference(&order.reference).await?
                    && !project.callback.is_empty()
                {
                    let params = serde_json::json!({
                        "merchantOrderId": order.merchant_order_id(),
                        "reference": order.reference,
                        "paymentCode": order.payment_method,
                        "amount": order.amount.to_string(),
                        "status": self.status.as_str(),
                        "resultCode": if self.status == OrderStatus::Success { "00" } else { "01" },
                    });
                    // PHP dispatches both after the transaction commits.
                    crate::jobs::SendMerchantCallback {
                        token: project.value.clone(),
                        params,
                        url_callback: project.callback.clone(),
                    }
                    .dispatch()
                    .await?;
                }

                crate::jobs::SendNotificationJob {
                    reference: order.reference.clone(),
                }
                .dispatch()
                .await?;

                Ok::<(), laravel::Error>(())
            })
            .await?;

        Ok(())
    }

    async fn failed(self, error: &laravel::Error) -> laravel::Result<()> {
        let payload: serde_json::Value = serde_json::from_str(&self.raw_body)
            .unwrap_or(serde_json::Value::Null);
        let context = serde_json::json!({
            "operation": "agi_callback_queue",
            "billNumber": payload.pointer("/additionalInfo/billNumber"),
        });
        crate::support::LogHelper::send_error_log(
            &error.to_string(),
            &context,
            None,
            "error_agi_callback_queue",
            "QUEUE",
        )
        .await;

        Ok(())
    }
}

/// The PHP service's `shouldIgnoreStatusTransition`, copied so the job and the
/// HTTP handler agree on which callbacks do nothing.
pub fn should_ignore_status_transition(previous: Option<OrderStatus>, next: Option<OrderStatus>) -> bool {
    previous == Some(OrderStatus::Success)
        || next.is_none()
        || next == previous
        || (next == Some(OrderStatus::Pending) && previous.is_some_and(OrderStatus::is_failed))
}
