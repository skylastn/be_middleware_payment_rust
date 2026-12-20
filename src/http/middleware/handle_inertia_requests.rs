//! Shares data with every Inertia page.

use laravel::http::Request;
use laravel::inertia;
use laravel::inertia::Props;

pub struct HandleInertiaRequests;

impl inertia::Middleware for HandleInertiaRequests {
    async fn share(&self, _request: &Request) -> laravel::Result<Props> {
        Ok(inertia::props! {})
    }
}
