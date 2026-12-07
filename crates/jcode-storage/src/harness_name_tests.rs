// Purpose: prove only cargo test-harness binaries count as test processes, never a real jcode in a `deps` folder.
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
