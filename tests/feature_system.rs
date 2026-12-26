//! System, routing, support, smoke, and UAT feature tests grouped under `tests/feature/system/`.

#[path = "common/mod.rs"]
mod common;

#[path = "feature/system/dashboard.rs"]
mod dashboard;
#[path = "feature/system/internal_tools.rs"]
mod internal_tools;
#[path = "feature/system/live_gateway.rs"]
mod live_gateway;
#[path = "feature/system/malformed_payloads.rs"]
mod malformed_payloads;
#[path = "feature/system/route_middleware_parity.rs"]
mod route_middleware_parity;
#[path = "feature/system/route_probe.rs"]
mod route_probe;
#[path = "feature/system/smoke.rs"]
mod smoke;
#[path = "feature/system/support.rs"]
mod support;
#[path = "feature/system/uat.rs"]
mod uat;
#[path = "feature/system/web_shell.rs"]
mod web_shell;
