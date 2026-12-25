// Purpose: Exercise private metadata, lease checks, concurrent updates and coordinator migration instructions.
// Invariants: Use isolated roots and restore JCODE_HOME. Check both symlinked ancestors and denied symlinks inside the store.
// Outbound module/file tree:
// crates/jcode-base/src/cloud_environment/tests.rs
// ├── crates/jcode-base/src/cloud_environment.rs
// ├── crates/jcode-base/src/cloud_environment/private_files.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: chrono [test]
// ├── external: tempfile [test]
// └── external: uuid [test]
use super::*;

fn root() -> PathBuf {
    let p = std::env::temp_dir().join(format!("jcode-env-test-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&p).unwrap();
    p.canonicalize().unwrap()
}

struct HomeGuard(Option<std::ffi::OsString>);
impl HomeGuard {
    fn set(path: &Path) -> Self {
        let previous = jcode_env::var_os("JCODE_HOME");
        crate::env::set_var("JCODE_HOME", path);
        Self(previous)
    }
}

impl Drop for HomeGuard {
    fn drop(&mut self) {
        if let Some(previous) = &self.0 {
            crate::env::set_var("JCODE_HOME", previous);
        } else {
            crate::env::remove_var("JCODE_HOME");
        }
    }
}

#[test]
fn environment_root_subdirectory_and_invalid_values() {
    let _guard = crate::storage::lock_test_env();
    let home = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let _home = HomeGuard::set(home.path());
    let project = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    std::fs::create_dir(project.path().join(".git")).unwrap();
    let subdirectory = project.path().join("src/nested");
    std::fs::create_dir_all(&subdirectory).unwrap();
    assert!(save_environment(project.path(), "TEST_TOKEN", "opaque-test-value").unwrap());
    assert_eq!(
        load_environment(project.path()).unwrap(),
        load_environment(&subdirectory).unwrap()
    );
    assert_eq!(
        load_environment(&subdirectory)
            .unwrap()
            .get("TEST_TOKEN")
            .map(String::as_str),
        Some("opaque-test-value")
    );
    let relative = environment_relative(project.path()).unwrap();
    replace_private(
        home.path(),
        &relative,
        br#"{"TEST_TOKEN":"bad\u0000value"}"#,
    )
    .unwrap();
    assert!(load_environment(&subdirectory).is_err());
}

#[test]
fn concurrent_manifest_and_environment_updates_are_not_lost() {
    let _guard = crate::storage::lock_test_env();
    let home = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let _home = HomeGuard::set(home.path());
    let project = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    std::fs::create_dir(project.path().join(".git")).unwrap();
    let barrier = std::sync::Barrier::new(12);
    std::thread::scope(|scope| {
        for i in 0..12 {
            let barrier = &barrier;
            let root = project.path();
            scope.spawn(move || {
                barrier.wait();
                let name = format!("TEST_VAR_{i}");
                save_requirement(root, &Resource::EnvVar { name: name.clone() }).unwrap();
                assert!(save_environment(root, &name, "test-value").unwrap());
            });
        }
    });
    assert_eq!(
        load_manifest(project.path()).unwrap().requirements.len(),
        12
    );
    assert_eq!(load_environment(project.path()).unwrap().len(), 12);
    assert!(!save_environment(project.path(), "TEST_VAR_0", "replacement").unwrap());
    assert_eq!(
        load_environment(project.path()).unwrap()["TEST_VAR_0"],
        "test-value"
    );
}

#[test]
fn group_guidance_keeps_callback_with_coordinator() {
    let coordinator = group_migration_guidance("root", "root");
    let member = group_migration_guidance("worker", "root");
    assert!(coordinator.contains("sync saved requirements once for the group"));
    assert!(coordinator.contains("do not claim setup succeeded until verified"));
    assert!(coordinator.contains("session, destination, epoch"));
    assert!(member.contains("Coordinator root"));
    assert!(member.contains("do not independently repeat workspace setup"));
    assert!(member.contains("Group membership does not grant callback authorization"));
    assert!(!member.contains("jcode cloud env push"));
}

#[test]
#[cfg(unix)]
fn workspace_hydration_lock_is_shared_and_released() {
    let _guard = crate::storage::lock_test_env();
    let home = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let _home = HomeGuard::set(home.path());
    let project = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    std::fs::create_dir(project.path().join(".git")).unwrap();
    let nested = project.path().join("nested");
    std::fs::create_dir(&nested).unwrap();
    let guard = lock_workspace_hydration(project.path()).unwrap();
    let relative = environment_relative(&nested)
        .unwrap()
        .with_extension("hydrate.lock");
    let contender = std::fs::File::open(home.path().join(relative)).unwrap();
    assert!(!jcode_sys::try_lock_exclusive(&contender).unwrap());
    // Hydration does not recursively acquire the map lock.
    assert!(save_environment(&nested, "TEST_TOKEN", "test-value").unwrap());
    drop(guard);
    // Waits: a child another test is starting may hold a copy until its exec.
    contender.lock().unwrap();
}

#[test]
fn shared_guidance_preserves_local_replacement_role() {
    let migration = migration_guidance("session-test");
    let replacement = replacement_guidance(Some("test-host"));
    assert!(migration.contains(parity_guidance()));
    assert!(replacement.contains(parity_guidance()));
    assert!(replacement.contains("still the LOCAL agent"));
    assert!(replacement.contains("Run the local push yourself"));
    assert!(replacement.contains("test-host"));
}

#[test]
fn traversal_and_secret_requests_rejected() {
    for path in [
        "../secret",
        "/etc/passwd",
        ".git/config",
        ".jcode/auth",
        "a/../../b",
        "a\\b",
    ] {
        assert!(validate_resource(&Resource::ProjectFile { path: path.into() }).is_err());
    }
    for raw in [
        br#"{"action":"status","value":"secret"}"#.as_slice(),
        br#"{"action":"sync","content":"secret"}"#,
        br#"{"action":"shell"}"#,
        br#"{"action":"fetch"}"#,
    ] {
        assert!(parse_request(raw).is_err());
    }
    assert!(parse_request(br#"{"action":"status"}"#).is_ok());
    assert!(parse_request(br#"{"action":"sync"}"#).is_ok());
    for kind in ["OPENSSH ", "RSA ", "EC ", "DSA ", "", "ENCRYPTED "] {
        let header = format!("-----BEGIN {kind}PRIVATE KEY-----");
        assert!(validate_project_bytes(header.as_bytes()).is_err(), "{kind}");
        assert!(validate_environment_value(&header).is_err(), "{kind}");
    }
    assert!(
        validate_resource(&Resource::EnvVar {
            name: "SSH_PRIVATE_KEY".into()
        })
        .is_err()
    );
    assert!(credential_paths("ssh").is_err());
    assert!(
        parse_request(
            br#"{"action":"fetch","resource":{"kind":"env_var","name":"TOKEN","value":"secret"}}"#
        )
        .is_err()
    );
}

#[test]
fn opaque_publish_and_metadata() {
    let root = root();
    assert!(publish_private(&root, Path::new("nested/blob"), b"\0secret\xff").unwrap());
    assert!(!publish_private(&root, Path::new("nested/blob"), b"replacement").unwrap());
    assert_eq!(
        read_private(&root, Path::new("nested/blob")).unwrap(),
        b"\0secret\xff"
    );
    save_requirement(
        &root,
        &Resource::EnvVar {
            name: "TOKEN".into(),
        },
    )
    .unwrap();
    save_requirement(&root, &Resource::Credential { name: "aws".into() }).unwrap();
    let metadata = std::fs::read_to_string(root.join(manifest_path())).unwrap();
    assert!(!metadata.contains("secret"));
    assert_eq!(load_manifest(&root).unwrap().requirements.len(), 2);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(root.join("nested/blob"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn existing_credentials_are_preserved() {
    let root = root();
    let path = Path::new(credential_paths("aws").unwrap()[0]);
    assert!(publish_private(&root, path, b"existing-secret").unwrap());
    assert!(!publish_private(&root, path, b"incoming-secret").unwrap());
    assert_eq!(read_private(&root, path).unwrap(), b"existing-secret");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
#[cfg(unix)]
fn symlinks_denied() {
    let root = root();
    std::os::unix::fs::symlink("/tmp", root.join("escape")).unwrap();
    assert!(publish_private(&root, Path::new("escape/value"), b"secret").is_err());
    assert!(read_private(&root, Path::new("escape/value")).is_err());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
#[cfg(unix)]
fn home_behind_symlinked_parent_is_allowed_but_store_symlinks_are_not() {
    let _guard = crate::storage::lock_test_env();
    let real = root();
    let link_parent = root();
    std::os::unix::fs::symlink(&real, link_parent.join("linked")).unwrap();
    // The home's own location goes through a symlink, like /var -> /private/var.
    let home = link_parent.join("linked/home");
    let _home = HomeGuard::set(&home);
    let project = root();
    std::fs::create_dir(project.join(".git")).unwrap();

    assert!(load_environment(&project).unwrap().is_empty());
    assert!(save_environment(&project, "TEST_TOKEN", "opaque-test-value").unwrap());
    assert_eq!(
        load_environment(&project)
            .unwrap()
            .get("TEST_TOKEN")
            .map(String::as_str),
        Some("opaque-test-value")
    );
    assert!(
        real.join("home")
            .join(environment_relative(&project).unwrap())
            .is_file()
    );

    // A symlink planted inside the store is still refused: leaf file...
    let relative = environment_relative(&project).unwrap();
    let file = real.join("home").join(&relative);
    let decoy = real.join("decoy.json");
    std::fs::write(&decoy, br#"{"TEST_TOKEN":"planted"}"#).unwrap();
    std::fs::remove_file(&file).unwrap();
    std::os::unix::fs::symlink(&decoy, &file).unwrap();
    assert!(load_environment(&project).is_err());
    assert!(save_environment(&project, "OTHER_TOKEN", "value").is_err());
    // ...and a store-owned subdirectory.
    let dir = real.join("home/cloud-environment");
    std::fs::remove_dir_all(&dir).unwrap();
    std::os::unix::fs::symlink(&real, &dir).unwrap();
    assert!(load_environment(&project).is_err());
    assert!(save_environment(&project, "OTHER_TOKEN", "value").is_err());
    assert_eq!(
        std::fs::read(&decoy).unwrap(),
        br#"{"TEST_TOKEN":"planted"}"#
    );

    for dir in [real, link_parent, project] {
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn lease_expiry_and_return() {
    let root = root();
    let now = chrono::Utc::now();
    let mut lease = crate::storage::SessionLease {
        session_id: "id".into(),
        epoch: 1,
        away_host: Some("remote".into()),
        repo_root: Some(root.to_str().unwrap().into()),
        last_sync_snapshot: None,
        last_sync_head: None,
        updated_at: now.to_rfc3339(),
    };
    assert!(validate_lease(&lease, "id", "remote", now).is_ok());
    assert!(validate_lease_with_timeout(&lease, "id", "remote", now, 0).is_err());
    let later = now + chrono::Duration::hours(2);
    assert!(validate_lease_with_timeout(&lease, "id", "remote", later, 900).is_err());
    assert!(validate_lease_with_timeout(&lease, "id", "remote", later, 86400).is_ok());
    assert!(validate_lease_with_timeout(&lease, "id", "remote", later, 7200).is_err());
    assert!(validate_lease(&lease, "id", "wrong", now).is_err());
    assert!(
        validate_lease(
            &lease,
            "id",
            "remote",
            now - chrono::Duration::milliseconds(1)
        )
        .is_err()
    );
    let epoch = lease.epoch;
    lease.epoch = 0;
    assert!(validate_lease(&lease, "id", "remote", now).is_err());
    lease.epoch = epoch;
    assert!(
        validate_lease(
            &lease,
            "id",
            "remote",
            now + chrono::Duration::seconds(local_access_seconds())
        )
        .is_err()
    );
    lease.away_host = None;
    assert!(validate_lease(&lease, "id", "remote", now).is_err());
    std::fs::remove_dir_all(root).unwrap();
}
