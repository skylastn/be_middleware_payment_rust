//! Stateless API routes, served under `/api`.
//!
//! Mirrors `routes/api.php`: client checkout, merchant server-to-server,
//! webhooks, and the admin backoffice.

use laravel::http::middleware::Throttle;
use laravel::prelude::*;

use crate::auth::{Authenticate, SanctumGuard};
use crate::http::handlers::{
    admin_auth, bank_agi, callback, client_payment, order, paprika_callback, internal_tools, payment_discovery,
    payout, payout_create, uat,
};

pub fn routes(route: &mut Router) {
    route.get("/version", version);

    // Every API route shares the `api` throttle: 120 a minute, and 600 for
    // webhooks, which arrive in bursts.
    route
        .middleware(Throttle::per_minute(120).bucket("api"))
        .group(|route| {
            // Public project branding (used by the login/preloader shell).
            route.get("/branding", crate::http::controllers::admin::branding_controller::public_show);

            // Payment discovery.
            route.get("/payment/getPaymentCategory", payment_discovery::get_payment_category);
            route.get("/payment/getPaymentMethod", payment_discovery::get_payment_method);
            route.get("/payment/getDetailPaymentMethod", payment_discovery::get_detail_payment_method);
            route.get("/payment/category/{id}", payment_discovery::show_payment_category);
            route.get("/payment/method/{id}", payment_discovery::show_payment_method);

            // Client checkout, authenticated by a single-use Redis token.
            route
                .prefix("/client")
                .middleware(crate::http::middleware::AuthenticateClientPaymentToken)
                .group(|route| {
                    route.get("/order/detail", client_payment::order_detail);
                    route.get("/order/checkOrderStatus", client_payment::check_order_status);
                    route.post("/order/createPayment", client_payment::create_payment);
                    route.get("/payment/getPaymentCategory", client_payment::get_payment_category);
                    route.get("/payment/getPaymentMethod", client_payment::get_payment_method);
                    route.get("/payment/getDetailPaymentMethod", client_payment::get_detail_payment_method);
                });

            // Merchant server-to-server API, authenticated by the project token.
            route
                .prefix("/order")
                .middleware(crate::http::middleware::AuthenticateProjectToken)
                .group(|route| {
                    route.get("/", order::index);
                    route.get("/summary", order::summary);
                    route.get("/detail", order::detail);
                    route.get("/checkOrderStatus", order::check_order_status);
                    route.post("/create", order::store);
                    route.post("/stripe/confirm", order::confirm_stripe);
                    route.post("/set-success", order::set_success);
                });

            // Repository detail on the non-admin prefix, kept for existing
            // clients. Admin-only, because the response holds credentials.
            route
                .prefix("/payment-repositories")
                .middleware(Authenticate::via::<SanctumGuard>())
                .middleware(crate::http::middleware::EnsureAdminRole)
                .group(|route| {
                    route.get("/{id}", crate::http::controllers::admin::payment_repository_controller::show_repository);
                    route.put("/{id}", crate::http::controllers::admin::payment_repository_controller::update_repository);
                });

            route
                .prefix("/payment")
                .middleware(crate::http::middleware::AuthenticateProjectToken)
                .group(|route| {
                    route.post("/createPayment", crate::http::controllers::admin::payment_controller::create_payment);
                });

            route
                .prefix("/payout")
                .middleware(crate::http::middleware::AuthenticateProjectToken)
                .group(|route| {
                    route.post("/create", payout_create::create);
                });

            // Gateway callbacks. They arrive in bursts, so they get their own,
            // larger throttle bucket (600 a minute) as in the PHP app.
            route
                .prefix("/callback")
                .middleware(Throttle::per_minute(600).bucket("webhook"))
                .group(|route| {
                    route.post("/spnpay", callback::callback_spnpay);
                    route.post("/duitku", callback::callback_duitku);
                    route.post("/stripe", callback::callback_stripe);
                    route.post("/payout/stripe", payout::callback_payout_stripe);
                    route.post("/midtrans", callback::callback_midtrans);
                    route.post("/xendit", callback::callback_xendit);
                    route.post("/paprika", callback::callback_paprika);
                    route.get("/test", callback::callback_test);
                    route.post("/test", callback::callback_test);
                });

            route
                .prefix("/bank/agi")
                .middleware(Throttle::per_minute(600).bucket("webhook"))
                .group(|route| {
                    route.post("/access-token", bank_agi::access_token);
                    route.post("/notify-va", bank_agi::notify_va);
                    route.post("/notify-qris", bank_agi::notify_qris);
                });

            route
                .prefix("/paprika")
                .middleware(Throttle::per_minute(600).bucket("webhook"))
                .group(|route| {
                    route.post("/callback", paprika_callback::callback_paprika);
                    route.post("/snap/v1.0/access-token/b2b", payout::paprika_access_token);
                    route.post("/webhook", paprika_callback::webhook_paprika);
                });

            // The signed-in account (Sanctum's built-in route).
            route
                .middleware(Authenticate::via::<SanctumGuard>())
                .group(|route| {
                    route.get("/user", crate::http::controllers::admin::user_controller::current_user);
                });

            // Admin OTP login (rate-limited: 10 OTP requests / min, 10 verify attempts / min).
            route
                .middleware(Throttle::per_minute(10).bucket("otp"))
                .group(|route| {
                    route.post("/login/request-otp", admin_auth::request_otp);
                    route.post("/login/verify-otp", admin_auth::verify_otp);
                    route.post("/auth/google/exchange", admin_auth::google_exchange);
                    route.get("/auth/google/redirect", admin_auth::google_redirect);
                    route.get("/auth/google/callback", admin_auth::google_callback);
                });
            route.get("/auth/google/config", admin_auth::google_config);

            // UAT tools, gated by the `uat` resource.
            route
                .middleware(Authenticate::via::<SanctumGuard>())
                .middleware(crate::http::middleware::EnsureResourceAccess::read(
                    crate::enums::AccessResource::Uat,
                ))
                .prefix("/uat")
                .group(|route| {
                    route.get("/gateways/{gateway}/repositories", uat::repositories);
                    route.get("/orders", uat::list_orders);
                    route
                        .middleware(crate::http::middleware::EnsureResourceAccess::write(
                            crate::enums::AccessResource::Uat,
                        ))
                        .group(|route| {
                            route.post("/bank-agi/generate-qr", uat::generate_qr);
                            route.post("/bank-agi/query-status", uat::query_status);
                            route.post("/bank-agi/notify", uat::notify_qris);
                            route.post("/bank-agi/probe", uat::probe_bank);
                        });
                });

            // Internal operator endpoints, inside the token-authenticated group.
            route
                .middleware(Authenticate::via::<SanctumGuard>())
                .group(|route| {
                    route
                        .prefix("/other")
                        .middleware(crate::http::middleware::EnsureAdminRole)
                        .group(|route| {
                            route.post("/duitkuEncrpyt", internal_tools::duitku_encrypt);
                            route.get("/duitkuPaymentSync", internal_tools::duitku_payment_sync);
                        });
                    route
                        .prefix("/test")
                        .middleware(crate::http::middleware::EnsureAdminRole)
                        .group(|route| {
                            route.get("/queue", internal_tools::test_queue);
                            route.post("/queue", internal_tools::test_queue);
                        });
                });

            // Backoffice, protected by a Sanctum-compatible bearer token.
            route
                .prefix("/admin")
                .middleware(Authenticate::via::<SanctumGuard>())
                .group(|route| {
                    route.get("/me", admin_auth::me);
                    route.post("/logout", admin_auth::logout);

                    // Payment resources, gated by the `access` middleware.
                    route
                        .prefix("/payment-categories")
                        .middleware(crate::http::middleware::EnsureResourceAccess::read(
                            crate::enums::AccessResource::PaymentCategory,
                        ))
                        .group(|route| {
                            route.get("/", crate::http::controllers::admin::payment_category_controller::list_categories);
                            route.get("/{id}", crate::http::controllers::admin::payment_category_controller::show_category);
                            route
                                .middleware(crate::http::middleware::EnsureAdminRole)
                                .group(|route| {
                                    route.post("/create", crate::http::controllers::admin::payment_category_controller::create_category);
                                    route.put("/{id}", crate::http::controllers::admin::payment_category_controller::update_category);
                                    route.delete("/{id}", crate::http::controllers::admin::payment_category_controller::delete_category);
                                });
                        });

                    route
                        .prefix("/payment-methods")
                        .middleware(crate::http::middleware::EnsureResourceAccess::read(
                            crate::enums::AccessResource::PaymentMethod,
                        ))
                        .group(|route| {
                            route.get("/", crate::http::controllers::admin::payment_method_controller::list_methods);
                            route.get("/{id}", crate::http::controllers::admin::payment_method_controller::show_method);
                            route
                                .middleware(crate::http::middleware::EnsureAdminRole)
                                .group(|route| {
                                    route.post("/create", crate::http::controllers::admin::payment_method_controller::create_method);
                                    route.put("/{id}", crate::http::controllers::admin::payment_method_controller::update_method);
                                    route.post("/{id}/toggle", crate::http::controllers::admin::payment_method_controller::toggle_method);
                                    route.patch("/{id}/toggle", crate::http::controllers::admin::payment_method_controller::toggle_method);
                                    route.delete("/{id}", crate::http::controllers::admin::payment_method_controller::delete_method);
                                });
                        });

                    route
                        .middleware(crate::http::middleware::EnsureResourceAccess::read(
                            crate::enums::AccessResource::Dashboard,
                        ))
                        .group(|route| {
                            route.get("/dashboard", crate::http::controllers::admin::dashboard_controller::dashboard);
                        });
                    route
                        .middleware(crate::http::middleware::EnsureAdminRole)
                        .group(|route| {
                            route.get("/gateway-history", crate::http::controllers::admin::gateway_history_controller::gateway_history);
                        });

                    // Access roles and users: admins only, as the PHP routes.
                    route
                        .prefix("/access-roles")
                        .middleware(crate::http::middleware::EnsureAdminRole)
                        .group(|route| {
                            route.get("/", crate::http::controllers::admin::access_role_controller::roles_index);
                            route.get("/options", crate::http::controllers::admin::access_role_controller::roles_options);
                            route.get("/{id}", crate::http::controllers::admin::access_role_controller::roles_show);
                            route.post("/create", crate::http::controllers::admin::access_role_controller::roles_store);
                            route.put("/{id}", crate::http::controllers::admin::access_role_controller::roles_update);
                            route.delete("/{id}", crate::http::controllers::admin::access_role_controller::roles_delete);
                        });

                    route
                        .prefix("/users")
                        .middleware(crate::http::middleware::EnsureAdminRole)
                        .group(|route| {
                            route.get("/", crate::http::controllers::admin::user_controller::users_index);
                            route.get("/{id}", crate::http::controllers::admin::user_controller::users_show);
                            route.post("/create", crate::http::controllers::admin::user_controller::users_store);
                            route.put("/{id}", crate::http::controllers::admin::user_controller::users_update);
                            route.delete("/{id}", crate::http::controllers::admin::user_controller::users_delete);
                        });

                    // Orders, as the backoffice sees them.
                    route
                        .prefix("/orders")
                        .middleware(crate::http::middleware::EnsureResourceAccess::read(
                            crate::enums::AccessResource::Order,
                        ))
                        .group(|route| {
                            route.get("/", order::admin_index);
                            route.get("/summary", order::admin_summary);
                            route.get("/{id}", order::admin_show);
                            route
                                .middleware(crate::http::middleware::EnsureResourceAccess::write(
                                    crate::enums::AccessResource::Order,
                                ))
                                .group(|route| {
                                    route.post("/{id}/resend-callback", order::admin_resend_callback);
                                    route.post("/{id}/set-success", order::admin_set_success);
                                });
                        });

                    // Project management, and each project's own log table.
                    route
                        .prefix("/projects")
                        .middleware(crate::http::middleware::EnsureResourceAccess::read(
                            crate::enums::AccessResource::Project,
                        ))
                        .group(|route| {
                            route.get("/", crate::http::controllers::admin::project_controller::index);
                            route.get("/{id}", crate::http::controllers::admin::project_controller::show);
                            route
                                .middleware(crate::http::middleware::EnsureResourceAccess::read(
                                    crate::enums::AccessResource::Log,
                                ))
                                .group(|route| {
                                    route.get("/{id}/logs", crate::http::controllers::admin::project_log_controller::logs);
                                    route.get("/{id}/log-keys", crate::http::controllers::admin::project_log_controller::log_keys);
                                });
                            route
                                .middleware(crate::http::middleware::EnsureResourceAccess::write(
                                    crate::enums::AccessResource::Log,
                                ))
                                .group(|route| {
                                    route.delete("/{id}/logs", crate::http::controllers::admin::project_log_controller::clear_logs);
                                });
                            route
                                .middleware(crate::http::middleware::EnsureAdminRole)
                                .group(|route| {
                                    route.post("/create", crate::http::controllers::admin::project_controller::store);
                                    route.put("/{id}", crate::http::controllers::admin::project_controller::update);
                                    route.delete("/{id}", crate::http::controllers::admin::project_controller::destroy);
                                    route.post("/sync-missing-log", crate::http::controllers::admin::project_log_controller::sync_missing_log);
                                });
                        });

                    // Configuration resources: gateways and settings, then repositories.
                    route
                        .prefix("/payment-gateways")
                        .middleware(crate::http::middleware::EnsureResourceAccess::read(
                            crate::enums::AccessResource::PaymentGateway,
                        ))
                        .group(|route| {
                            route.get("/", crate::http::controllers::admin::payment_gateway_controller::list_gateways);
                            route.get("/{id}", crate::http::controllers::admin::payment_gateway_controller::show_gateway);
                            route
                                .middleware(crate::http::middleware::EnsureAdminRole)
                                .group(|route| {
                                    route.post("/create", crate::http::controllers::admin::payment_gateway_controller::create_gateway);
                                    route.put("/{id}", crate::http::controllers::admin::payment_gateway_controller::update_gateway);
                                    route.delete("/{id}", crate::http::controllers::admin::payment_gateway_controller::delete_gateway);
                                });
                        });

                    route
                        .prefix("/payment-repositories")
                        .middleware(crate::http::middleware::EnsureResourceAccess::read(
                            crate::enums::AccessResource::Repository,
                        ))
                        .group(|route| {
                            route.get("/", crate::http::controllers::admin::payment_repository_controller::list_repositories);
                            route.get("/{id}", crate::http::controllers::admin::payment_repository_controller::show_repository);
                            route
                                .middleware(crate::http::middleware::EnsureResourceAccess::write(
                                    crate::enums::AccessResource::Repository,
                                ))
                                .group(|route| {
                                    route.post("/{id}/test-order", crate::http::controllers::admin::payment_repository_controller::test_order);
                                });
                            route
                                .middleware(crate::http::middleware::EnsureAdminRole)
                                .group(|route| {
                                    route.post("/create", crate::http::controllers::admin::payment_repository_controller::create_repository);
                                    route.put("/{id}", crate::http::controllers::admin::payment_repository_controller::update_repository);
                                    route.delete("/{id}", crate::http::controllers::admin::payment_repository_controller::delete_repository);
                                });
                        });

                    route
                        .prefix("/settings")
                        .middleware(crate::http::middleware::EnsureResourceAccess::read(
                            crate::enums::AccessResource::Setting,
                        ))
                        .group(|route| {
                            route.get("/", crate::http::controllers::admin::setting_controller::list_settings);
                            route.get("/{id}", crate::http::controllers::admin::setting_controller::show_setting);
                            route
                                .middleware(crate::http::middleware::EnsureAdminRole)
                                .group(|route| {
                                    route.post("/create", crate::http::controllers::admin::setting_controller::create_setting);
                                    route.put("/{id}", crate::http::controllers::admin::setting_controller::update_setting);
                                    route.delete("/{id}", crate::http::controllers::admin::setting_controller::delete_setting);
                                });
                        });

                    route
                        .prefix("/branding")
                        .middleware(crate::http::middleware::EnsureAdminRole)
                        .group(|route| {
                            route.get("/", crate::http::controllers::admin::branding_controller::show);
                            route.post("/", crate::http::controllers::admin::branding_controller::update);
                            route.put("/", crate::http::controllers::admin::branding_controller::update);
                            route.delete("/reset", crate::http::controllers::admin::branding_controller::reset);
                        });

                    // Queue monitor: admins only, as the PHP routes.
                    route
                        .prefix("/queue")
                        .middleware(crate::http::middleware::EnsureAdminRole)
                        .group(|route| {
                            route.get("/overview", crate::http::controllers::admin::queue_controller::overview);
                            route.get("/active-jobs", crate::http::controllers::admin::queue_controller::active_jobs);
                            route.get("/failed-jobs", crate::http::controllers::admin::queue_controller::failed_jobs);
                            route.post("/failed-jobs/retry-all", crate::http::controllers::admin::queue_controller::retry_all_failed_jobs);
                            route.post("/failed-jobs/{id}/retry", crate::http::controllers::admin::queue_controller::retry_failed_job);
                            route.delete("/failed-jobs/flush", crate::http::controllers::admin::queue_controller::flush_failed_jobs);
                            route.delete("/failed-jobs/{id}", crate::http::controllers::admin::queue_controller::forget_failed_job);
                            route.post("/test-dispatch", crate::http::controllers::admin::queue_controller::test_dispatch);
                        });
                });
        });
}

async fn version() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "name": "middleware-payment",
        "version": env!("CARGO_PKG_VERSION"),
        "runtime": "rust",
    }))
}
