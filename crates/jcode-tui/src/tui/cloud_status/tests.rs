// Purpose: Check metric parsing, CPU deltas, stale success retention and directory transport limits.
// Invariants: Use synthetic samples and local shell execution. Preserve last-good snapshots after failures.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/cloud_status/tests.rs
// ├── crates/jcode-tui/src/tui/cloud_git.rs
// ├── crates/jcode-tui/src/tui/cloud_git/transport.rs
// ├── crates/jcode-tui/src/tui/cloud_status.rs
// ├── external: python3 [test]
// ├── external: sh [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;
#[test]
fn complete_sample_and_individually_invalid_fields() {
    let previous = CpuTicks {
        total: 100,
        idle: 50,
    };
    let (stats, _) = parse(b"jcode-machine-v1\0machine\n\0cpu 50 0 30 100 20 0 0 0\ncpu0 1\n\0MemTotal: 200 kB\nMemAvailable: 80 kB\n\x001000 600\x00123.75 2\0", Some(previous)).unwrap();
    assert_eq!(stats.hostname.as_deref(), Some("machine"));
    assert_eq!(stats.cpu_percent, Some(30.0));
    assert_eq!(stats.memory_available_bytes, Some(80 * 1024));
    assert_eq!(stats.disk_total_bytes, Some(1000 * 1024));
    let (invalid, ticks) = parse(b"jcode-machine-v1\0host\0cpu 18446744073709551615 1 0 0\n\0MemTotal: 18446744073709551615 kB\nMemAvailable: 8 MB\n\0bad 2\0-1.0 0\0", None).unwrap();
    assert_eq!(invalid.hostname.as_deref(), Some("host"));
    assert_eq!(ticks, None);
    assert_eq!(invalid.memory_total_bytes, None);
    assert_eq!(invalid.memory_available_bytes, None);
    assert_eq!(invalid.disk_total_bytes, None);
    assert_eq!(invalid.disk_available_bytes, Some(2048));
    assert_eq!(invalid.uptime_secs, None);
    assert_eq!(
        cpu_percent(
            previous,
            CpuTicks {
                total: 110,
                idle: 100
            }
        ),
        None
    );
}

#[test]
fn partial_invalid_and_cpu_deltas() {
    let (stats, ticks) = parse(b"jcode-machine-v1\0host\ncpu?\0cpu 10 0 20 70 0 0 0 0 100 100\ncpu0 1\ncpu1 1\n\0MemTotal: 10 kB\nMemAvailable: invalid kB\n\x00100 20\x00123.5 2\0", None).unwrap();
    assert_eq!(stats.hostname, None);
    assert_eq!(stats.cpu_count, Some(2));
    assert_eq!(stats.cpu_percent, None);
    assert_eq!(
        ticks,
        Some(CpuTicks {
            total: 100,
            idle: 70
        })
    );
    assert_eq!(stats.memory_total_bytes, Some(10240));
    assert_eq!(stats.memory_available_bytes, None);
    assert_eq!(stats.disk_available_bytes, Some(20480));
    assert_eq!(stats.uptime_secs, Some(123));
    assert_eq!(
        cpu_percent(
            ticks.unwrap(),
            CpuTicks {
                total: 200,
                idle: 95
            }
        ),
        Some(75.0)
    );
    assert_eq!(cpu_percent(ticks.unwrap(), ticks.unwrap()), None);
    assert_eq!(
        cpu_percent(ticks.unwrap(), CpuTicks { total: 1, idle: 0 }),
        None
    );
    assert!(parse(b"bad", None).is_none());
    let (empty, _) = parse(b"jcode-machine-v1\0\0\0\0\0\0", None).unwrap();
    assert_eq!(empty, CloudMachineStats::default());
    assert!(gather(None).is_none());
}
#[test]
fn failure_retains_stale_success() {
    let now = SystemTime::UNIX_EPOCH;
    let mut info = CloudStatusInfo {
        host: "host".into(),
        remote_dir: "/repo".into(),
        local_dir: None,
        local_is_source: false,
        started_at: now,
        last_success: None,
        probe_duration_ms: None,
        state: CloudProbeState::Loading,
        machine: None,
        last_transfer_at: None,
        directories: None,
        directories_stale: false,
    };
    apply_result(
        &mut info,
        Some(CloudMachineStats::default()),
        Duration::from_millis(20),
        now,
    );
    assert_eq!(info.state, CloudProbeState::Ready);
    apply_result(
        &mut info,
        None,
        Duration::from_secs(12),
        now + Duration::from_secs(20),
    );
    assert_eq!(info.state, CloudProbeState::Unavailable);
    assert_eq!(info.last_success, Some(now));
    assert!(info.machine.is_some());
    assert_eq!(info.probe_duration_ms, Some(12000));
}
#[test]
fn directory_snapshot_validation_and_failure_retains_last_good() {
    let bytes = br#"{"entries":[{"path":"~/project","agents":3,"busy":2}],"truncated":false,"current_path":"~/project"}"#;
    let snapshot = parse_directories(bytes).unwrap();
    assert_eq!(snapshot.entries[0].agents, 3);
    assert_eq!(snapshot.current_path.as_deref(), Some("~/project"));
    for invalid in [
        br#"{"entries":[{"path":"x","agents":1,"busy":2}],"truncated":false}"#.as_slice(),
        br#"{"entries":[{"path":"","agents":0,"busy":0}],"truncated":false}"#.as_slice(),
        br#"{"entries":[],"truncated":"false"}"#.as_slice(),
        b"not json".as_slice(),
    ] {
        assert!(parse_directories(invalid).is_none());
    }
    let mut info = CloudStatusInfo {
        host: "vm".into(),
        remote_dir: "/project".into(),
        local_dir: None,
        local_is_source: false,
        started_at: SystemTime::UNIX_EPOCH,
        last_success: None,
        probe_duration_ms: None,
        state: CloudProbeState::Ready,
        machine: None,
        last_transfer_at: None,
        directories: None,
        directories_stale: false,
    };
    apply_directories(&mut info, Some(snapshot.clone()));
    assert!(!info.directories_stale);
    apply_directories(&mut info, None);
    assert!(info.directories_stale);
    assert_eq!(info.directories.as_ref(), Some(&snapshot));
    // A successful resource probe must not clear an inventory failure.
    apply_result(
        &mut info,
        Some(CloudMachineStats::default()),
        Duration::ZERO,
        SystemTime::now(),
    );
    assert!(info.directories_stale);
    apply_directories(&mut info, Some(CloudDirectorySnapshot::default()));
    assert!(!info.directories_stale);
    assert!(info.directories.unwrap().entries.is_empty());
}

#[tokio::test]
async fn directory_script_runs_through_real_shell_transport() {
    let home = tempfile::tempdir().unwrap();
    let project = home.path().join("project ' 雲");
    std::fs::create_dir(&project).unwrap();
    let mut command = super::super::cloud_git::script_command(
        None,
        None,
        project.to_str().unwrap(),
        &directories_script(None),
    );
    command.env("HOME", home.path());
    command.env("JCODE_HOME", home.path().join(".jcode"));
    let (status, bytes) =
        super::super::cloud_git::bounded_output(command, Duration::from_secs(8), 1024 * 1024)
            .await
            .expect("bounded directory probe");
    assert!(status.success());
    let snapshot = parse_directories(&bytes).expect("valid directory wire response");
    assert_eq!(snapshot.current_path.as_deref(), Some("~/project ' 雲"));
    assert!(
        snapshot
            .entries
            .iter()
            .any(|entry| entry.path == "~/project ' 雲" && entry.agents == 0)
    );
}

#[tokio::test]
async fn bounded_transport_timeout_and_output_cap() {
    let cmd = super::super::cloud_git::script_command(None, None, "/", "sleep 30");
    let start = std::time::Instant::now();
    assert!(
        super::super::cloud_git::bounded_output(cmd, Duration::from_millis(40), 100)
            .await
            .is_none()
    );
    assert!(start.elapsed() < Duration::from_secs(2));
    let cmd = super::super::cloud_git::script_command(None, None, "/", "printf '123456'");
    assert!(
        super::super::cloud_git::bounded_output(cmd, Duration::from_secs(1), 5)
            .await
            .is_none()
    );
    // Test fixed script framing without sampling the local host's process data.
    assert!(SCRIPT.contains("jcode-machine-v1"));
}
