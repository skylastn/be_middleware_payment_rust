//! Console commands and the schedule.

use laravel::schedule::{self, Schedule};

pub mod prune_expired_tokens;
pub mod queue_failed;
pub mod queue_flush;
pub mod queue_forget;
pub mod queue_retry;

use crate::models::PersonalAccessToken;

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    // Prune expired backoffice tokens so `personal_access_tokens` stays
    // bounded, as the PHP app's `sanctum:prune-expired --hours=1` did.
    schedule.command("tokens:prune --hours=1").daily();
}

/// Delete tokens that expired more than an hour ago.
///
/// The PHP command keeps tokens for an hour after expiry, so a clock skew
/// between app servers never deletes a token that is still in use.
pub async fn prune_expired_tokens(grace_hours: i64) -> laravel::Result<u64> {
    let cutoff: laravel::time::Timestamp = (laravel::now() - jiff::Span::new().hours(grace_hours)).into();

    PersonalAccessToken::query()
        .filter(PersonalAccessToken::expires_at.is_not_null())
        .filter(PersonalAccessToken::expires_at.lt(cutoff))
        .delete()
        .await
}
