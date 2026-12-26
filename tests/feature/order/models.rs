//! Model parity against the real MySQL schema.
//!
//! The schema is the PHP app's, copied to the test database, so these tests
//! prove the Rust models read and write the same columns.

use app::enums::{AccessResource, AccessScope, OrderStatus, PaymentModeType};
use app::models::{AccessRole, AccessRolePermission, Order, PaymentRepository, Project};
use laravel::model::{create, update};
use laravel::testing::prelude::*;

#[laravel::test]
async fn project_round_trips(_app: Application) -> laravel::Result<()> {
    let suffix = app::support::FormatHelper::random_string(8);
    let project = create!(Project {
        name: "Rust Test",
        r#type: format!("rust-test-{suffix}"),
        key: "key-123",
        slug: "duitku",
        secure: "secure-123",
        value: format!("value-{suffix}"),
        callback: "https://example.test/callback",
    })
    .await?;

    assert!(project.id > 0);
    assert_eq!(project.slug_enum(), app::enums::ProjectSlug::Duitku);

    let id = project.id;
    let loaded = Project::find(id).await?.expect("project is stored");
    assert_eq!(loaded.value, format!("value-{suffix}"));

    let mut project = project;
    update!(project { name: "Rust Test Renamed" }).await?;
    let reloaded = Project::find(id).await?.expect("project still exists");
    assert_eq!(reloaded.name, "Rust Test Renamed");

    reloaded.delete().await?;
    assert!(Project::find(id).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn payment_repository_stores_json_credentials(_app: Application) -> laravel::Result<()> {
    let id = uuid::Uuid::new_v4().to_string();
    let gateway_id = uuid::Uuid::new_v4().to_string();

    let repository = create!(PaymentRepository {
        id: id,
        payment_gateway_id: gateway_id,
        key: Some(String::from("duitku-sandbox")),
        mode: PaymentModeType::Sandbox,
        value: serde_json::json!({"duitku_mk": "merchant", "duitku_mc": "secret"}),
    })
    .await?;

    let loaded = PaymentRepository::find(repository.id.clone())
        .await?
        .expect("repository is stored");

    assert_eq!(loaded.credential_str("duitku_mk"), Some("merchant"));
    assert_eq!(loaded.credential_str("missing"), None);

    loaded.delete().await?;

    Ok(())
}

#[laravel::test]
async fn order_uses_the_php_enums(_app: Application) -> laravel::Result<()> {
    let suffix = app::support::FormatHelper::random_string(10);
    let id = format!("{suffix}-order");

    let mut order = create!(Order {
        id: id,
        payment_repository_id: None,
        r#type: String::from("rust-test"),
        reference: format!("rust-{suffix}"),
        name: Some(String::from("Customer")),
        payment_method: Some(String::from("bcava")),
        amount: laravel::numeric::Decimal::from(15000_i64),
        expired_at: None,
        value: None,
        address: None,
        phone: None,
        status: Some(OrderStatus::Pending),
        mode: PaymentModeType::Sandbox,
        email: Some(String::from("customer@example.test")),
        request: None,
        response: None,
        callback: None,
        url: None,
        return_url: None,
        notes: None,
        gateway_reference: None,
        gateway_bill_number: None,
    })
    .await?;

    assert_eq!(order.status, Some(OrderStatus::Pending));
    assert!(!order.is_success());

    update!(order { status: OrderStatus::Success }).await?;
    let reloaded = Order::find(order.id.clone()).await?.expect("order still exists");
    assert!(reloaded.is_success());

    reloaded.delete().await?;

    Ok(())
}

#[laravel::test]
async fn access_permission_uses_enum_columns(_app: Application) -> laravel::Result<()> {
    let role = create!(AccessRole {
        name: "Rust Test Role",
        key: app::support::FormatHelper::random_string(12),
        description: Some(String::from("created by tests")),
        is_active: true,
    })
    .await?;

    let permission = create!(AccessRolePermission {
        access_role_id: role.id,
        resource: AccessResource::Order,
        scope: AccessScope::Selected,
        can_write: true,
    })
    .await?;

    assert_eq!(permission.resource, AccessResource::Order);
    assert_eq!(permission.scope, AccessScope::Selected);

    permission.delete().await?;

    Ok(())
}
