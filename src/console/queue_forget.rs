//! `queue:forget` over the PHP `failed_jobs` table.

use laravel::console::{Console, clap};

use crate::services::system::QueueMonitorService;

/// Delete a failed queue job.
#[derive(clap::Parser)]
#[command(name = "queue:forget")]
pub struct QueueForget {
    /// The failed job's UUID or numeric ID.
    #[arg(value_name = "ID")]
    pub id: String,
}

#[laravel::console::command]
impl QueueForget {
    async fn handle(self, console: &mut Console) -> laravel::Result<u8> {
        QueueMonitorService::forget_failed_job(&self.id).await?;
        console.success(format!("Failed job `{}` deleted.", self.id));

        Ok(0)
    }
}
