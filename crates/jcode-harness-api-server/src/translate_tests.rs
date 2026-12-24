// Purpose: Register bridge regression suites and provide isolated session homes, records and reply assertions.
// Invariants: Home overrides share one lock and restore the previous environment on drop.
// Outbound module/file tree:
// crates/jcode-harness-api-server/src/translate_tests.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// ├── crates/jcode-harness-api-server/src/translate_attachment_recovery_tests.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/activity.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/api_routing_tests.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/attachment.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/catalog.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/context_cap.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/controls.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/history_panels.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/local_state.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/messages.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/model_identity.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/request_routing.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/retention.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/session_list.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/text_framing_tests.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/tool_controls.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/usage.rs
// ├── crates/jcode-harness-api-server/src/translate_tests_additional_tests.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── external: serde_json [test]
// └── external: std [test]
// Inbound consuming file tree:
// crates/jcode-harness-api-server/src/translate_tests.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// ├── crates/jcode-harness-api-server/src/translate_attachment_recovery_tests.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/activity.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/api_routing_tests.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/attachment.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/catalog.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/context_cap.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/controls.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/history_panels.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/local_state.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/messages.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/model_identity.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/request_routing.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/retention.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/session_list.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/text_framing_tests.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/text_framing_tests/citations.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/tool_controls.rs
// └── crates/jcode-harness-api-server/src/translate_tests_additional_tests.rs

#[path = "translate_tests/activity.rs"]
mod activity;
#[path = "translate_tests_additional_tests.rs"]
mod additional_session_mutations_correlate_interleaved_terminals_after_receipt;
#[path = "translate_tests/api_routing_tests.rs"]
mod api_routing;
#[path = "translate_tests/attachment.rs"]
mod attachment;
#[path = "translate_attachment_recovery_tests.rs"]
mod attachment_recovery_tests;
#[path = "translate_tests/catalog.rs"]
mod catalog;
#[path = "translate_tests/context_cap.rs"]
mod context_cap;
#[path = "translate_tests/controls.rs"]
mod controls;
#[path = "translate_tests/history_panels.rs"]
mod history_panels;
#[path = "translate_tests/local_state.rs"]
mod local_state;
#[path = "translate_tests/messages.rs"]
mod messages;
#[path = "translate_tests/model_identity.rs"]
mod model_identity;
#[path = "translate_tests/request_routing.rs"]
mod request_routing;
#[path = "translate_tests/retention.rs"]
mod retention;
#[path = "translate_tests/session_list.rs"]
mod session_list;
#[path = "translate_tests/text_framing_tests.rs"]
mod text_framing_tests;
#[path = "translate_tests/tool_controls.rs"]
mod tool_controls;
#[path = "translate_tests/usage.rs"]
mod usage;

use super::*;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::MutexGuard;

struct ScopedJcodeHome {
    path: PathBuf,
    previous: Option<OsString>,
    _guard: MutexGuard<'static, ()>,
}

impl ScopedJcodeHome {
    fn new(label: &str) -> Self {
        let guard = jcode_home_test_lock();
        let previous = jcode_env::var_os("JCODE_HOME");
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "jcode-harness-api-{label}-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).expect("create isolated JCODE_HOME");
        // SAFETY: all tests in this module that mutate JCODE_HOME share `LOCK`,
        // and this guard restores the prior value before it is released.
        jcode_env::set_var("JCODE_HOME", &path);
        Self {
            path,
            previous,
            _guard: guard,
        }
    }
}

impl Drop for ScopedJcodeHome {
    fn drop(&mut self) {
        match self.previous.take() {
            Some(value) => jcode_env::set_var("JCODE_HOME", value),
            None => jcode_env::remove_var("JCODE_HOME"),
        }
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn write_session_record(home: &Path, session_id: &str, working_dir: &Path) -> PathBuf {
    write_session_record_with_titles(home, session_id, working_dir, None, None)
}

fn write_session_record_with_titles(
    home: &Path,
    session_id: &str,
    working_dir: &Path,
    title: Option<&str>,
    custom_title: Option<&str>,
) -> PathBuf {
    let sessions = home.join("sessions");
    std::fs::create_dir_all(&sessions).expect("create sessions directory");
    let path = sessions.join(format!("{session_id}.json"));
    std::fs::write(
        &path,
        json!({
            "working_dir": working_dir,
            "title": title,
            "custom_title": custom_title,
            "messages": [{"role": "user", "content": "hello"}],
        })
        .to_string(),
    )
    .expect("write session record");
    path
}

fn only_reply_event(outbound: Vec<Outbound>) -> ApiEvent {
    assert_eq!(outbound.len(), 1, "expected exactly one reply");
    match outbound.into_iter().next().expect("one outbound") {
        Outbound::Reply(frame) => frame.event,
        other => panic!("expected API reply, got {other:?}"),
    }
}

fn state_with_session() -> BridgeState {
    BridgeState {
        session_id: Some("s1".into()),
        ..Default::default()
    }
}

fn legacy_out(out: &[Outbound]) -> &serde_json::Value {
    match out {
        [Outbound::Legacy(value)] => value,
        other => panic!("expected one legacy frame, got {other:?}"),
    }
}
