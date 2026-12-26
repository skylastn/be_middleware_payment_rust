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

    pub async fn by_prefix(prefix: &str) -> laravel::Result<Vec<Setting>> {
        let pattern = format!("{prefix}%");
        Setting::query()
            .filter(Setting::key.like(&pattern))
            .order_by(Setting::id.asc())
            .get()
            .await
    }

    pub async fn upsert(key: &str, value: &str) -> laravel::Result<()> {
        let existing = Setting::query()
            .filter(Setting::key.eq(key))
            .order_by(Setting::id.asc())
            .get()
            .await?;

        let mut iter = existing.into_iter();
        if let Some(mut first) = iter.next() {
            first.update().value(value.to_owned()).await?;
            for duplicate in iter {
                let _ = duplicate.delete().await;
            }
        } else {
            Setting::query()
                .create()
                .key(key.to_owned())
                .value(value.to_owned())
                .await?;
        }

        Ok(())
    }

    pub async fn delete_keys(keys: &[&str]) -> laravel::Result<()> {
        for key in keys {
            let rows = Setting::query()
                .filter(Setting::key.eq(*key))
                .get()
                .await?;
            for row in rows {
                row.delete().await?;
            }
        }

        Ok(())
    }
}
