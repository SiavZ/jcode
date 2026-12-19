// Purpose: Distinguish test harness paths from installed binaries in both Cargo artifact layouts.
// Invariants: Require a lowercase hexadecimal suffix of the expected length and a matching build hash for nested out directories.
// Outbound module/file tree:
// crates/jcode-storage/src/harness_name_tests.rs
// └── crates/jcode-storage/src/lib.rs
use super::*;

#[test]
fn only_cargo_harness_names_in_deps_count_as_tests() {
    assert!(!is_harness_exe(Path::new("/opt/deps/jcode")));
    assert!(!is_harness_exe(Path::new("/opt/deps/jcode-desktop")));
    assert!(!is_harness_exe(Path::new(
        "/t/debug/deps/jcode_base-0123456789ABCDEF"
    )));
    assert!(!is_harness_exe(Path::new(
        "/t/debug/jcode_base-0123456789abcdef"
    )));
    assert!(is_harness_exe(Path::new(
        "/t/debug/deps/jcode_base-0123456789abcdef"
    )));
    assert!(is_harness_exe(Path::new(
        "/t/debug/deps/jcode_base-0123456789abcdef.exe"
    )));
}

#[test]
fn nested_cargo_output_requires_matching_artifact_hash_and_build_directory() {
    let dir = Path::new("/t/debug/build/jcode-sdk/0123456789abcdef/out");
    let name = "client_behavior-0123456789abcdef";
    assert!(is_harness_exe(&dir.join(name)));
    assert!(is_harness_exe(&dir.join(format!("{name}.exe"))));
    assert!(!is_harness_exe(&dir.join("jcode")));
    assert!(!is_harness_exe(&dir.join("jcode-fedcba9876543210")));
    assert!(!is_harness_exe(
        &Path::new("/opt/bin/jcode/0123456789abcdef/out").join(name)
    ));
}
