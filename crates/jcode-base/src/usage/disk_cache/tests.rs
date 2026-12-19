// Purpose: Run isolated writers and probes against a common Claude usage store.
// Invariants: Keep the worker test address stable and coordinate processes through a private home.
// Outbound module/file tree:
// crates/jcode-base/src/usage/disk_cache/tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/usage/disk_cache.rs
// ├── crates/jcode-base/src/usage/disk_cache/tests/deadlines.rs
// ├── crates/jcode-base/src/usage/flight.rs
// ├── crates/jcode-base/src/usage/model.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;
use std::fs::OpenOptions;

const WORKER_ENV: &str = "JCODE_USAGE_CACHE_TEST_WORKER";

// Run this test in isolated copies of the real test executable. It never
// reads a user's credentials or contacts a provider.
#[test]
fn subprocess_worker() {
    let Ok(mode) = jcode_env::var(WORKER_ENV) else {
        return;
    };
    let root = crate::storage::jcode_dir().unwrap();
    let started = Instant::now();
    while !root.join("start-workers").exists() {
        assert!(started.elapsed() < Duration::from_secs(15));
        std::thread::sleep(Duration::from_millis(5));
    }
    if mode == "writes" {
        let index = jcode_env::var("JCODE_USAGE_CACHE_TEST_INDEX").unwrap();
        for entry in 0..20 {
            store_success(&format!("label:worker-{index}-{entry}"), &sample());
        }
    } else {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let key = "label:subprocess-flight".to_string();
            let data = super::super::flight::fetch(key.clone(), || async {
                use std::io::Write;
                let mut counter = OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(root.join("probes"))
                    .unwrap();
                counter.write_all(b"probe\n").unwrap();
                tokio::time::sleep(Duration::from_millis(100)).await;
                super::super::cache_anthropic_usage_failure(
                    key,
                    "Usage API error (429 Too Many Requests)".into(),
                )
            })
            .await
            .unwrap();
            assert_eq!(data.five_hour, 0.4);
            assert!(data.last_error.unwrap().contains("429"));
        });
    }
}

fn run_workers(mode: &str, count: usize) {
    let root = crate::storage::jcode_dir().unwrap();
    let mut workers = Vec::new();
    for index in 0..count {
        workers.push(
            jcode_env::command(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "usage::disk_cache::tests::subprocess_worker",
                    "--nocapture",
                ])
                .env(WORKER_ENV, mode)
                .env("JCODE_USAGE_CACHE_TEST_INDEX", index.to_string())
                .env("JCODE_HOME", &root)
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap(),
        );
    }
    std::fs::write(root.join("start-workers"), b"ready").unwrap();
    for worker in workers {
        let output = worker.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "fixture worker failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn subprocess_updates_preserve_every_account() {
    with_home(|| {
        run_workers("writes", 6);
        let map = load();
        assert_eq!(map.len(), 120);
        for index in 0..6 {
            for entry in 0..20 {
                assert!(map.contains_key(&format!("label:worker-{index}-{entry}")));
            }
        }
    });
}

#[test]
fn subprocess_probes_coalesce_and_share_rate_limit_backoff() {
    with_home(|| {
        let mut map = HashMap::new();
        map.insert(
            "label:subprocess-flight".to_string(),
            Entry {
                last_good: Some(Snapshot {
                    fetched_unix_ms: now_ms() - 1_000_000,
                    five_hour: 0.4,
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        crate::storage::write_json_secret(&path().unwrap(), &map).unwrap();
        run_workers("probe", 6);
        assert_eq!(
            std::fs::read_to_string(crate::storage::jcode_dir().unwrap().join("probes")).unwrap(),
            "probe\n"
        );
        let data = fresh("label:subprocess-flight").unwrap();
        assert_eq!(data.five_hour, 0.4);
        assert!(data.last_error.unwrap().contains("429"));
    });
}

fn with_home<T>(f: impl FnOnce() -> T) -> T {
    let _guard = crate::storage::lock_test_env();
    let dir = tempfile::tempdir().unwrap();
    let previous = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", dir.path());
    let result = f();
    match previous {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
    result
}

fn sample() -> UsageData {
    UsageData {
        five_hour: 0.4,
        seven_day: 0.2,
        five_hour_resets_at: Some("2999-01-01T00:00:00Z".into()),
        ..Default::default()
    }
}

mod deadlines;
