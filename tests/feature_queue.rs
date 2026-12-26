//! Queue & Redis feature tests grouped under `tests/feature/queue/`.

#[path = "common/mod.rs"]
mod common;

#[path = "feature/queue/jobs.rs"]
mod jobs;
#[path = "feature/queue/monitor.rs"]
mod monitor;
#[path = "feature/queue/redis_interop.rs"]
mod redis_interop;
#[path = "feature/queue/redis_queue_parity.rs"]
mod redis_queue_parity;
