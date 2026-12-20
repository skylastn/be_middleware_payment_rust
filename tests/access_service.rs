//! RBAC parity with `tests/Feature/AccessServiceTest.php`.
//!
//! Each case mirrors one PHP test: admins bypass everything, users without a
//! role get nothing, and `selected` / `all` / `none` scopes behave the same.

use app::enums::{AccessResource, AccessScope, UserRole};
use app::models::{AccessRole, AccessRolePermission, AccessRolePermissionTarget, User};
use app::services::AccessService;
use laravel::model::create;
use laravel::testing::prelude::*;

async fn make_role(permissions: &[(AccessResource, AccessScope, bool, Vec<String>)]) -> laravel::Result<AccessRole> {
    let role = create!(AccessRole {
        name: String::from("Test Role"),
        key: format!("test-role-{}", app::support::FormatHelper::random_string(10)),
        description: None,
        is_active: true,
    })
    .await?;

    for (resource, scope, can_write, repository_ids) in permissions {
        let permission = create!(AccessRolePermission {
            access_role_id: role.id,
            resource: *resource,
            scope: *scope,
            can_write: *can_write,
        })
        .await?;

        for repository_id in repository_ids {
            create!(AccessRolePermissionTarget {
                access_role_permission_id: permission.id,
                payment_repository_id: Some(repository_id.clone()),
                project_id: None,
            })
            .await?;
        }
    }

    Ok(role)
}

async fn make_user(role: Option<&AccessRole>) -> laravel::Result<User> {
    let hash = laravel::hash::make("password").await?;

    create!(User {
        name: String::from("Access User"),
        email: format!("access-{}@example.test", app::support::FormatHelper::random_string(10)),
        email_verified_at: None,
        password: String::from(hash.as_str()),
        role: UserRole::User,
        access_role_id: role.map(|role| role.id),
        remember_token: None,
    })
    .await
}

#[laravel::test]
async fn admin_bypasses_every_check(_app: Application) -> laravel::Result<()> {
    let admin = make_admin().await?;

    for resource in AccessResource::ALL {
        assert!(AccessService::can_read(Some(&admin), resource).await?, "{resource:?}");
        assert!(AccessService::can_write(Some(&admin), resource).await?, "{resource:?}");
    }

    assert_eq!(AccessService::allowed_repository_ids(Some(&admin)).await?, None);
    assert_eq!(AccessService::allowed_order_repository_ids(Some(&admin)).await?, None);

    admin.delete().await?;

    Ok(())
}

async fn make_admin() -> laravel::Result<User> {
    let hash = laravel::hash::make("password").await?;

    create!(User {
        name: String::from("Admin"),
        email: format!("admin-{}@example.test", app::support::FormatHelper::random_string(10)),
        email_verified_at: None,
        password: String::from(hash.as_str()),
        role: UserRole::Admin,
        access_role_id: None,
        remember_token: None,
    })
    .await
}

#[laravel::test]
async fn user_without_role_cannot_access_anything(_app: Application) -> laravel::Result<()> {
    let user = make_user(None).await?;

    assert!(!AccessService::can_read(Some(&user), AccessResource::Order).await?);
    assert!(!AccessService::can_write(Some(&user), AccessResource::Order).await?);
    assert_eq!(
        AccessService::allowed_repository_ids(Some(&user)).await?,
        Some(Vec::new())
    );
    assert_eq!(
        AccessService::allowed_order_repository_ids(Some(&user)).await?,
        Some(Vec::new())
    );

    user.delete().await?;

    Ok(())
}

#[laravel::test]
async fn selected_scope_limits_repositories_and_orders(_app: Application) -> laravel::Result<()> {
    let repo_a = uuid::Uuid::new_v4().to_string();

    let role = make_role(&[
        (AccessResource::Repository, AccessScope::Selected, false, vec![repo_a.clone()]),
        (AccessResource::Order, AccessScope::Selected, true, Vec::new()),
    ])
    .await?;
    let user = make_user(Some(&role)).await?;

    assert!(AccessService::can_read(Some(&user), AccessResource::Repository).await?);
    assert!(!AccessService::can_write(Some(&user), AccessResource::Repository).await?);
    assert!(AccessService::can_write(Some(&user), AccessResource::Order).await?);

    assert_eq!(
        AccessService::allowed_repository_ids(Some(&user)).await?,
        Some(vec![repo_a.clone()])
    );
    // The order permission has no targets of its own, so it follows the repository grant.
    assert_eq!(
        AccessService::allowed_order_repository_ids(Some(&user)).await?,
        Some(vec![repo_a.clone()])
    );
    assert!(AccessService::can_access_repository(Some(&user), &repo_a).await?);
    assert!(!AccessService::can_access_repository(Some(&user), "other-repo").await?);

    user.delete().await?;
    role.delete().await?;

    Ok(())
}

#[laravel::test]
async fn all_scope_is_unrestricted_and_none_scope_denies(_app: Application) -> laravel::Result<()> {
    let role = make_role(&[
        (AccessResource::Repository, AccessScope::All, false, Vec::new()),
        (AccessResource::Order, AccessScope::All, false, Vec::new()),
        (AccessResource::Uat, AccessScope::None, false, Vec::new()),
    ])
    .await?;
    let user = make_user(Some(&role)).await?;

    assert_eq!(AccessService::allowed_repository_ids(Some(&user)).await?, None);
    assert_eq!(AccessService::allowed_order_repository_ids(Some(&user)).await?, None);
    assert!(AccessService::can_read(Some(&user), AccessResource::Repository).await?);
    assert!(!AccessService::can_read(Some(&user), AccessResource::Uat).await?);

    user.delete().await?;
    role.delete().await?;

    Ok(())
}

#[laravel::test]
async fn selected_scope_without_targets_grants_nothing(_app: Application) -> laravel::Result<()> {
    let role = make_role(&[
        (AccessResource::Repository, AccessScope::Selected, false, Vec::new()),
        (AccessResource::Order, AccessScope::Selected, false, Vec::new()),
    ])
    .await?;
    let user = make_user(Some(&role)).await?;

    assert_eq!(
        AccessService::allowed_repository_ids(Some(&user)).await?,
        Some(Vec::new())
    );
    assert_eq!(
        AccessService::allowed_order_repository_ids(Some(&user)).await?,
        Some(Vec::new())
    );

    user.delete().await?;
    role.delete().await?;

    Ok(())
}

#[laravel::test]
async fn permissions_for_returns_resolved_map(_app: Application) -> laravel::Result<()> {
    let role = make_role(&[
        (AccessResource::Project, AccessScope::Selected, true, Vec::new()),
        (AccessResource::Uat, AccessScope::All, true, Vec::new()),
    ])
    .await?;
    let user = make_user(Some(&role)).await?;

    let permissions = AccessService::permissions_for(Some(&user)).await?;

    let project = permissions.get(AccessResource::Project).expect("project is present");
    assert_eq!(project.scope, AccessScope::Selected);
    assert!(project.can_write);
    let uat = permissions.get(AccessResource::Uat).expect("uat is present");
    assert_eq!(uat.scope, AccessScope::All);
    assert!(permissions.get(AccessResource::Order).is_none());

    user.delete().await?;
    role.delete().await?;

    Ok(())
}

#[laravel::test]
async fn guest_and_missing_user_are_unrestricted(_app: Application) -> laravel::Result<()> {
    // A guest is not an admin, but has no role to restrict them either: the
    // PHP service returns null (unrestricted) for the id scopes and denies
    // resource checks.
    assert_eq!(AccessService::allowed_repository_ids(None).await?, None);
    assert_eq!(AccessService::allowed_order_repository_ids(None).await?, None);
    assert!(!AccessService::can_read(None, AccessResource::Order).await?);

    Ok(())
}
