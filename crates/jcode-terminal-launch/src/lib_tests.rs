// Purpose: Register client and hook suites and read environment entries from prepared commands.
// Invariants: Inspect the command's explicit environment and preserve unset entries as empty values.
// Outbound module/file tree:
// crates/jcode-terminal-launch/src/lib_tests.rs
// ├── crates/jcode-terminal-launch/src/lib_tests/part_01.rs
// ├── crates/jcode-terminal-launch/src/lib_tests/part_02.rs
// └── external: std [test]
// Inbound consuming file tree:
// crates/jcode-terminal-launch/src/lib_tests.rs
// ├── crates/jcode-terminal-launch/src/lib.rs
// ├── crates/jcode-terminal-launch/src/lib_tests/part_01.rs
// └── crates/jcode-terminal-launch/src/lib_tests/part_02.rs
use super::*;

#[path = "lib_tests/part_01.rs"]
mod client;
#[path = "lib_tests/part_02.rs"]
mod hooks;

fn env_value(cmd: &Command, key: &str) -> Option<String> {
    cmd.get_envs().find_map(|(k, v)| {
        (k.to_string_lossy() == key).then(|| {
            v.map(|v| v.to_string_lossy().into_owned())
                .unwrap_or_default()
        })
    })
}
