// Purpose: Redirect home, external configuration and test session variables for account identity tests.
// Invariants: Keep the sandbox lock until the saved environment has been restored.
// Outbound module/file tree:
// crates/jcode-base/src/auth/account_pins_fixture_tests.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-env/src/lib.rs
// └── external: std [test]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/account_pins_fixture_tests.rs
// ├── crates/jcode-base/src/auth/account_pins.rs
// ├── crates/jcode-base/src/auth/account_pool_rename_tests.rs
// ├── crates/jcode-base/src/auth/account_selector_tests.rs
// ├── crates/jcode-base/src/auth/claude_grant_store_tests.rs
// └── crates/jcode-base/src/auth/claude_saved_grants_tests.rs
//! Isolate retained source proof fixtures from real credential files.

pub(crate) struct TestHome {
    _sandbox: crate::auth::test_sandbox::AuthTestSandbox,
    previous: Vec<(&'static str, Option<std::ffi::OsString>)>,
}
impl TestHome {
    pub(crate) fn new() -> Self {
        let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let mut previous = Vec::new();
        for (key, value) in [
            ("HOME", sandbox.root().to_path_buf()),
            ("JCODE_GLOBAL_HOME", sandbox.root().join("global")),
            ("XDG_CONFIG_HOME", sandbox.root().join("xdg")),
            ("CLAUDE_CONFIG_DIR", sandbox.root().join("claude")),
        ] {
            previous.push((key, jcode_env::var_os(key)));
            crate::env::set_var(key, value);
        }
        previous.push((
            "JCODE_TEST_SESSION",
            jcode_env::var_os("JCODE_TEST_SESSION"),
        ));
        crate::env::set_var("JCODE_TEST_SESSION", "1");
        Self {
            _sandbox: sandbox,
            previous,
        }
    }
}
impl Drop for TestHome {
    fn drop(&mut self) {
        for (key, value) in self.previous.drain(..) {
            match value {
                Some(value) => crate::env::set_var(key, value),
                None => crate::env::remove_var(key),
            }
        }
    }
}
