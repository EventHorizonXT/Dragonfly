//! Local changes made between snapshot export and import.
use core_model::RepoRecord;
use core_storage::{merge_snapshots, Storage, SyncRepoMeta, SyncSnapshot, SYNC_SCHEMA_VERSION};

fn repo(id: &str, active: bool, updated_at: i64) -> RepoRecord {
    RepoRecord {
        id: id.into(),
        name: id.into(),
        url: format!("https://{id}.example/config.json"),
        raw_json: Some(format!("cached-{id}")),
        is_active: active,
        updated_at,
    }
}

fn meta(id: &str, active: bool, updated_at: i64) -> SyncRepoMeta {
    core_storage::webdav_sync::repo_record_to_sync_meta(repo(id, active, updated_at))
}

fn incoming(repos: Vec<SyncRepoMeta>) -> SyncSnapshot {
    SyncSnapshot {
        schema_version: SYNC_SCHEMA_VERSION,
        exported_at: 0,
        device_id: "peer".into(),
        repos,
        watch_history: vec![],
        favorites: vec![],
        site_rules: vec![],
        tombstones: vec![],
    }
}

async fn assert_active(db: &Storage, id: &str) {
    let records = db.list_repos().await.unwrap();
    let active: Vec<_> = records
        .iter()
        .filter(|r| r.is_active)
        .map(|r| r.id.as_str())
        .collect();
    assert_eq!(active, [id]);
}

#[tokio::test]
async fn a_rejected_active_candidate_cannot_clear_the_current_selection() {
    let db = Storage::open_in_memory().unwrap();
    db.upsert_repo(repo("current", true, 10)).await.unwrap();
    db.upsert_repo(repo("newer", false, 30)).await.unwrap();
    db.upsert_repo(repo("deleted", false, 40)).await.unwrap();
    db.delete_repo("deleted").await.unwrap();
    // Both candidates are newer than the selected repo, but neither can
    // actually win its own row. The old selection also appears as inactive
    // because it lost the remote's earlier active-repo election.
    let stale = incoming(vec![
        meta("current", false, 10),
        meta("newer", true, 20),
        meta("deleted", true, 40),
    ]);
    db.apply_sync_snapshot(&stale).await.unwrap();
    assert_active(&db, "current").await;
    assert_eq!(db.list_repos().await.unwrap().len(), 2);
    assert!(db.set_active_repo("unknown").await.is_err());
    assert_active(&db, "current").await;
}

#[tokio::test]
async fn only_an_accepted_url_change_invalidates_the_payload() {
    let db = Storage::open_in_memory().unwrap();
    let initial = repo("repo", true, 10);
    db.upsert_repo(initial.clone()).await.unwrap();
    let mut row = meta("repo", true, 11);
    row.name = "renamed".into();
    db.apply_sync_snapshot(&incoming(vec![row.clone()]))
        .await
        .unwrap();
    row.name = "different source".into();
    row.url = "https://other.example/config.json".into();
    db.apply_sync_snapshot(&incoming(vec![row.clone()]))
        .await
        .unwrap();
    let kept = db.get_active_repo().await.unwrap().unwrap();
    assert_eq!(kept.name, "renamed");
    assert_eq!(kept.url, initial.url);
    assert_eq!(kept.raw_json, initial.raw_json);

    row.updated_at += 1;
    db.apply_sync_snapshot(&incoming(vec![row.clone()]))
        .await
        .unwrap();
    let changed = db.get_active_repo().await.unwrap().unwrap();
    assert_eq!(changed.url, row.url);
    assert!(changed.raw_json.is_none());
}

#[tokio::test]
async fn rapid_switch_rename_replace_delete_and_readd_survive_stale_imports() {
    // Keep all proposed revisions in the same second and ahead of the
    // machine clock. No sleeps or assumptions about scheduler timing.
    let t = 4_000_000_000;
    let db = Storage::open_in_memory().unwrap();
    db.upsert_repo(repo("a", true, t)).await.unwrap();
    db.upsert_repo(repo("b", false, t)).await.unwrap();
    let initial = db.export_sync_snapshot("local").await.unwrap();
    db.set_active_repo("b").await.unwrap();
    let switched = db.export_sync_snapshot("local").await.unwrap();
    assert!(switched.repos.iter().all(|r| r.updated_at > t));
    db.apply_sync_snapshot(&initial).await.unwrap();
    assert_active(&db, "b").await;
    let on_peer = merge_snapshots(&initial, &switched, "peer");
    assert_eq!(on_peer.repos.iter().find(|r| r.is_active).unwrap().id, "b");

    db.rename_repo("b", "new name").await.unwrap();
    db.apply_sync_snapshot(&switched).await.unwrap();
    assert_eq!(
        db.get_active_repo().await.unwrap().unwrap().name,
        "new name"
    );
    let renamed = db.export_sync_snapshot("local").await.unwrap();
    let mut fresh = repo("b", true, t);
    fresh.name = "refreshed".into();
    fresh.raw_json = Some("fresh".into());
    db.upsert_repo(fresh).await.unwrap();
    db.apply_sync_snapshot(&renamed).await.unwrap();
    let refreshed = db.get_active_repo().await.unwrap().unwrap();
    assert_eq!(refreshed.name, "refreshed");
    assert_eq!(refreshed.raw_json.as_deref(), Some("fresh"));

    let before_replace = db.export_sync_snapshot("local").await.unwrap();
    db.replace_repo("b", repo("c", true, t)).await.unwrap();
    db.apply_sync_snapshot(&before_replace).await.unwrap();
    assert_active(&db, "c").await;
    assert!(db.list_repos().await.unwrap().iter().all(|r| r.id != "b"));

    let before_delete = db.export_sync_snapshot("local").await.unwrap();
    db.delete_repo("c").await.unwrap();
    let deleted = db.export_sync_snapshot("local").await.unwrap();
    db.apply_sync_snapshot(&before_delete).await.unwrap();
    assert_eq!(db.list_repos().await.unwrap().len(), 1);
    assert!(db.get_active_repo().await.unwrap().is_none());
    db.upsert_repo(repo("c", true, t)).await.unwrap();
    db.apply_sync_snapshot(&deleted).await.unwrap();
    assert_active(&db, "c").await;
    let restored = db.get_active_repo().await.unwrap().unwrap();
    let tomb = deleted.tombstones.iter().find(|t| t.id == "c").unwrap();
    assert!(restored.updated_at > tomb.deleted_at);
}

#[tokio::test]
async fn multiple_active_rows_use_the_same_stable_winner_in_memory_and_on_disk() {
    for mut rows in [
        vec![meta("b", true, 20), meta("a", true, 20)],
        vec![meta("a", true, 20), meta("b", true, 20)],
    ] {
        let db = Storage::open_in_memory().unwrap();
        db.upsert_repo(repo("z", true, 20)).await.unwrap();
        for expected in ["z", "a"] {
            let local = db.export_sync_snapshot("local").await.unwrap();
            let remote = incoming(rows.clone());
            let merged = merge_snapshots(&local, &remote, "local");
            let active: Vec<_> = merged
                .repos
                .iter()
                .filter(|r| r.is_active)
                .map(|r| r.id.as_str())
                .collect();
            assert_eq!(active, [expected]);
            db.apply_sync_snapshot(&remote).await.unwrap();
            assert_active(&db, expected).await;
            rows.iter_mut().for_each(|r| r.updated_at += 1);
        }
    }
}

#[tokio::test]
async fn single_deletions_beat_skewed_snapshots_and_explicit_restores_beat_deletions() {
    use core_model::{FavoriteItem, SiteRule, WatchHistory};
    let t = 4_000_000_000;
    let db = Storage::open_in_memory().unwrap();
    let history = WatchHistory {
        id: "s::v".into(),
        site_key: "s".into(),
        vod_id: "v".into(),
        title: "local".into(),
        poster: None,
        play_flag: "".into(),
        episode_index: 0,
        episode_name: "".into(),
        position_ms: 5,
        duration_ms: 10,
        intro_skip_ms: 0,
        outro_skip_ms: 0,
        updated_at: t,
    };
    let favorite = FavoriteItem {
        id: history.id.clone(),
        site_key: history.site_key.clone(),
        vod_id: history.vod_id.clone(),
        title: history.title.clone(),
        poster: None,
        remarks: None,
        created_at: t,
    };
    let rule = SiteRule {
        site_key: "s".into(),
        is_hidden: true,
        custom_weight: 5,
    };
    db.upsert_history(history.clone()).await.unwrap();
    db.add_favorite(favorite.clone()).await.unwrap();
    db.upsert_site_rule_at(rule.clone(), t).await.unwrap();
    let mut stale = db.export_sync_snapshot("peer").await.unwrap();
    stale.watch_history[0].title = "same-second stale".into();
    stale.favorites[0].title = "same-second stale".into();
    stale.site_rules[0].custom_weight = -1;
    db.apply_sync_snapshot(&stale).await.unwrap();
    assert_eq!(
        db.get_history("s", "v").await.unwrap(),
        Some(history.clone())
    );
    assert_eq!(
        db.list_favorites(10, 0).await.unwrap(),
        std::slice::from_ref(&favorite)
    );
    assert_eq!(db.get_site_rule("s").await.unwrap(), Some(rule.clone()));
    assert!(db.delete_history("s", "v").await.unwrap());
    assert!(db.remove_favorite("s", "v").await.unwrap());
    assert!(db.delete_site_rule("s").await.unwrap());
    db.apply_sync_snapshot(&stale).await.unwrap();
    let deleted = db.export_sync_snapshot("local").await.unwrap();
    assert_eq!(deleted.tombstones.len(), 3);
    assert!(deleted.tombstones.iter().all(|tomb| tomb.deleted_at > t));
    let mut fast_clock = stale.clone();
    fast_clock.exported_at = t - 1;
    fast_clock.watch_history[0].updated_at = t + 10_000;
    fast_clock.favorites[0].created_at = t + 10_000;
    fast_clock.site_rules[0].updated_at = t + 10_000;
    let merged_fast = merge_snapshots(&deleted, &fast_clock, "local");
    assert!(merged_fast.watch_history.is_empty());
    assert!(merged_fast.favorites.is_empty());
    assert!(merged_fast.site_rules.is_empty());
    let merged = merge_snapshots(&deleted, &stale, "local");
    for snap in [&deleted, &merged] {
        assert!(snap.watch_history.is_empty());
        assert!(snap.favorites.is_empty());
        assert!(snap.site_rules.is_empty());
    }
    db.upsert_history(history).await.unwrap();
    db.add_favorite(favorite).await.unwrap();
    db.upsert_site_rule_at(rule, t).await.unwrap();
    db.apply_sync_snapshot(&deleted).await.unwrap();
    let restored = db.export_sync_snapshot("local").await.unwrap();
    assert!(restored.watch_history[0].updated_at > t + 1);
    assert!(restored.favorites[0].created_at > t + 1);
    assert!(restored.site_rules[0].updated_at > t + 1);
}
