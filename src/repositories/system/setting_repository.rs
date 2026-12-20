//! Settings table access (`SettingRepository`).

use crate::models::Setting;

pub struct SettingRepository;

impl SettingRepository {
    /// The settings page: newest first, optionally filtered by text.
    pub async fn paginated(search: Option<&str>, per_page: u64, page: u64) -> laravel::Result<(u64, Vec<Setting>)> {
        let mut query = Setting::query();
        if let Some(search) = search.filter(|search| !search.is_empty()) {
            let pattern = format!("%{search}%");
            query = query.filter(Setting::key.like(&pattern) | Setting::value.like(&pattern));
        }

        let total = query.clone().count().await?;
        let rows = query
            .order_by(Setting::id.desc())
            .offset((page.max(1) - 1) * per_page)
            .limit(per_page)
            .get()
            .await?;

        Ok((total, rows))
    }

    pub async fn find(id: i64) -> laravel::Result<Option<Setting>> {
        Setting::find(id).await
    }

    pub async fn create(key: String, value: String) -> laravel::Result<Setting> {
        Setting::query().create().key(key).value(value).await
    }

    pub async fn update(setting: &mut Setting, key: String, value: String) -> laravel::Result<()> {
        setting.update().key(key).value(value).await
    }

    pub async fn delete(setting: Setting) -> laravel::Result<()> {
        setting.delete().await
    }
}
