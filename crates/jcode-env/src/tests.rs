// Purpose: Check guarded changes, inherited key masking, child visibility and Unicode filtering.
// Invariants: Use guards to restore prior values. Run raw byte and shell assertions only on Unix.
// Outbound module/file tree:
// crates/jcode-env/src/tests.rs
// ├── crates/jcode-env/src/guard.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-env/src/overlay.rs
// ├── crates/jcode-env/src/process.rs
// ├── crates/jcode-env/src/unicode.rs
// └── external: std [test]
use super::*;

#[cfg(unix)]
#[test]
fn unicode_iteration_skips_unrepresentable_values() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let key = "JCODE_ENV_TEST_NON_UNICODE";
    let raw = OsStr::from_bytes(b"\xff");
    let _guard = EnvVarGuard::set(key, raw);
    assert!(vars_os().any(|(k, v)| k == key && v == raw));
    assert!(!vars().any(|(k, _)| k == key));
}

#[test]
fn overlay_set_remove_and_children() {
    let key = "JCODE_ENV_OVERLAY_TEST_KEY";
    assert!(var(key).is_err());
    {
        let _g = EnvVarGuard::set(key, "v1");
        assert_eq!(var(key).unwrap(), "v1");
        assert!(std::env::var_os(key).is_none(), "real env untouched");
        assert!(vars().any(|(k, v)| k == key && v == "v1"));
        #[cfg(unix)]
        {
            let out = command("sh")
                .args(["-c", "printf %s \"$JCODE_ENV_OVERLAY_TEST_KEY\""])
                .output()
                .unwrap();
            assert_eq!(out.stdout, b"v1");
        }
    }
    assert!(var(key).is_err());
    // removal masks real env
    let _g = EnvVarGuard::remove("PATH");
    assert!(var_os("PATH").is_none());
    assert!(!vars_os().any(|(k, _)| k == "PATH"));
}
