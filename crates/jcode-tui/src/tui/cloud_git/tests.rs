// Purpose: Check independent repositories, unusual paths, timeouts, compression and SSH quoting.
// Invariants: Use temporary repositories and inspect constructed SSH arguments without connecting to a host.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/cloud_git/tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui/src/tui/cloud_git.rs
// ├── crates/jcode-tui/src/tui/cloud_git/transport.rs
// ├── external: git [test]
// ├── external: sh [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;
#[test]
fn snapshot_handles_rename_newline_and_independent_counts() {
    let info = parse(b"jcode-git-v1\0/repo\0main\x002 3\0R  new name\0old name\0?? a\nb\0 M tracked\0\x001\t2\ttracked\n").unwrap();
    assert_eq!(
        (info.staged, info.modified, info.untracked, info.dirty_total),
        (1, 1, 1, 3)
    );
    assert_eq!(info.dirty_files[1].path, "a\nb");
    assert_eq!(
        (
            info.ahead,
            info.behind,
            info.added_total,
            info.removed_total
        ),
        (2, 3, 1, 2)
    );
    assert!(parse(b"bad response").is_none());
    assert!(parse(b"jcode-git-v1\0/repo\0main\x000 0\0 M truncated").is_none());
}
#[tokio::test]
async fn live_independent_repositories_and_missing_path() {
    let local = tempfile::tempdir().unwrap();
    let cloud = tempfile::tempdir().unwrap();
    for dir in [local.path(), cloud.path()] {
        assert!(
            jcode_env::command("git")
                .args(["init", "-q"])
                .arg(dir)
                .status()
                .unwrap()
                .success()
        );
    }
    std::fs::write(local.path().join("local-only"), "local\n").unwrap();
    std::fs::write(cloud.path().join("cloud-only"), "remote\n").unwrap();
    let RepoState::Ready(local_info) =
        probe(command(None, None, local.path().to_str().unwrap())).await
    else {
        panic!("local probe")
    };
    let RepoState::Ready(cloud_info) =
        probe(command(None, None, cloud.path().to_str().unwrap())).await
    else {
        panic!("cloud probe")
    };
    assert_eq!(local_info.dirty_files[0].path, "local-only");
    assert_eq!(cloud_info.dirty_files[0].path, "cloud-only");
    std::fs::remove_file(cloud.path().join("cloud-only")).unwrap();
    let RepoState::Ready(clean) = probe(command(None, None, cloud.path().to_str().unwrap())).await
    else {
        panic!("clean probe")
    };
    assert_eq!(clean.dirty_total, 0);
    assert_eq!(
        probe(command(None, None, "/nonexistent/jcode-git-probe")).await,
        RepoState::Unavailable
    );
    let no_repo = tempfile::tempdir().unwrap();
    assert_eq!(
        probe(command(None, None, no_repo.path().to_str().unwrap())).await,
        RepoState::NoRepository
    );
}
#[tokio::test]
async fn failed_or_oversized_probes_never_look_clean_and_timeout_is_bounded() {
    let mut failed = jcode_env::tokio_command("sh");
    failed
        .args([
            "-c",
            "printf 'jcode-git-v1\\000/repo\\000main\\0000 0\\000\\000'; exit 1",
        ])
        .stdout(std::process::Stdio::piped());
    assert_eq!(probe(failed).await, RepoState::Unavailable);
    let mut oversized = jcode_env::tokio_command("sh");
    oversized
        .args(["-c", "head -c 1048577 /dev/zero"])
        .stdout(std::process::Stdio::piped());
    assert_eq!(probe(oversized).await, RepoState::Unavailable);
    let mut stalled = jcode_env::tokio_command("sh");
    stalled
        .args(["-c", "sleep 30"])
        .stdout(std::process::Stdio::piped());
    let start = std::time::Instant::now();
    assert_eq!(
        probe_with_timeout(stalled, Duration::from_millis(40)).await,
        RepoState::Unavailable
    );
    assert!(start.elapsed() < Duration::from_secs(2));
}

#[test]
fn transcript_compression_does_not_change_workspace_probe_transport() {
    let config = std::path::Path::new("/private/config");
    let args = |cmd: tokio::process::Command| {
        cmd.as_std()
            .get_args()
            .map(|s| s.to_string_lossy().to_string())
            .collect::<Vec<_>>()
    };
    let compressed = args(compressed_script_command(
        Some("cloud-host"),
        Some(config),
        "session",
        "printf test",
    ));
    let ordinary = args(script_command(
        Some("cloud-host"),
        Some(config),
        "session",
        "printf test",
    ));
    assert_eq!(compressed[0], "-C");
    assert_eq!(&compressed[1..], ordinary.as_slice());
    assert!(
        compressed
            .iter()
            .any(|arg| arg == "StrictHostKeyChecking=yes")
    );
}

#[test]
fn managed_cloud_reads_borrow_mux_but_custom_transports_remain_isolated() {
    let _lock = crate::storage::lock_test_env();
    let home = crate::storage::jcode_dir().unwrap();
    let managed = home.join("cloud/ssh_config");
    for (host, config, borrow) in [
        ("jcode-cloud", managed.as_path(), true),
        ("custom-host", managed.as_path(), false),
        (
            "jcode-cloud",
            std::path::Path::new("/private/config"),
            false,
        ),
    ] {
        let cmd = compressed_script_command(Some(host), Some(config), "session", "true");
        let args: Vec<_> = cmd
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy())
            .collect();
        assert_eq!(args.iter().any(|a| a == "-S"), !borrow);
        assert!(args.iter().any(|a| a == "ControlMaster=no"));
        assert!(!args.iter().any(|a| a == "ControlMaster=auto"));
        assert!(args.iter().any(|a| a == "ClearAllForwardings=yes"));
    }
}

#[test]
fn ssh_command_quotes_workspace_and_reuses_private_config() {
    let cmd = command(
        Some("cloud-host"),
        Some(std::path::Path::new("/private/config")),
        "/repo/a'b",
    );
    let args: Vec<_> = cmd
        .as_std()
        .get_args()
        .map(|s| s.to_string_lossy().to_string())
        .collect();
    assert_eq!(&args[..2], ["-F", "/private/config"]);
    assert!(args.last().unwrap().ends_with("'/repo/a'\\''b'"));
    assert!(args.iter().any(|s| s == "BatchMode=yes"));
    assert!(args.iter().any(|s| s == "ForwardX11=no"));
    assert!(args.iter().any(|s| s == "Tunnel=no"));
    assert!(args.iter().any(|s| s == "AddKeysToAgent=no"));
    assert!(args.iter().any(|s| s == "UpdateHostKeys=no"));
}
