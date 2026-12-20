//! `queue:retry` over the PHP `failed_jobs` table.

use laravel::console::{Console, clap};

use crate::services::system::QueueMonitorService;

/// Retry failed queue jobs.
#[derive(clap::Parser)]
#[command(name = "queue:retry")]
pub struct QueueRetry {
    /// The failed jobs' UUIDs or numeric IDs, or `all`.
    #[arg(required = true, value_name = "ID")]
    pub ids: Vec<String>,
}

#[laravel::console::command]
impl QueueRetry {
    async fn handle(self, console: &mut Console) -> laravel::Result<u8> {
        let mut failing = false;
        for id in &self.ids {
            match QueueMonitorService::retry_failed_job(id).await {
                Ok(()) => console.success(format!("Failed job `{id}` retried.")),
                Err(error) => {
                    console.error(format!("failed job `{id}` couldn't be retried: {error}"));
                    failing = true;
                }
            }
        }

        Ok(u8::from(failing))
    }
}
