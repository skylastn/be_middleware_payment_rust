//! Console commands (`app/Console/Commands/`).

use laravel::console::{Console, clap};

/// Delete backoffice tokens that expired more than an hour ago.
///
/// Replaces the PHP app's scheduled `sanctum:prune-expired --hours=1`.
#[derive(clap::Parser)]
#[command(name = "tokens:prune")]
pub struct PruneExpiredTokens {
    /// Hours a token is kept after it expires.
    #[arg(long, default_value_t = 1)]
    pub hours: i64,
}

#[laravel::console::command]
impl PruneExpiredTokens {
    async fn handle(self, console: &mut Console) -> laravel::Result<()> {
        let deleted = super::prune_expired_tokens(self.hours).await?;
        console.line(format!("Pruned {deleted} expired token(s)."));

        Ok(())
    }
}
