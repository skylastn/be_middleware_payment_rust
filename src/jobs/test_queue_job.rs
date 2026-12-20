//! A job that only proves the queue works (`TestQueueJob`).

use laravel::queue::{Queueable, job};

/// Write a message to the log, so a worker run is visible.
#[derive(Queueable)]
pub struct TestQueueJob {
    pub message: String,
}

#[job(tries = 3, backoff = 5.seconds())]
impl TestQueueJob {
    async fn handle(self) -> laravel::Result<()> {
        tracing::info!(message = %self.message, "Test queue job executed");

        Ok(())
    }
}
