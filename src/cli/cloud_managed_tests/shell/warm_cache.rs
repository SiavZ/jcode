// Purpose: Check when the script reuses an earlier verification.
// Invariants: A changed, expired or failed install is verified again.
// Outbound module/file tree:
// src/cli/cloud_managed_tests/shell/warm_cache.rs
// ├── external: std [test]
// └── src/cli/cloud_managed_tests/shell.rs
use super::*;
use std::time::Instant;

#[test]
fn warm_preparation_reuses_only_verified_unchanged_capabilities() {
    let f = Fixture::new();
    f.installed(true);
    let start = Instant::now();
    let cold = f.run(Some("v0.99.1"));
    let cold_elapsed = start.elapsed();
    assert!(
        cold.status.success(),
        "{}",
        String::from_utf8_lossy(&cold.stderr)
    );
    let probes = f.dir.path().join("probes");
    let cold_probes = std::fs::read_to_string(&probes).unwrap();
    let cache = f
        .dir
        .path()
        .join(".local/share/jcode/cloud-releases/.capabilities-ok");
    let cold_evidence = std::fs::read(&cache).unwrap();
    assert_eq!(
        cold_probes.lines().filter(|l| l.contains("cloud ")).count(),
        18
    );
    std::fs::write(&probes, "").unwrap();
    let start = Instant::now();
    let warm = f.run(Some("v0.99.1"));
    let warm_elapsed = start.elapsed();
    assert!(
        warm.status.success(),
        "{}",
        String::from_utf8_lossy(&warm.stderr)
    );
    let warm_probes = std::fs::read_to_string(&probes).unwrap();
    assert_eq!(
        warm_probes.lines().filter(|l| l.contains("cloud ")).count(),
        0
    );
    assert_eq!(
        warm_probes
            .lines()
            .filter(|l| l.contains("--version"))
            .count(),
        2
    );
    let stderr = String::from_utf8_lossy(&warm.stderr);
    assert!(stderr.contains("capability cache warm=1"));
    assert_eq!(std::fs::read(&cache).unwrap(), cold_evidence);
    for stage in [
        "lock_wait",
        "cache_verification",
        "runtime_policy_and_preparation",
        "final_verification",
    ] {
        assert!(stderr.contains(&format!("[cloud prepare timing] {stage} ")));
    }
    eprintln!(
        "representative generated-shell fixture: cold={cold_elapsed:?} (18 capability executions), warm={warm_elapsed:?} (0 capability executions, 2 version checks)"
    );

    // Adjacent library changes invalidate wrapper evidence as well.
    std::fs::write(f.dir.path().join("opt/libfixture.so"), "changed").unwrap();
    let changed = f.run(Some("v0.99.1"));
    assert!(changed.status.success());
    assert!(String::from_utf8_lossy(&changed.stderr).contains("capability cache warm=0"));

    // The release policy is still evaluated on a warm host.
    f.artifact(true, false, None);
    let upgraded = f.run(Some("v0.99.123"));
    assert!(
        upgraded.status.success(),
        "{}",
        String::from_utf8_lossy(&upgraded.stderr)
    );
    assert!(f.backend().is_symlink());
}

#[test]
fn concurrent_remote_preparation_probes_once_then_reuses_verified_install() {
    let f = Fixture::new();
    f.installed(true);
    assert!(f.run(Some("v0.99.1")).status.success());
    std::fs::remove_file(
        f.dir
            .path()
            .join(".local/share/jcode/cloud-releases/.capabilities-ok"),
    )
    .unwrap();
    std::fs::write(f.dir.path().join("probes"), "").unwrap();
    let outputs = std::thread::scope(|scope| {
        let first = scope.spawn(|| f.prepared_command().output().unwrap());
        let second = scope.spawn(|| f.prepared_command().output().unwrap());
        [first.join().unwrap(), second.join().unwrap()]
    });
    for output in &outputs {
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    assert_eq!(
        outputs
            .iter()
            .filter(|o| String::from_utf8_lossy(&o.stderr).contains("capability cache warm=1"))
            .count(),
        1
    );
    let probes = std::fs::read_to_string(f.dir.path().join("probes")).unwrap();
    assert_eq!(probes.lines().filter(|l| l.contains("cloud ")).count(), 18);
}

#[test]
fn warm_preparation_expiry_corruption_and_failure_invalidate_evidence() {
    let f = Fixture::new();
    f.installed(true);
    assert!(f.run(Some("v0.99.1")).status.success());
    let cache = f
        .dir
        .path()
        .join(".local/share/jcode/cloud-releases/.capabilities-ok");
    let saved = std::fs::read_to_string(&cache).unwrap();
    let (_, snapshot) = saved.split_once('\n').unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    std::fs::write(&cache, format!("{}\n{snapshot}", now - 121)).unwrap();
    let past_handoff_marker = f.run(Some("v0.99.1"));
    assert!(past_handoff_marker.status.success());
    assert!(
        String::from_utf8_lossy(&past_handoff_marker.stderr).contains("capability cache warm=1")
    );
    std::fs::write(&cache, format!("{}\n{snapshot}", now - 601)).unwrap();
    let expired = f.run(Some("v0.99.1"));
    assert!(expired.status.success());
    assert!(String::from_utf8_lossy(&expired.stderr).contains("capability cache warm=0"));
    for stamp in ["0", "invalid", "9999999999"] {
        let saved = std::fs::read_to_string(&cache).unwrap();
        let (_, snapshot) = saved.split_once('\n').unwrap();
        std::fs::write(&cache, format!("{stamp}\n{snapshot}")).unwrap();
        let output = f.run(Some("v0.99.1"));
        assert!(output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("capability cache warm=0"));
    }
    // A changed binary may not inherit prior capability evidence.
    executable(&f.backend(), &binary("v0.99.1", false, false));
    executable(
        &f.dir.path().join("opt/runtime-update"),
        "#!/bin/sh\nexit 1\n",
    );
    assert!(!f.run(Some("v0.99.1")).status.success());
    assert!(!cache.exists());
}
