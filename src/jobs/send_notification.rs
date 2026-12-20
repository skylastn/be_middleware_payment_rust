//! Push an order notification to the socket service (`SendNotificationJob`).

use laravel::queue::{Queueable, job};

use crate::services::SocketService;

/// Tell the realtime service that an order changed.
#[derive(Queueable)]
pub struct SendNotificationJob {
    pub reference: String,
}

#[job(tries = 3, backoff = 5.seconds())]
impl SendNotificationJob {
    async fn handle(self) -> laravel::Result<()> {
        SocketService::send_order_notification(&self.reference).await
    }
}
