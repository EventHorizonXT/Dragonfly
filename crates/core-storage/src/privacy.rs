//! Explicit privacy actions. Diagnostic data is built from aggregate queries
//! only, never derived from a sync snapshot, KV contents, or free-form logs.

use std::path::Path;
use std::time::Duration;

use chrono::Utc;
use core_model::AppError;
use reqwest::header::{CONTENT_TYPE, IF_NONE_MATCH};
use rusqlite::{params, Connection};
use url::{Position, Url};

use crate::webdav_sync::{
    read_webdav_config, KV_WEBDAV_ENDPOINT, KV_WEBDAV_PASSWORD_SECRET, KV_WEBDAV_REMOTE_PATH,
    KV_WEBDAV_USERNAME,
};
use crate::{map_sql_err, schema, write_new_private_file, Storage, WebDavSyncConfig};

pub(crate) const KV_SHARE: &str = "privacy.share_diagnostics";

/// Each action clears just the chosen category. Synced deletions keep their
/// record IDs as tombstones until peers have learned about them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrivateData {
    History,
    Favorites,
    SiteRules,
    WebDavCredentials,
}

impl Storage {
    /// Returns the number of deleted rows. Forgetting WebDAV also withdraws
    /// sharing consent. No network activity is initiated by this operation.
    pub async fn clear_private_data(&self, category: PrivateData) -> Result<usize, AppError> {
        if category == PrivateData::WebDavCredentials {
            return self
                .run_blocking(|conn| {
                    conn.execute(
                        "DELETE FROM kv_settings WHERE key IN (?1, ?2, ?3, ?4, ?5)",
                        [
                            KV_WEBDAV_ENDPOINT,
                            KV_WEBDAV_USERNAME,
                            KV_WEBDAV_PASSWORD_SECRET,
                            KV_WEBDAV_REMOTE_PATH,
                            KV_SHARE,
                        ],
                    )
                    .map_err(map_sql_err)
                })
                .await;
        }
        self.remove_records(category, None).await
    }

    /// Single deletes and bulk clears use identical tombstone semantics.
    /// The row filter is reused for both statements so the marker and the
    /// deletion cover precisely the same records in this transaction.
    pub(super) async fn remove_records(
        &self,
        category: PrivateData,
        only_id: Option<String>,
    ) -> Result<usize, AppError> {
        self.run_blocking(move |conn| {
            let (table, kind, id, timestamp) = match category {
                PrivateData::History => ("watch_history", "history", "id", "updated_at"),
                PrivateData::Favorites => ("favorites", "favorite", "id", "created_at"),
                PrivateData::SiteRules => ("site_rules", "site_rule", "site_key", "updated_at"),
                PrivateData::WebDavCredentials => {
                    return Err(AppError::Storage("No synced WebDAV credentials".into()))
                }
            };
            // Keep single deletes indexed. The only interpolated identifiers
            // come from the enum above, and the record ID is always bound.
            let predicate = if only_id.is_some() {
                format!("{id} = ?1")
            } else {
                "?1 IS NULL".into()
            };
            let tx = conn.transaction().map_err(map_sql_err)?;
            // LWW keeps live rows on ties. Postdate both a same-second write
            // and a row previously synced from a device with a faster clock.
            tx.execute(
                &format!(
                    "INSERT INTO sync_tombstones (kind, record_id, deleted_at)
                          SELECT ?2, {id}, MAX(?3, CAST({timestamp} + 1 AS INTEGER))
                          FROM {table} WHERE {predicate}
                          ON CONFLICT(kind, record_id) DO UPDATE SET
                              deleted_at = MAX(sync_tombstones.deleted_at, excluded.deleted_at)"
                ),
                params![only_id, kind, Utc::now().timestamp() + 1],
            )
            .map_err(map_sql_err)?;
            let removed = tx
                .execute(&format!("DELETE FROM {table} WHERE {predicate}"), [only_id])
                .map_err(map_sql_err)?;
            tx.commit().map_err(map_sql_err)?;
            Ok(removed)
        })
        .await
    }

    /// Only the explicit, locally stored opt-in enables manual sharing.
    pub async fn diagnostics_sharing_enabled(&self) -> Result<bool, AppError> {
        Ok(self.get_kv(KV_SHARE).await?.as_deref() == Some("true"))
    }

    pub async fn set_diagnostics_sharing_enabled(&self, enabled: bool) -> Result<(), AppError> {
        self.set_kv(KV_SHARE, enabled.to_string()).await
    }

    /// User-requested local export. Never overwrite existing files.
    pub async fn export_diagnostics(&self, path: impl AsRef<Path>) -> Result<(), AppError> {
        let path = path.as_ref().to_owned();
        let payload = self.run_blocking(|conn| diagnostics_payload(conn)).await?;
        tokio::task::spawn_blocking(move || {
            if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                std::fs::create_dir_all(parent)?;
            }
            write_new_private_file(&path, &payload)
        })
        .await
        .map_err(|_| AppError::Storage("Diagnostic export task failed".into()))?
        .map_err(|e| AppError::Storage(format!("Failed exporting diagnostics: {e}")))
    }

    /// An explicit action only. The destination shown to the user must still
    /// match the saved WebDAV account at the time of this request.
    pub async fn upload_diagnostics(&self, expected_destination: &str) -> Result<(), AppError> {
        let request = self.diagnostics_request(expected_destination).await?;
        let response = request
            .send()
            .await
            .map_err(|_| AppError::Network("Diagnostic upload failed".into()))?;
        if !response.status().is_success() {
            return Err(AppError::Network(format!(
                "Diagnostic upload returned HTTP {}",
                response.status().as_u16()
            )));
        }
        Ok(())
    }

    async fn diagnostics_request(
        &self,
        expected: &str,
    ) -> Result<reqwest::RequestBuilder, AppError> {
        let db = self.clone();
        let expected = expected.to_owned();
        self.run_blocking(move |conn| {
            let tx = conn.transaction().map_err(map_sql_err)?;
            let enabled: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM kv_settings WHERE key = ?1 AND value = 'true')",
                    [KV_SHARE],
                    |row| row.get(0),
                )
                .map_err(map_sql_err)?;
            if !enabled {
                return Err(AppError::Storage("Diagnostic sharing is disabled".into()));
            }
            let invalid = || {
                AppError::Storage(
                    "A matching authenticated HTTPS WebDAV destination is required".into(),
                )
            };
            let cfg = read_webdav_config(&tx, &db)?.ok_or_else(invalid)?;
            let mut url = cfg.diagnostics_base().ok_or_else(invalid)?;
            if url[Position::BeforeHost..Position::AfterPort] != expected {
                return Err(invalid());
            }
            // Append only a generated filename. Never interpret the user-supplied
            // snapshot path as another URL, or overwrite an existing object.
            let name = format!("omnibox-diagnostics-{:032x}.json", rand::random::<u128>());
            url.path_segments_mut()
                .map_err(|_| invalid())?
                .pop_if_empty()
                .push(&name);
            let payload = diagnostics_payload(&tx)?;
            tx.commit().map_err(map_sql_err)?;
            let client = reqwest::Client::builder()
                .timeout(Duration::from_secs(15))
                .https_only(true)
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|_| AppError::Network("Failed to initialize diagnostic upload".into()))?;
            Ok(client
                .put(url)
                .basic_auth(cfg.username, Some(cfg.password))
                .header(CONTENT_TYPE, "application/json")
                .header(IF_NONE_MATCH, "*")
                .body(payload))
        })
        .await
    }
}

impl WebDavSyncConfig {
    /// Only the validated host and optional port, safe for a consent dialog.
    pub fn diagnostics_destination(&self) -> Option<String> {
        let url = self.diagnostics_base()?;
        Some(url[Position::BeforeHost..Position::AfterPort].to_owned())
    }

    fn diagnostics_base(&self) -> Option<Url> {
        let url = self.endpoint()?;
        (url.scheme() == "https"
            && !self.username.trim().is_empty()
            && !self.username.contains(':')
            && !self.password.trim().is_empty())
        .then_some(url)
    }
}

/// Strict allowlist. No device identifier, timestamps, strings from the DB,
/// log messages, per-site breakdowns, or even paths are eligible for export.
fn diagnostics_payload(conn: &Connection) -> Result<Vec<u8>, AppError> {
    let version = schema::schema_version(conn)?;
    let counts = conn
        .query_row(
            "SELECT (SELECT COUNT(*) FROM repos),
                (SELECT COUNT(*) FROM watch_history),
                (SELECT COUNT(*) FROM favorites),
                (SELECT COUNT(*) FROM site_rules)",
            [],
            |row| {
                Ok(serde_json::json!({
                    "schema_version": version,
                    "repos": row.get::<_, i64>(0)?,
                    "history": row.get::<_, i64>(1)?,
                    "favorites": row.get::<_, i64>(2)?,
                    "site_rules": row.get::<_, i64>(3)?,
                }))
            },
        )
        .map_err(map_sql_err)?;
    serde_json::to_vec_pretty(&counts)
        .map_err(|_| AppError::Storage("Failed preparing diagnostics".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{load_webdav_config, merge_snapshots, save_webdav_config};
    use reqwest::header::AUTHORIZATION;

    fn account() -> WebDavSyncConfig {
        WebDavSyncConfig {
            endpoint_url: "https://dav.example.test:8443/private-dir".into(),
            username: "example-user".into(),
            password: "example-password".into(),
            // This path must never influence the destination of diagnostics.
            remote_path: "https://other.invalid/path".into(),
        }
    }

    #[tokio::test]
    async fn diagnostic_request_requires_opt_in_and_the_saved_https_account() {
        let db = Storage::open_in_memory().unwrap();
        let mut cfg = account();
        let destination = "dav.example.test:8443";
        assert_eq!(cfg.diagnostics_destination().as_deref(), Some(destination));
        assert!(!db.diagnostics_sharing_enabled().await.unwrap());
        save_webdav_config(&db, &cfg).await.unwrap();
        assert!(db.diagnostics_request(destination).await.is_err());
        db.set_kv(KV_SHARE, "yes").await.unwrap();
        assert!(!db.diagnostics_sharing_enabled().await.unwrap());
        db.set_diagnostics_sharing_enabled(true).await.unwrap();
        save_webdav_config(&db, &cfg).await.unwrap();
        assert!(db.diagnostics_sharing_enabled().await.unwrap());
        assert!(db.diagnostics_request("other.invalid").await.is_err());

        // Build but never send. All assertions use the actual request built by the upload path.
        let req = db
            .diagnostics_request(destination)
            .await
            .unwrap()
            .build()
            .unwrap();
        assert_eq!(req.method(), reqwest::Method::PUT);
        assert_eq!(req.url().host_str(), Some("dav.example.test"));
        assert!(req
            .url()
            .path()
            .starts_with("/private-dir/omnibox-diagnostics-"));
        assert!(req.url().path().ends_with(".json"));
        assert_eq!(req.headers()[IF_NONE_MATCH], "*");
        assert!(req.headers()[AUTHORIZATION].is_sensitive());
        let body = req.body().unwrap().as_bytes().unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(body).unwrap(),
            serde_json::json!({
                "schema_version": schema::CURRENT_SCHEMA_VERSION,
                "repos": 0, "history": 0, "favorites": 0, "site_rules": 0
            })
        );

        cfg.username = "different-user".into();
        save_webdav_config(&db, &cfg).await.unwrap();
        assert!(!db.diagnostics_sharing_enabled().await.unwrap());
        db.set_diagnostics_sharing_enabled(true).await.unwrap();
        cfg.endpoint_url = "https://new.invalid/".into();
        save_webdav_config(&db, &cfg).await.unwrap();
        assert!(!db.diagnostics_sharing_enabled().await.unwrap());
        db.set_diagnostics_sharing_enabled(true).await.unwrap();
        assert!(db.diagnostics_request(destination).await.is_err());
        db.clear_private_data(PrivateData::WebDavCredentials)
            .await
            .unwrap();
        assert!(load_webdav_config(&db).await.unwrap().is_none());
        assert!(db
            .get_kv(KV_WEBDAV_PASSWORD_SECRET)
            .await
            .unwrap()
            .is_none());
        assert!(!db.diagnostics_sharing_enabled().await.unwrap());
    }

    #[test]
    fn diagnostic_destination_rejects_unsafe_urls_or_incomplete_credentials() {
        for endpoint in [
            "http://dav.example.test",
            "https://user@dav.example.test",
            "https://user:pass@dav.example.test",
            "https://dav.example.test?token=secret",
            "https://dav.example.test/#private",
            "file:///tmp",
            "bad url",
        ] {
            let cfg = WebDavSyncConfig {
                endpoint_url: endpoint.into(),
                ..account()
            };
            assert!(cfg.diagnostics_destination().is_none());
        }
        let mut cfg = account();
        cfg.username.clear();
        assert!(cfg.diagnostics_destination().is_none());
        let mut cfg = account();
        cfg.password.clear();
        assert!(cfg.diagnostics_destination().is_none());
    }

    #[tokio::test]
    async fn selective_clear_is_atomic_and_survives_in_flight_and_future_sync() {
        let db = Storage::open_in_memory().unwrap();
        db.run_blocking(|conn| conn.execute_batch(
            "INSERT INTO watch_history VALUES ('s::1', 's', '1', 'private title', NULL, '', 0, '', 1, 1, 0, 0, 1);
             INSERT INTO favorites VALUES ('s::1', 's', '1', 'private title', NULL, NULL, 1);
             INSERT INTO site_rules VALUES ('s', 1, 1, 4294967296);
             INSERT INTO kv_settings VALUES ('other', 'untouched');
             CREATE TRIGGER fail_clear BEFORE DELETE ON favorites BEGIN SELECT RAISE(ABORT, 'fail'); END;"
        ).map_err(map_sql_err)).await.unwrap();
        let original = db.export_sync_snapshot("prior").await.unwrap();
        assert!(db.clear_private_data(PrivateData::Favorites).await.is_err());
        let after_failure = db.export_sync_snapshot("remaining").await.unwrap();
        assert_eq!(after_failure.favorites, original.favorites);
        assert!(after_failure.tombstones.is_empty());
        db.run_blocking(|conn| {
            conn.execute_batch("DROP TRIGGER fail_clear")
                .map_err(map_sql_err)
        })
        .await
        .unwrap();

        for (category, n) in [
            (PrivateData::Favorites, 1),
            (PrivateData::SiteRules, 2),
            (PrivateData::History, 3),
        ] {
            assert_eq!(db.clear_private_data(category).await.unwrap(), 1);
            assert_eq!(db.clear_private_data(category).await.unwrap(), 0);
            db.apply_sync_snapshot(&original).await.unwrap();
            let now = db.export_sync_snapshot("test").await.unwrap();
            let merged = merge_snapshots(&now, &original, "test");
            assert_eq!(now.tombstones.len(), n);
            for snapshot in [&now, &merged] {
                assert!(snapshot.favorites.is_empty());
                assert_eq!(snapshot.site_rules.is_empty(), n >= 2);
                assert_eq!(snapshot.watch_history.is_empty(), n >= 3);
            }
        }
        assert_eq!(
            db.get_kv("other").await.unwrap().as_deref(),
            Some("untouched")
        );
        // Strictly newer writes after the clear must still sync.
        let mut restored = original;
        restored.favorites[0].created_at = Utc::now().timestamp() + 100;
        db.apply_sync_snapshot(&restored).await.unwrap();
        assert!(db.is_favorite("s", "1").await.unwrap());
    }
}
