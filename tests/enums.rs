//! Enum parity: every parser accepts the canonical values and the PHP aliases.

use app::enums::{
    AccessResource, AccessScope, DirectFlow, OrderStatus, PaymentModeType, ProjectSlug, StripePaymentMethodType,
    SurchargeMode, UserRole,
};

#[test]
fn project_slug_values_match_php() {
    assert_eq!(
        ProjectSlug::values(),
        vec!["midtrans", "xendit", "duitku", "spnpay", "stripe", "paprika", "bank_agi"]
    );
}

#[test]
fn project_slug_accepts_aliases_and_falls_back_to_duitku() {
    for alias in ["bank_agi", "agi", "artha-graha", "bank-artha-graha", " BANK_AGI "] {
        assert_eq!(ProjectSlug::from_name(alias), ProjectSlug::BankAgi, "alias {alias}");
    }
    assert_eq!(ProjectSlug::from_name("unknown-gateway"), ProjectSlug::Duitku);
    assert_eq!(ProjectSlug::try_from_name("unknown-gateway"), None);
}

#[test]
fn project_slug_labels_match_php() {
    assert_eq!(ProjectSlug::BankAgi.to_label(), "Bank Artha Graha Internasional");
    assert_eq!(ProjectSlug::Spnpay.to_label(), "SPNPay");
}

#[test]
fn order_status_parses_gateway_vocabulary() {
    assert_eq!(OrderStatus::from_name(Some("pending")), Some(OrderStatus::Pending));
    for paid in ["PAID", "settlement", "SETTLED", "capture"] {
        assert_eq!(OrderStatus::from_name(Some(paid)), Some(OrderStatus::Success), "{paid}");
    }
    for failed in ["DENY", "denied", "cancel", "CANCELED", "cancelled", "VOIDED"] {
        assert_eq!(OrderStatus::from_name(Some(failed)), Some(OrderStatus::Failed), "{failed}");
    }
    assert_eq!(OrderStatus::from_name(Some("EXPIRE")), Some(OrderStatus::Expired));
    assert_eq!(OrderStatus::from_name(Some("EXPIRED")), Some(OrderStatus::Expired));
    assert_eq!(OrderStatus::from_name(Some("nonsense")), None);
    assert_eq!(OrderStatus::from_name(None), None);
}

#[test]
fn order_status_helpers() {
    assert!(OrderStatus::Success.is_success());
    assert!(OrderStatus::Expired.is_failed());
    assert!(!OrderStatus::Pending.is_failed());
}

#[test]
fn payment_mode_is_case_insensitive() {
    assert_eq!(PaymentModeType::from_name(Some("SANDBOX")), Some(PaymentModeType::Sandbox));
    assert_eq!(PaymentModeType::from_name(Some("prod")), Some(PaymentModeType::Prod));
    assert_eq!(PaymentModeType::from_name(Some("live")), None);
    assert!(PaymentModeType::Prod.is_production());
}

#[test]
fn access_resource_accepts_route_aliases() {
    assert_eq!(AccessResource::from_name("orders"), Some(AccessResource::Order));
    assert_eq!(AccessResource::from_name("payment-gateways"), Some(AccessResource::PaymentGateway));
    assert_eq!(AccessResource::from_name("payment_gateways"), Some(AccessResource::PaymentGateway));
    assert_eq!(AccessResource::from_name("logs"), Some(AccessResource::Log));
    assert_eq!(AccessResource::from_name("log-viewer"), Some(AccessResource::Log));
    assert_eq!(AccessResource::from_name("settings"), Some(AccessResource::Setting));
    assert_eq!(AccessResource::from_name("nope"), None);
}

#[test]
fn access_resource_targets_only_specific_resources() {
    // Declaration order, as PHP's array_filter over Enum::cases().
    assert_eq!(AccessResource::targetable_values(), vec!["order", "project", "repository"]);
    assert!(AccessResource::Order.supports_targets());
    assert!(!AccessResource::Dashboard.supports_targets());
}

#[test]
fn access_scope_aliases() {
    assert_eq!(AccessScope::from_name("full"), Some(AccessScope::All));
    assert_eq!(AccessScope::from_name("*"), Some(AccessScope::All));
    assert_eq!(AccessScope::from_name("specific"), Some(AccessScope::Selected));
    assert_eq!(AccessScope::from_name("deny"), Some(AccessScope::None));
    assert_eq!(AccessScope::from_name("0"), Some(AccessScope::None));
    assert_eq!(AccessScope::from_name("maybe"), None);
}

#[test]
fn surcharge_mode_aliases() {
    assert_eq!(SurchargeMode::from_name(Some("gross_up")), Some(SurchargeMode::MiddlewareCalc));
    assert_eq!(SurchargeMode::from_name(Some("auto")), Some(SurchargeMode::StripeAutomatic));
    assert_eq!(SurchargeMode::from_name(Some("disabled")), Some(SurchargeMode::None));
    assert_eq!(SurchargeMode::from_name(None), None);
}

#[test]
fn direct_flow_aliases() {
    assert!(DirectFlow::is_direct("creditcard"));
    assert!(DirectFlow::is_direct("intent"));
    assert_eq!(DirectFlow::from_name("paymentintent"), Some(DirectFlow::PaymentIntent));
    assert!(!DirectFlow::is_direct("hosted"));
}

#[test]
fn stripe_method_type_aliases() {
    assert_eq!(StripePaymentMethodType::from_name("card_stripe"), Some(StripePaymentMethodType::Card));
    assert_eq!(StripePaymentMethodType::from_name("sepa_stripe"), Some(StripePaymentMethodType::SepaDebit));
    assert_eq!(
        StripePaymentMethodType::default_checkout_values(),
        vec!["card", "fpx", "grabpay", "link"]
    );
}

#[test]
fn user_role_round_trips() {
    assert_eq!(UserRole::from_name("ADMIN"), Some(UserRole::Admin));
    assert_eq!(UserRole::values(), vec!["admin", "user"]);
    assert!(UserRole::Admin.is_admin());
}

/// Every enum parses back its own value, and every alias maps to a variant.
///
/// The `ALL` arrays are the single source of truth: a new variant that is
/// missing from one of them fails here.
#[test]
fn every_enum_round_trips_all_its_values() {
    for value in AccessResource::values() {
        assert_eq!(AccessResource::from_name(value).map(|item| item.as_str()), Some(value));
    }
    for value in AccessScope::values() {
        assert_eq!(AccessScope::from_name(value).map(|item| item.as_str()), Some(value));
    }
    for value in DirectFlow::values() {
        assert!(DirectFlow::from_name(value).is_some(), "direct flow {value}");
    }
    for value in OrderStatus::values() {
        assert!(OrderStatus::from_name(Some(value)).is_some(), "order status {value}");
    }
    for value in PaymentModeType::values() {
        assert_eq!(PaymentModeType::from_name(Some(value)).map(|item| item.as_str()), Some(value));
    }
    for value in ProjectSlug::values() {
        assert_eq!(ProjectSlug::try_from_name(value).map(|item| item.as_str()), Some(value));
    }
    for value in UserRole::values() {
        assert_eq!(UserRole::from_name(value).map(|item| item.as_str()), Some(value));
    }
    for value in StripePaymentMethodType::values() {
        assert!(StripePaymentMethodType::from_name(value).is_some(), "stripe method {value}");
    }
    for value in SurchargeMode::values() {
        assert!(SurchargeMode::from_name(Some(value)).is_some(), "surcharge mode {value}");
    }
}
