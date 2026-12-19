// Purpose: Exercise asset naming, digest verification, version precedence, estimates and error summaries.
// Invariants: Reject unknown versions, missing checksums and mismatches and preserve a recognizable divergence summary.
// Outbound module/file tree:
// crates/jcode-update-core/src/tests.rs
// ├── crates/jcode-update-core/src/lib.rs
// ├── external: sha2 [test]
// └── external: std [test]
use super::*;

#[test]
fn version_comparison_works() {
    assert!(version_is_newer("v0.2.0", "0.1.9"));
    assert!(!version_is_newer("v0.1.0", "0.1.0"));
}

#[test]
fn update_versions_follow_semver_precedence_not_build_metadata() {
    for (release, current) in [
        ("v1.0.0-preview.10", "1.0.0-preview.9"),
        ("v1.0.0", "1.0.0-preview.10"),
        ("v1.0.0-preview.1", "0.99.999"),
        ("v1.1.0", "1.0.99"),
        ("v2.0.0", "1.99.99"),
    ] {
        assert!(version_is_newer(release, current), "{release} > {current}");
        assert!(!version_is_newer(current, release), "{current} < {release}");
    }
    for (release, current) in [
        ("v1.0.0-preview.9+build.2", "1.0.0-preview.9+build.1"),
        ("v1.0.0-preview.9", "1.0.0-preview.9+abc"),
        ("v1.0.0+build.2", "1.0.0+build.1"),
    ] {
        assert!(!version_is_newer(release, current));
        assert!(!version_is_newer(current, release));
    }
    for malformed in [
        "",
        "unknown",
        "main-abcdef0",
        "vv1.0.0",
        "1.0",
        "1.0.x",
        "1.0.0-preview.01",
    ] {
        assert!(!version_is_newer(malformed, "0.1.0"), "{malformed}");
        assert!(!version_is_newer("1.0.0", malformed), "{malformed}");
    }
}

/// Every UI surface renders these on one line, so the summary must stay
/// short and never contain a newline.
#[test]
fn summarize_update_error_is_always_one_short_line() {
    let inputs = [
        "Update failed: Update check failed: error sending request for url (https://api.github.com/repos/1jehuang/jcode/releases/latest)\n\nCaused by:\n    dns error: failed to lookup address information",
        "cargo build failed: error[E0308]: mismatched types\n  --> src/lib.rs:1:1",
        "Checksum mismatch for jcode-linux-x86_64.tar.gz: expected aaa, got bbb",
        "Failed to install /home/u/.jcode/builds/versions/0.1.0/jcode: Permission denied (os error 13)",
        "a very long single clause with no recognizable cause that just keeps going and going well past any sensible terminal width",
        "",
    ];
    for input in inputs {
        let summary = summarize_update_error(input);
        assert!(!summary.contains('\n'), "multi-line summary for {input:?}");
        assert!(!summary.is_empty(), "empty summary for {input:?}");
        assert!(
            summary.chars().count() <= UPDATE_ERROR_SUMMARY_MAX_CHARS,
            "summary too long ({}) for {input:?}: {summary}",
            summary.chars().count()
        );
    }
}

#[test]
fn summarize_update_error_maps_known_causes() {
    assert_eq!(
        summarize_update_error("Update failed: dns error: failed to lookup address"),
        "no network connection"
    );
    assert_eq!(
        summarize_update_error("Check failed: operation timed out"),
        "GitHub timed out"
    );
    assert_eq!(
        summarize_update_error("Checksum mismatch for jcode: expected a, got b"),
        "download failed checksum verification"
    );
    assert_eq!(
        summarize_update_error("No asset found for platform: jcode-linux-x86_64"),
        "no release build for this platform"
    );
}

#[test]
fn summarize_update_error_strips_stacked_wrappers() {
    assert_eq!(
        summarize_update_error("Update failed: Update check failed: something odd happened"),
        "something odd happened"
    );
}

/// The merge affordance matches the divergence summary verbatim, so
/// summarizing must not rewrite it.
#[test]
fn summarize_update_error_preserves_divergence_summary() {
    assert_eq!(
        summarize_update_error(GIT_PULL_DIVERGED_SUMMARY),
        GIT_PULL_DIVERGED_SUMMARY
    );
    assert_eq!(
        summarize_update_error(&format!("Update failed: {GIT_PULL_DIVERGED_SUMMARY}")),
        GIT_PULL_DIVERGED_SUMMARY
    );
    assert!(summary_is_divergence(&summarize_update_error(
        "fatal: Need to specify how to reconcile divergent branches."
    )));
}

#[test]
fn workflow_archives_use_the_platform_stem() {
    for (os, arch, executable, archive) in [
        (
            "windows",
            "x86_64",
            "jcode-windows-x86_64.exe",
            "jcode-windows-x86_64.tar.gz",
        ),
        (
            "windows",
            "aarch64",
            "jcode-windows-aarch64.exe",
            "jcode-windows-aarch64.tar.gz",
        ),
        (
            "freebsd",
            "x86_64",
            "jcode-freebsd-x86_64",
            "jcode-freebsd-x86_64.tar.gz",
        ),
    ] {
        assert_eq!(executable_name(os, arch), executable);
        assert!(matches_release_asset(executable, executable));
        assert!(matches_release_asset(archive, executable));
        assert!(!matches_release_asset(
            &format!("{archive}.sha256"),
            executable
        ));
    }
    assert!(!matches_release_asset(
        "jcode-windows-x86_64.exe.tar.gz",
        executable_name("windows", "x86_64")
    ));
}

#[test]
fn asset_name_is_supported() {
    assert_ne!(get_asset_name(), "jcode-unknown");
}

#[test]
fn progress_bar_known_total() {
    let text = format_download_progress_bar(DownloadProgress {
        downloaded: 512,
        total: Some(1024),
    });
    assert!(text.contains("50%"));
    assert!(text.contains("512 B/1.0 KiB"));
}

#[test]
fn progress_bar_unknown_total() {
    let text = format_download_progress_bar(DownloadProgress {
        downloaded: 2048,
        total: None,
    });
    assert_eq!(text, "Downloading update... 2.0 KiB downloaded");
}

#[test]
fn sha256sums_accepts_standard_and_binary_lines() {
    let checksums = parse_sha256sums(
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  jcode-linux-x86_64\n\
         bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb *jcode-macos-aarch64\n",
    )
    .unwrap();
    assert_eq!(
        checksums.get("jcode-linux-x86_64").map(String::as_str),
        Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
    );
    assert_eq!(
        checksums.get("jcode-macos-aarch64").map(String::as_str),
        Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")
    );
}

#[test]
fn checksum_verification_accepts_matching_digest() {
    let bytes = b"hello world";
    let digest = format!("{:x}", Sha256::digest(bytes));
    let sums = format!("{}  jcode-linux-x86_64\n", digest);
    verify_asset_checksum_text(&sums, "jcode-linux-x86_64", bytes).unwrap();
}

#[test]
fn checksum_verification_rejects_mismatch() {
    let sums =
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  jcode-linux-x86_64\n";
    let err = verify_asset_checksum_text(sums, "jcode-linux-x86_64", b"hello")
        .unwrap_err()
        .to_string();
    assert!(err.contains("Checksum mismatch"));
}

#[test]
fn checksum_verification_requires_asset_entry() {
    let sums = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  other\n";
    let err = verify_asset_checksum_text(sums, "jcode-linux-x86_64", b"hello")
        .unwrap_err()
        .to_string();
    assert!(err.contains("does not list"));
}

#[test]
fn sha256sums_rejects_invalid_digest() {
    let err = parse_sha256sums("not-a-digest  jcode\n")
        .unwrap_err()
        .to_string();
    assert!(err.contains("invalid SHA256 digest"));
}

#[test]
fn git_pull_failure_summaries_are_stable() {
    assert_eq!(
        summarize_git_pull_failure(b"fatal: Need to specify how to reconcile divergent branches\n"),
        GIT_PULL_DIVERGED_SUMMARY
    );
    assert!(summary_is_divergence(&summarize_git_pull_failure(
        b"fatal: Need to specify how to reconcile divergent branches\n"
    )));
    assert_eq!(
        summarize_git_pull_failure(b"hint: ignore me\nfatal: no upstream\n"),
        "git pull failed: no upstream"
    );
    assert!(!summary_is_divergence(&summarize_git_pull_failure(
        b"hint: ignore me\nfatal: no upstream\n"
    )));
}

#[test]
fn update_duration_estimates_are_stable() {
    assert_eq!(
        estimate_release_update_duration(10 * 1024 * 1024, None),
        Duration::from_secs(10)
    );
    assert_eq!(
        estimate_source_update_duration(true, true, None),
        Duration::from_secs(90)
    );
}
