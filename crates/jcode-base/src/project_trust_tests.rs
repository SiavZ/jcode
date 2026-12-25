// Purpose: Verify independent scope grants, revocation, digest changes, linked checkout identity and safe terminal output.
// Invariants: Keep corrupt stores untrusted, reject forged checkout links and preserve concurrent grant and revoke updates.
// Outbound module/file tree:
// crates/jcode-base/src/project_trust_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/project_trust.rs
// ├── crates/jcode-base/src/storage/test_support.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: git [test]
// ├── external: serde_json [test]
// └── external: tempfile [test]
use super::*;
use serde_json::json;

struct Env(&'static str, Option<std::ffi::OsString>);

impl Env {
    fn set(key: &'static str, value: impl AsRef<std::ffi::OsStr>) -> Self {
        let previous = jcode_env::var_os(key);
        crate::env::set_var(key, value);
        Self(key, previous)
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        match self.1.take() {
            Some(value) => crate::env::set_var(self.0, value),
            None => crate::env::remove_var(self.0),
        }
    }
}

/// The trust store is in the durable state folder, which `JCODE_RUNTIME_DIR`
/// moves out of the home when the caller has it set.
fn home() -> (tempfile::TempDir, [Env; 2]) {
    let dir = tempfile::tempdir().unwrap();
    let home = Env::set("JCODE_HOME", dir.path());
    let runtime = Env("JCODE_RUNTIME_DIR", jcode_env::var_os("JCODE_RUNTIME_DIR"));
    crate::env::remove_var(runtime.0);
    (dir, [home, runtime])
}

fn git_repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    dir
}

#[test]
fn digest_is_stable_across_key_order_and_prefixed() {
    let a = json!({"b": [1, {"y": 1, "x": 2}], "a": "z"});
    let b = json!({"a": "z", "b": [1, {"x": 2, "y": 1}]});
    assert_eq!(digest_json(&a), digest_json(&b));
    assert!(digest_json(&a).starts_with("sha256:"));
    assert_ne!(digest_json(&a), digest_json(&json!({"a": "z"})));
    assert_eq!(canonical_json(&a), r#"{"a":"z","b":[1,{"x":2,"y":1}]}"#);
}

#[test]
fn grant_check_and_change_detection() {
    let _lock = crate::storage::lock_test_env();
    let (_home, _env) = home();
    let project = git_repo();
    let path = project.path();
    assert_eq!(
        trust_state(path, Scope::Hooks, "sha256:a").unwrap(),
        TrustState::Untrusted
    );
    grant(path, Scope::Hooks, "sha256:a").unwrap();
    assert!(is_trusted(path, Scope::Hooks, "sha256:a"));
    assert_eq!(
        trust_state(path, Scope::Hooks, "sha256:b").unwrap(),
        TrustState::Changed
    );
    assert!(!is_trusted(path, Scope::Hooks, "sha256:b"));
}

#[test]
fn scopes_are_independent() {
    let _lock = crate::storage::lock_test_env();
    let (_home, _env) = home();
    let project = git_repo();
    grant(project.path(), Scope::Mcp, "sha256:m").unwrap();
    assert!(is_trusted(project.path(), Scope::Mcp, "sha256:m"));
    assert!(!is_trusted(project.path(), Scope::Hooks, "sha256:m"));
    assert!(!is_trusted(project.path(), Scope::Agents, "sha256:m"));
    grant(project.path(), Scope::Hooks, "sha256:h").unwrap();
    assert!(revoke(project.path(), Some(Scope::Hooks)).unwrap());
    assert!(is_trusted(project.path(), Scope::Mcp, "sha256:m"));
    assert!(!revoke(project.path(), Some(Scope::Hooks)).unwrap());
    assert!(revoke(project.path(), None).unwrap());
    assert!(!is_trusted(project.path(), Scope::Mcp, "sha256:m"));
    assert!(list().is_empty());
}

#[test]
fn subdirectories_share_the_git_root_key() {
    let _lock = crate::storage::lock_test_env();
    let (_home, _env) = home();
    let project = git_repo();
    let nested = project.path().join("a/b");
    std::fs::create_dir_all(&nested).unwrap();
    grant(&nested, Scope::Hooks, "sha256:x").unwrap();
    assert!(is_trusted(project.path(), Scope::Hooks, "sha256:x"));
    assert_eq!(
        project_root(&nested).unwrap(),
        std::fs::canonicalize(project.path()).unwrap()
    );
}

fn linked_worktree(main: &Path) -> tempfile::TempDir {
    // Mimic `git worktree add`: <main>/.git/worktrees/wt with a commondir file,
    // and a worktree whose `.git` file points at it.
    let admin = main.join(".git/worktrees/wt");
    std::fs::create_dir_all(&admin).unwrap();
    std::fs::write(admin.join("commondir"), "../..\n").unwrap();
    let worktree = tempfile::tempdir().unwrap();
    std::fs::write(
        worktree.path().join(".git"),
        format!("gitdir: {}\n", admin.display()),
    )
    .unwrap();
    // Real git records the worktree's `.git` file in the admin directory.
    std::fs::write(
        admin.join("gitdir"),
        format!("{}\n", worktree.path().join(".git").display()),
    )
    .unwrap();
    worktree
}

#[test]
fn linked_worktree_keys_on_main_checkout_but_digest_must_match() {
    let _lock = crate::storage::lock_test_env();
    let (_home, _env) = home();
    let main = git_repo();
    let worktree = linked_worktree(main.path());
    assert_eq!(
        project_root(worktree.path()).unwrap(),
        std::fs::canonicalize(main.path()).unwrap()
    );
    grant(main.path(), Scope::Hooks, "sha256:same").unwrap();
    assert!(is_trusted(worktree.path(), Scope::Hooks, "sha256:same"));
    assert!(!is_trusted(worktree.path(), Scope::Hooks, "sha256:edited"));
    assert_eq!(
        trust_state(worktree.path(), Scope::Hooks, "sha256:edited").unwrap(),
        TrustState::Changed
    );
}

#[test]
fn forged_worktree_pointer_does_not_inherit_the_main_checkouts_approval() {
    let _lock = crate::storage::lock_test_env();
    let (_home, _env) = home();
    let main = git_repo();
    let _real = linked_worktree(main.path());
    grant(main.path(), Scope::Hooks, "sha256:same").unwrap();

    // An unrelated directory whose `.git` file points at the real admin dir
    // that the main checkout never registered for it.
    let forged = tempfile::tempdir().unwrap();
    std::fs::write(
        forged.path().join(".git"),
        format!(
            "gitdir: {}\n",
            main.path().join(".git/worktrees/wt").display()
        ),
    )
    .unwrap();
    assert_eq!(
        project_root(forged.path()).unwrap(),
        std::fs::canonicalize(forged.path()).unwrap()
    );
    assert!(!is_trusted(forged.path(), Scope::Hooks, "sha256:same"));
}

#[test]
fn reciprocal_metadata_outside_registered_admin_layout_keeps_its_own_root() {
    let main = git_repo();
    let unrelated = tempfile::tempdir().unwrap();
    for admin in [
        unrelated.path().join("admin"),
        main.path().join(".git/worktrees/nested/admin"),
    ] {
        std::fs::create_dir_all(&admin).unwrap();
        let worktree = tempfile::tempdir().unwrap();
        std::fs::write(
            worktree.path().join(".git"),
            format!("gitdir: {}\n", admin.display()),
        )
        .unwrap();
        std::fs::write(
            admin.join("gitdir"),
            format!("{}\n", worktree.path().join(".git").display()),
        )
        .unwrap();
        std::fs::write(
            admin.join("commondir"),
            main.path().join(".git").as_os_str().as_encoded_bytes(),
        )
        .unwrap();
        assert_eq!(
            project_root(worktree.path()).unwrap(),
            std::fs::canonicalize(worktree.path()).unwrap(),
            "reciprocal metadata must also have the repository's registered layout"
        );
    }
}

#[test]
fn real_git_worktree_resolves_to_canonical_main_root() {
    let root = tempfile::tempdir().unwrap();
    let main = root.path().join("main");
    let linked = root.path().join("linked");
    for args in [
        vec!["init", "--quiet", main.to_str().unwrap()],
        vec![
            "-C",
            main.to_str().unwrap(),
            "worktree",
            "add",
            "--quiet",
            "--orphan",
            "-b",
            "fixture-linked",
            linked.to_str().unwrap(),
        ],
    ] {
        let output = jcode_env::command("git").args(args).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    assert_eq!(project_root(&linked).unwrap(), main.canonicalize().unwrap());
    #[cfg(unix)]
    {
        let alias = root.path().join("linked-alias");
        std::os::unix::fs::symlink(&linked, &alias).unwrap();
        assert_eq!(project_root(&alias).unwrap(), main.canonicalize().unwrap());
    }
}

#[test]
fn a_corrupt_store_never_resurrects_a_revoked_approval_from_the_backup() {
    let _lock = crate::storage::lock_test_env();
    let (_home, _env) = home();
    let project = git_repo();
    grant(project.path(), Scope::Hooks, "sha256:a").unwrap();
    // The second save leaves the first (approved) state in the .bak file.
    grant(project.path(), Scope::Mcp, "sha256:m").unwrap();
    revoke(project.path(), Some(Scope::Hooks)).unwrap();
    let path = store_path();
    std::fs::write(&path, "{ not json").unwrap();
    assert!(!is_trusted(project.path(), Scope::Hooks, "sha256:a"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ not json");
}

#[test]
fn concurrent_grants_and_revokes_do_not_lose_updates() {
    let _lock = crate::storage::lock_test_env();
    let (_home, _env) = home();
    let keep = git_repo();
    let drop = git_repo();
    grant(drop.path(), Scope::Hooks, "sha256:d").unwrap();
    let keep_path = keep.path().to_path_buf();
    let drop_path = drop.path().to_path_buf();
    let threads: Vec<_> = (0..8)
        .map(|i| {
            let keep_path = keep_path.clone();
            let drop_path = drop_path.clone();
            std::thread::spawn(move || {
                if i == 0 {
                    revoke(&drop_path, Some(Scope::Hooks)).unwrap();
                } else {
                    grant(&keep_path, Scope::Hooks, "sha256:k").unwrap();
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    assert!(is_trusted(keep.path(), Scope::Hooks, "sha256:k"));
    assert!(
        !is_trusted(drop.path(), Scope::Hooks, "sha256:d"),
        "a concurrent grant must not restore a revoked approval"
    );
}

#[test]
fn unusable_store_fails_closed_and_is_not_overwritten() {
    let _lock = crate::storage::lock_test_env();
    let (_home, _env) = home();
    let project = git_repo();
    grant(project.path(), Scope::Hooks, "sha256:a").unwrap();
    let path = store_path();

    std::fs::write(&path, "{ not json").unwrap();
    assert!(!is_trusted(project.path(), Scope::Hooks, "sha256:a"));
    assert!(grant(project.path(), Scope::Hooks, "sha256:a").is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ not json");

    std::fs::write(&path, r#"{"version":99,"projects":{}}"#).unwrap();
    assert!(!is_trusted(project.path(), Scope::Hooks, "sha256:a"));
    assert!(revoke(project.path(), None).is_err());
}

#[cfg(unix)]
#[test]
fn an_owned_symlinked_state_directory_keeps_approvals() {
    let _lock = crate::storage::lock_test_env();
    let (home, _env) = home();
    let elsewhere = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), home.path().join("state")).unwrap();
    let project = git_repo();

    grant(project.path(), Scope::Mcp, "sha256:m").unwrap();
    assert!(is_trusted(project.path(), Scope::Mcp, "sha256:m"));
    assert!(elsewhere.path().join(STORE_FILE).is_file());
    assert!(revoke(project.path(), Some(Scope::Mcp)).unwrap());
    assert!(!is_trusted(project.path(), Scope::Mcp, "sha256:m"));
}

#[cfg(unix)]
#[test]
fn a_symlinked_state_directory_others_could_retarget_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let _lock = crate::storage::lock_test_env();
    let (home, _env) = home();
    let elsewhere = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), home.path().join("state")).unwrap();
    std::fs::set_permissions(home.path(), std::fs::Permissions::from_mode(0o777)).unwrap();
    let project = git_repo();

    let error = grant(project.path(), Scope::Mcp, "sha256:m").unwrap_err();
    assert!(
        error.to_string().contains("another user could change"),
        "{error:#}"
    );
    assert!(!is_trusted(project.path(), Scope::Mcp, "sha256:m"));
    assert!(!elsewhere.path().join(STORE_FILE).exists());
}

#[test]
fn missing_project_directory_is_untrusted_not_a_panic() {
    let _lock = crate::storage::lock_test_env();
    let (_home, _env) = home();
    assert!(!is_trusted(
        Path::new("/nonexistent/jcode/trust/path"),
        Scope::Hooks,
        "sha256:a"
    ));
}

#[test]
fn safe_terminal_text_escapes_control_and_invisible_characters() {
    assert_eq!(safe_terminal_text("ok"), "ok");
    assert_eq!(safe_terminal_text("a\u{1b}[31mb"), "a\\u{1b}[31mb");
    assert_eq!(safe_terminal_text("x\u{202e}y"), "x\\u{202e}y");
}
