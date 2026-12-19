// Purpose: Exercise revision invalidation, route enrichment and concurrent turn accounting.
// Invariants: Continuation writes advance recency without counting another turn.
// Outbound module/file tree:
// crates/jcode-base/src/model_usage/tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/model_usage.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── external: anyhow [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn usage_aggregate_memo_reuses_until_revision_changes_and_retries_errors() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("usage.sqlite3");
    let db = open(&db_path, 1).unwrap();
    let revision =
        || usage_revision_for_paths(vec![db_path.clone(), dir.path().join("usage.sqlite3-wal")]);
    let mut memo = UsageAggregateMemo::default();
    let first_revision = revision();
    let first = memo
        .get(first_revision.clone(), || Ok((1, HashMap::new())), revision)
        .unwrap();
    let again = memo
        .get(
            first_revision.clone(),
            || panic!("unchanged revision must hit"),
            revision,
        )
        .unwrap();
    assert!(std::sync::Arc::ptr_eq(&first, &again));

    record_at(&db, "external-write", &route("openai-oauth"), 2).unwrap();
    let changed = revision();
    assert_ne!(first_revision, changed);
    assert!(
        memo.get(
            changed.clone(),
            || anyhow::bail!("temporarily locked"),
            revision
        )
        .is_err()
    );
    let recovered = memo
        .get(changed.clone(), || Ok((2, HashMap::new())), revision)
        .unwrap();
    assert!(!std::sync::Arc::ptr_eq(&first, &recovered));
    assert_eq!(recovered.0, 2);

    // A write during the aggregate read must not publish that old result
    // under the pre-write revision, even if it was a successful SQL read.
    let mut racing = UsageAggregateMemo::default();
    racing
        .get(
            changed,
            || {
                record_at(&db, "racing-write", &route("openai-oauth"), 3)?;
                Ok((2, HashMap::new()))
            },
            revision,
        )
        .unwrap();
    assert!(racing.entry.is_none());
    assert_eq!(
        racing
            .get(revision(), || Ok((3, HashMap::new())), revision)
            .unwrap()
            .0,
        3
    );
}

#[test]
fn usage_aggregate_enrichment_tracks_external_writes_and_unknown_failures() {
    let _guard = crate::storage::lock_test_env();
    let dir = tempfile::tempdir().unwrap();
    let prev_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", dir.path());
    assert!(
        usage_aggregate().is_err(),
        "missing database is not a measured zero"
    );
    let db = open(&path().unwrap(), 1).unwrap();
    record_at(&db, "turn-1", &route("openai-oauth"), 2).unwrap();
    let first = usage_aggregate().unwrap();
    assert!(std::sync::Arc::ptr_eq(&first, &usage_aggregate().unwrap()));
    let mut routes = vec![route("openai-oauth")];
    enrich_routes(&mut routes);
    assert_eq!(routes[0].usage.as_ref().unwrap().count, 1);
    // record_at deliberately does not bump our process generation: this
    // exercises the same WAL-stamp invalidation as another process writing.
    record_at(&db, "turn-2", &route("openai-oauth"), 3).unwrap();
    assert!(!std::sync::Arc::ptr_eq(&first, &usage_aggregate().unwrap()));
    enrich_routes(&mut routes);
    assert_eq!(routes[0].usage.as_ref().unwrap().count, 2);
    drop(db);
    match prev_home {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
}

#[test]
fn catalog_usage_revision_detects_wal_legacy_and_scope_changes() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("usage.sqlite3");
    let wal_path = dir.path().join("usage.sqlite3-wal");
    let legacy_path = dir.path().join("model_picker_usage.json");
    let paths = vec![db_path.clone(), wal_path.clone(), legacy_path.clone()];
    let absent = usage_revision_for_paths(paths.clone());
    assert_eq!(absent, usage_revision_for_paths(paths.clone()));
    let db = open(&db_path, 1).unwrap();
    let initialized = usage_revision_for_paths(paths.clone());
    assert_ne!(absent, initialized);
    record_at(&db, "external-turn", &route("openai-oauth"), 2).unwrap();
    let written = usage_revision_for_paths(paths.clone());
    assert_ne!(initialized, written, "WAL write must invalidate enrichment");
    std::fs::write(&legacy_path, "{}").unwrap();
    let legacy = usage_revision_for_paths(paths.clone());
    assert_ne!(written, legacy);
    std::fs::remove_file(&legacy_path).unwrap();
    assert_ne!(legacy, usage_revision_for_paths(paths));
    assert_ne!(
        absent,
        usage_revision_for_paths(vec![dir.path().join("other.sqlite3")])
    );
}

fn route(method: &str) -> ModelRoute {
    ModelRoute {
        catalog_metadata: None,
        model: "test-model".into(),
        provider: "OpenAI".into(),
        api_method: method.into(),
        available: true,
        detail: String::new(),
        cheapness: None,
        usage: None,
    }
}

#[test]
fn continuations_count_once_per_turn_and_route_and_survive_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("usage.sqlite3");
    let db = open(&path, 10).unwrap();
    let oauth = route("openai-oauth");
    assert_eq!(record_at(&db, "turn-1", &oauth, 20).unwrap().count, 1);
    let continued = record_at(&db, "turn-1", &oauth, 30).unwrap();
    assert_eq!(continued.count, 1);
    assert_eq!(continued.last_used_unix_secs, Some(30));
    assert_eq!(
        record_at(&db, "turn-1", &oauth, 25)
            .unwrap()
            .last_used_unix_secs,
        Some(30)
    );
    assert_eq!(record_at(&db, "turn-2", &oauth, 40).unwrap().count, 2);
    assert_eq!(
        record_at(&db, "turn-1", &route("openai-api"), 40)
            .unwrap()
            .count,
        1
    );
    drop(db);
    let db = open(&path, 50).unwrap();
    let resumed = record_at(&db, "turn-2", &oauth, 60).unwrap();
    assert_eq!(resumed.count, 2);
    assert_eq!(resumed.tracking_started_unix_secs, Some(10));
    assert_eq!(resumed.selection_count, 0);
}

#[test]
fn concurrent_connections_do_not_lose_turns() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("usage.sqlite3");
    drop(open(&path, 1).unwrap());
    let workers: Vec<_> = (0..8)
        .map(|i| {
            let path = path.clone();
            std::thread::spawn(move || {
                let db = open(&path, 1).unwrap();
                record_at(&db, &format!("turn-{i}"), &route("openai-oauth"), 2 + i).unwrap();
            })
        })
        .collect();
    for worker in workers {
        worker.join().unwrap();
    }
    let result = record_at(
        &open(&path, 10).unwrap(),
        "turn-0",
        &route("openai-oauth"),
        10,
    )
    .unwrap();
    assert_eq!(result.count, 8);
}

#[test]
fn legacy_selections_are_separate_and_efforts_aggregate() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("model_picker_usage.json");
    let contents = serde_json::json!({"version":1,"selections":{
        "test-model\u{1f}OpenAI\u{1f}openai-api\u{1f}high": {"count":3,"last_selected_unix_secs":40},
        "test-model\u{1f}OpenAI\u{1f}openai-api-key\u{1f}low": {"count":2,"last_selected_unix_secs":20},
        "bad-key": {"count":100,"last_selected_unix_secs":99}
    }});
    std::fs::write(&path, contents.to_string()).unwrap();
    let entries = legacy_selections(&path);
    assert_eq!(entries.len(), 1);
    let usage = &entries[&key("test-model", "OpenAI", "openai-api-key")];
    assert_eq!(usage.selection_count, 5);
    assert_eq!(usage.last_selected_unix_secs, Some(40));
    assert_eq!(usage.count, 0);
    assert_eq!(usage.last_used_unix_secs, None);
    assert_eq!(usage.tracking_started_unix_secs, None);
    std::fs::write(&path, "corrupt").unwrap();
    assert!(legacy_selections(&path).is_empty());
    std::fs::write(&path, r#"{"version":2,"selections":{}}"#).unwrap();
    assert!(legacy_selections(&path).is_empty());
}

#[test]
fn aliases_normalize_without_collapsing_distinct_routes() {
    assert_eq!(
        key("m", "Claude", "claude-api"),
        key("m", "Anthropic", "anthropic-api-key")
    );
    assert_ne!(
        key("m", "OpenAI", "openai-api"),
        key("m", "OpenAI", "openai-oauth")
    );
    assert_ne!(
        key("m", "NIM", "openai-compatible:nim"),
        key("m", "NIM", "openai-compatible:other")
    );
}
