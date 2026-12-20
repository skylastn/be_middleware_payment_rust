//! `queue:flush` over the PHP `failed_jobs` table.

use laravel::console::{Console, clap};
use laravel::db;

use crate::services::system::QueueMonitorService;

/// Delete failed queue jobs.
#[derive(clap::Parser)]
#[command(name = "queue:flush")]
pub struct QueueFlush {
    /// Only delete jobs that failed more than this many hours ago.
    #[arg(long, value_name = "HOURS")]
    pub hours: Option<i64>,
}

#[laravel::console::command]
impl QueueFlush {
    async fn handle(self, console: &mut Console) -> laravel::Result<()> {
        let deleted = match self.hours {
            None => QueueMonitorService::flush_failed_jobs().await?,
            Some(hours) => {
                let cutoff: laravel::time::Timestamp =
                    (laravel::now() - jiff::Span::new().hours(hours)).into();
                db::table("failed_jobs")
                    .filter(db::col("failed_at").lt(cutoff))
                    .delete()
                    .await?
            }
        };

        match deleted {
            0 => console.info("No failed jobs found."),
            1 => console.success("1 failed job deleted."),
            deleted => console.success(format!("{deleted} failed jobs deleted.")),
        }

        Ok(())
    }
}
