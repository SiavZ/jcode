// Purpose: Exercise worktree discovery, target selection, platform build commands and wrapper resolution.
// Invariants: Require native Cargo arguments on Windows and leave ambiguous wrapper payloads unresolved.
// Outbound module/file tree:
// crates/jcode-build-support/src/paths/tests.rs
// ├── crates/jcode-build-support/src/paths.rs
// ├── crates/jcode-selfdev-types/src/lib.rs
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

fn repo_fixture(git_file: bool) -> tempfile::TempDir {
    let temp = tempfile::TempDir::new().expect("temp repo");
    if git_file {
        std::fs::write(temp.path().join(".git"), "gitdir: /tmp/jcode-test-git\n")
            .expect("git file");
    } else {
        std::fs::create_dir_all(temp.path().join(".git")).expect("git dir");
    }
    std::fs::write(
        temp.path().join("Cargo.toml"),
        "[package]\nname = \"jcode\"\nversion = \"0.1.0\"\n",
    )
    .expect("Cargo.toml");
    temp
}

#[test]
fn find_repo_in_ancestors_finds_workspace_from_crate_dir() {
    let repo = repo_fixture(false);
    let crate_dir = repo.path().join("crates").join("jcode-build-support");
    std::fs::create_dir_all(&crate_dir).expect("crate dir");

    assert_eq!(
        find_repo_in_ancestors(&crate_dir).as_deref(),
        Some(repo.path())
    );
}

/// Every build target must map to the package it claims to build, or
/// `selfdev build target=X` silently builds something else.
#[test]
fn every_build_target_builds_its_own_package() {
    let repo = repo_fixture(false);
    let cases = [
        (SelfDevBuildTarget::Tui, vec!["-p jcode "]),
        (SelfDevBuildTarget::All, vec!["-p jcode "]),
    ];
    for (target, expected) in cases {
        let command = selfdev_build_command_for_target(repo.path(), target);
        let text = format!("{} ", command.display);
        for needle in &expected {
            assert!(
                text.contains(needle),
                "{target:?} did not build `{needle}`: {}",
                command.display
            );
        }
    }
}

#[test]
fn windows_selfdev_build_invokes_native_cargo_without_a_shell() {
    let repo = repo_fixture(false);
    let scripts = repo.path().join("scripts");
    std::fs::create_dir_all(&scripts).expect("scripts dir");
    std::fs::write(scripts.join("dev_cargo.sh"), "#!/usr/bin/env bash\n").expect("wrapper");

    let command =
        selfdev_build_command_for_target_on_platform(repo.path(), SelfDevBuildTarget::Tui, true);

    assert_eq!(command.program, "cargo");
    assert_eq!(
        command.args,
        [
            "build",
            "--profile",
            "selfdev",
            "-p",
            "jcode",
            "--bin",
            "jcode"
        ]
    );
    assert!(
        !command.args.iter().any(|arg| arg.contains("dev_cargo.sh")),
        "Windows must not pass a native script path through bash"
    );
}

#[test]
fn unix_selfdev_build_keeps_using_the_wrapper() {
    let repo = repo_fixture(false);
    let scripts = repo.path().join("scripts");
    std::fs::create_dir_all(&scripts).expect("scripts dir");
    std::fs::write(scripts.join("dev_cargo.sh"), "#!/usr/bin/env bash\n").expect("wrapper");

    let command =
        selfdev_build_command_for_target_on_platform(repo.path(), SelfDevBuildTarget::Tui, false);

    assert_eq!(command.program, "bash");
    assert_eq!(command.args.first().map(String::as_str), Some("-lc"));
    assert!(
        command
            .args
            .last()
            .is_some_and(|arg| arg.contains("scripts/dev_cargo.sh"))
    );
}

#[test]
fn windows_cargo_args_build_the_tui_for_all() {
    let repo = repo_fixture(false);
    let command =
        selfdev_build_command_for_target_on_platform(repo.path(), SelfDevBuildTarget::All, true);

    assert_eq!(
        command.args,
        [
            "build",
            "--profile",
            "selfdev",
            "-p",
            "jcode",
            "--bin",
            "jcode",
        ]
    );
}

/// `auto` routes every repository change to the remaining TUI binary.
#[test]
fn auto_routes_changed_paths_to_the_right_binary() {
    let cases: Vec<(Vec<&str>, SelfDevBuildTarget)> = vec![
        (vec![], SelfDevBuildTarget::Tui),
        (vec!["src/main.rs"], SelfDevBuildTarget::Tui),
        (vec!["crates/jcode-tui/src/lib.rs"], SelfDevBuildTarget::Tui),
        (vec!["Cargo.toml"], SelfDevBuildTarget::Tui),
        (vec!["Cargo.lock"], SelfDevBuildTarget::Tui),
    ];
    for (paths, expected) in cases {
        assert_eq!(
            build_target_for_paths(paths.iter().copied()),
            expected,
            "paths {paths:?} routed to the wrong target"
        );
    }
}

#[test]
fn porcelain_lines_are_parsed_including_renames() {
    assert_eq!(porcelain_path(" M src/main.rs"), "src/main.rs");
    assert_eq!(
        porcelain_path("?? crates/jcode-tui/src/new.rs"),
        "crates/jcode-tui/src/new.rs"
    );
    assert_eq!(
        porcelain_path("R  old/path.rs -> crates/jcode-tui/src/moved.rs"),
        "crates/jcode-tui/src/moved.rs"
    );
}

#[test]
fn build_targets_parse_from_their_names() {
    for (name, expected) in [
        ("tui", SelfDevBuildTarget::Tui),
        ("all", SelfDevBuildTarget::All),
        ("auto", SelfDevBuildTarget::Auto),
    ] {
        assert_eq!(
            SelfDevBuildTarget::parse(Some(name)).expect("parse"),
            expected,
            "target name `{name}` parsed wrong"
        );
    }
    for removed in ["desktop", "desktop2", "jcode-desktop2"] {
        assert!(
            SelfDevBuildTarget::parse(Some(removed)).is_err(),
            "removed target `{removed}` must not remain available"
        );
    }
    assert!(SelfDevBuildTarget::parse(Some("nonsense")).is_err());
}

#[test]
fn is_jcode_repo_accepts_git_file_for_worktree() {
    let repo = repo_fixture(true);
    assert!(is_jcode_repo(repo.path()));
}

/// Build a release-style install dir: `jcode` wrapper script + payload.
fn release_install_fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let temp = tempfile::TempDir::new().expect("temp install");
    let wrapper = temp.path().join("jcode");
    let payload = temp.path().join("jcode-linux-x86_64.bin");
    std::fs::write(
        &wrapper,
        "#!/usr/bin/env sh\nexec ./jcode-linux-x86_64.bin \"$@\"\n",
    )
    .expect("wrapper");
    std::fs::write(&payload, vec![0x7fu8; 64]).expect("payload");
    (temp, wrapper, payload)
}

#[test]
fn resolve_binary_payload_maps_wrapper_to_payload() {
    let (_temp, wrapper, payload) = release_install_fixture();
    assert_eq!(
        resolve_binary_payload(&wrapper),
        std::fs::canonicalize(&payload).expect("canonical payload")
    );
}

#[test]
fn resolve_binary_payload_follows_channel_symlink_to_wrapper() {
    // The real layout: builds/<channel>/jcode -> versions/<v>/jcode (wrapper).
    let (temp, wrapper, payload) = release_install_fixture();
    let channel_dir = temp.path().join("channel");
    std::fs::create_dir_all(&channel_dir).expect("channel dir");
    let link = channel_dir.join("jcode");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&wrapper, &link).expect("symlink");
    #[cfg(not(unix))]
    std::fs::copy(&wrapper, &link).map(|_| ()).expect("copy");
    assert_eq!(
        resolve_binary_payload(&link),
        std::fs::canonicalize(&payload).expect("canonical payload")
    );
}

#[test]
fn resolve_binary_payload_keeps_real_binary() {
    // A normal (non-wrapper) binary resolves to itself even with a sibling
    // `.bin` file present: it is too large / not a script.
    let temp = tempfile::TempDir::new().expect("temp install");
    let binary = temp.path().join("jcode");
    std::fs::write(&binary, vec![0x7fu8; 8192]).expect("binary");
    std::fs::write(temp.path().join("jcode-linux-x86_64.bin"), [0u8; 8]).expect("bin");
    assert_eq!(
        resolve_binary_payload(&binary),
        std::fs::canonicalize(&binary).expect("canonical binary")
    );
}

#[test]
fn resolve_binary_payload_keeps_small_script_without_payload() {
    let temp = tempfile::TempDir::new().expect("temp install");
    let script = temp.path().join("jcode");
    std::fs::write(&script, "#!/usr/bin/env sh\nexec true\n").expect("script");
    assert_eq!(
        resolve_binary_payload(&script),
        std::fs::canonicalize(&script).expect("canonical script")
    );
}

#[test]
fn resolve_binary_payload_refuses_ambiguous_payloads() {
    let (temp, wrapper, _payload) = release_install_fixture();
    std::fs::write(temp.path().join("jcode-macos-aarch64.bin"), [0u8; 8]).expect("second bin");
    assert_eq!(
        resolve_binary_payload(&wrapper),
        std::fs::canonicalize(&wrapper).expect("canonical wrapper")
    );
}
