//! Queued jobs (`app/Jobs/`).
//!
//! Each job keeps the PHP job's retry policy, so a failure behaves the same:
//! the same number of tries and the same backoff.
//!
//! A job runs on a worker: `cargo run -- queue:work`.

pub mod php;
pub mod process_agi_callback;
mod send_admin_otp_mail;
mod send_merchant_callback;
mod send_notification;
mod send_payout_callback;
mod test_queue_job;

pub use process_agi_callback::ProcessAgiCallbackJob;
pub use send_admin_otp_mail::SendAdminOtpMail;
pub use send_merchant_callback::SendMerchantCallback;
pub use send_notification::SendNotificationJob;
pub use send_payout_callback::SendPayoutCallback;
pub use test_queue_job::TestQueueJob;
