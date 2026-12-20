//! `queue:failed` over the PHP `failed_jobs` table (`failed_jobs` uses
//! `uuid` / `exception` columns, not the framework's `job_id` / `error`).

use laravel::console::{Console, clap};
use laravel::db;

use crate::services::system::QueueMonitorService;

/// List failed queue jobs.
#[derive(clap::Parser)]
#[command(name = "queue:failed")]
pub struct QueueFailed;

#[laravel::console::command]
impl QueueFailed {
    async fn handle(self, console: &mut Console) -> laravel::Result<()> {
        let rows = QueueMonitorService::failed_jobs(None, 100, 1).await?;
        if rows.is_empty() {
            console.info("No failed jobs found.");
            return Ok(());
        }

        for row in rows {
            console.line(format!(
                "{}  {}:{}  {}  {}",
                row.id,
                row.connection,
                row.queue,
                row.name,
                row.failed_at.unwrap_or_default()
            ));
        }

        let total = db::table("failed_jobs").count().await?;
        console.new_line();
        console.success(format!("{total} failed job(s)."));

        Ok(())
    }
}
