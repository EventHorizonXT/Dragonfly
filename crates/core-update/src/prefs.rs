//! Persistence of in-app update preferences in `core_storage::Storage` plain KV.

use std::str::FromStr;

use core_model::{AppError, UpdateDownloadRoute, UpdatePreferences};
use core_storage::Storage;

pub const KV_UPDATE_DOWNLOAD_ROUTE: &str = "update.download_route";
pub const KV_UPDATE_AUTO_CHECK: &str = "update.auto_check";
pub const KV_UPDATE_SKIPPED_VERSION: &str = "update.skipped_version";
pub const KV_UPDATE_LAST_CHECKED_AT: &str = "update.last_checked_at";

/// Loads persisted update preferences from SQLite KV, applying defaults for missing entries.
pub async fn load_update_preferences(storage: &Storage) -> Result<UpdatePreferences, AppError> {
    let download_route = storage
        .get_kv(KV_UPDATE_DOWNLOAD_ROUTE)
        .await?
        .and_then(|v| UpdateDownloadRoute::from_str(&v).ok())
        .unwrap_or_default();

    let auto_check = storage
        .get_kv(KV_UPDATE_AUTO_CHECK)
        .await?
        .map(|v| parse_bool_default_true(&v))
        .unwrap_or(true);

    let skipped_version = storage
        .get_kv(KV_UPDATE_SKIPPED_VERSION)
        .await?
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());

    let last_checked_at = storage
        .get_kv(KV_UPDATE_LAST_CHECKED_AT)
        .await?
        .and_then(|v| v.trim().parse::<i64>().ok());

    Ok(UpdatePreferences {
        download_route,
        auto_check,
        skipped_version,
        last_checked_at,
    })
}

/// Persists user-editable fields of `prefs` into SQLite KV.
///
/// When `prefs.last_checked_at` is `None`, any previously recorded `update.last_checked_at`
/// timestamp is preserved so route/auto-check toggles never wipe the check cooldown.
pub async fn save_update_preferences(
    storage: &Storage,
    prefs: &UpdatePreferences,
) -> Result<(), AppError> {
    storage
        .set_kv(KV_UPDATE_DOWNLOAD_ROUTE, prefs.download_route.as_str())
        .await?;
    storage
        .set_kv(
            KV_UPDATE_AUTO_CHECK,
            if prefs.auto_check { "true" } else { "false" },
        )
        .await?;

    match prefs
        .skipped_version
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        Some(ver) => {
            storage.set_kv(KV_UPDATE_SKIPPED_VERSION, ver).await?;
        }
        None => {
            let _ = storage.delete_kv(KV_UPDATE_SKIPPED_VERSION).await?;
        }
    }

    if let Some(ts) = prefs.last_checked_at {
        storage
            .set_kv(KV_UPDATE_LAST_CHECKED_AT, ts.to_string())
            .await?;
    }

    Ok(())
}

/// Records the Unix epoch timestamp (seconds) of the latest successful update check.
pub async fn record_last_checked_at(storage: &Storage, unix_secs: i64) -> Result<(), AppError> {
    storage
        .set_kv(KV_UPDATE_LAST_CHECKED_AT, unix_secs.to_string())
        .await
}

fn parse_bool_default_true(raw: &str) -> bool {
    !matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "false" | "0" | "no" | "off"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn prefs_defaults_and_roundtrip_persistence() {
        let storage = Storage::open_in_memory().unwrap();

        // Empty DB yields default GhProxyCom + auto_check=true
        let initial = load_update_preferences(&storage).await.unwrap();
        assert_eq!(initial, UpdatePreferences::default());
        assert_eq!(initial.download_route, UpdateDownloadRoute::GhProxyCom);
        assert!(initial.auto_check);

        // Save custom preferences
        let custom = UpdatePreferences {
            download_route: UpdateDownloadRoute::GithubDirect,
            auto_check: false,
            skipped_version: Some("v26.12.25_fix1".into()),
            last_checked_at: Some(1_735_000_000),
        };
        save_update_preferences(&storage, &custom).await.unwrap();
        let loaded = load_update_preferences(&storage).await.unwrap();
        assert_eq!(loaded, custom);

        // Record new timestamp
        record_last_checked_at(&storage, 1_735_123_456)
            .await
            .unwrap();
        let updated = load_update_preferences(&storage).await.unwrap();
        assert_eq!(updated.last_checked_at, Some(1_735_123_456));

        // Saving with skipped_version=None clears skipped_version, while last_checked_at=None
        // preserves the existing cooldown timestamp.
        let cleared = UpdatePreferences {
            download_route: UpdateDownloadRoute::GhProxyNet,
            auto_check: true,
            skipped_version: None,
            last_checked_at: None,
        };
        save_update_preferences(&storage, &cleared).await.unwrap();
        let loaded_cleared = load_update_preferences(&storage).await.unwrap();
        assert_eq!(
            loaded_cleared.download_route,
            UpdateDownloadRoute::GhProxyNet
        );
        assert!(loaded_cleared.auto_check);
        assert_eq!(loaded_cleared.skipped_version, None);
        assert_eq!(loaded_cleared.last_checked_at, Some(1_735_123_456));
    }
}
