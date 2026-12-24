// Purpose: Check the failure reason of a tool call for tasks, swarm waits and inspection tools.
// Invariants: An inspection tool never fails because of an error it printed.
// Outbound module/file tree:
// crates/jcode-tui-tool-display/src/diagnostic_tests/call_outcomes.rs
// ├── crates/jcode-tui-tool-display/src/diagnostic_tests.rs
// ├── crates/jcode-tui-tool-display/src/lib.rs
// └── external: serde_json [test]
use super::*;

#[test]
fn remote_tool_labels_do_not_change_the_receipt_outcome() {
    let input = json!({"command":"cat build.log"});
    for (name, receipt, expected) in [
        (
            "bg",
            "Background task finished.\n\nTask: x\nStatus: completed\nExit code: 0\nOutput preview:\n```text\nerror: printed by a test\n```",
            None,
        ),
        (
            "bg",
            "[task x · status: completed · exit: 0]\n[stderr] fatal: from log",
            None,
        ),
        (
            "swarm",
            "Await satisfied.\n  ✗ previous worker (stopped)",
            None,
        ),
        (
            "session_search",
            "## Found 2 results for 'x'\nExit code: 1\nmore matches",
            None,
        ),
        (
            "webfetch",
            "Fetched https://example.test\nError: shown in documentation",
            None,
        ),
        (
            "bash",
            "Error: permission denied",
            Some("permission denied"),
        ),
        (
            "bg",
            "[task x · status: failed · exit: 2 · error: bad path]",
            Some("bad path"),
        ),
        (
            "bg",
            "Background task finished.\n\nTask: x\nStatus: completed\nExit code: 0\nOutput preview:\n```text\nls: missing: No such file or directory\nExit code: 2\n```",
            Some("ls: missing: No such file or directory"),
        ),
    ] {
        for prefix in [
            String::new(),
            format!("[{name}] "),
            format!("[{name}] [tool timing: duration=1ms] "),
            format!("[tool timing: duration=1ms] [{name}] "),
        ] {
            let raw = format!("{prefix}{receipt}");
            assert_eq!(
                failure_reason_for_call(name, &input, &raw).as_deref(),
                expected,
                "{raw}"
            );
        }
    }
}

#[test]
fn empty_and_multiline_error_wrappers_never_render_as_success() {
    for (raw, expected) in [
        ("Error: [read] Error:", "No diagnostic captured"),
        ("Error:\n\nPermission denied", "Permission denied"),
        (
            "Error: [read] Error:\nmissing required field",
            "missing required field",
        ),
        ("[Error] permission denied", "permission denied"),
    ] {
        assert_eq!(
            failure_reason_for_call("read", &json!(null), raw).as_deref(),
            Some(expected),
            "{raw}"
        );
    }
}

#[test]
fn printed_exits_are_not_the_outcome_of_an_inspection() {
    let input = json!({"command":"cat build.log"});
    for prior in ["log", "old run\nExit code: 1"] {
        let output = format!("{prior}\n\nFile diff:\n```diff\n+unfinished\n\nExit code: 2");
        assert_eq!(
            failure_reason_for_call("bash", &input, &output).as_deref(),
            Some("exit 2")
        );
    }
    assert_eq!(
        failure_reason_for_call(
            "bash",
            &json!({"command":"rg clue"}),
            "Exit code: 1\nold run"
        ),
        None
    );
    for output in [
        "Status: failed\nerror: logged failure\n--- Command finished with exit code: 0 ---",
        "Error:\nExit code: 0",
        "[Error] printed by the test\nExit code: 0",
        "old run\nExit code: 1\nmore log entries",
        "old run\n[stderr] fatal: saved log entry\nExit code: 1\nmore log entries",
    ] {
        assert_eq!(
            failure_reason_for_call("bash", &input, output),
            None,
            "{output}"
        );
    }
    assert_eq!(
        failure_reason_for_call(
            "bash",
            &input,
            "old run\nExit code: 1\nmore entries\n\nExit code: 2"
        )
        .as_deref(),
        Some("exit 2")
    );
}

#[test]
fn background_inspections_distinguish_terminal_failures_and_missing_receipts() {
    let input = json!({});
    let mixed = "Multi-task wait returned: all_finished\nMode: all\n\n- one · read · completed\n- two · build · failed\n";
    assert_eq!(
        failure_reason_for_call("bg", &input, mixed).as_deref(),
        Some("1 of 2 background tasks failed")
    );
    assert_eq!(
        failure_reason_for_call("bg", &input, &mixed.replace(" · failed", " · running")),
        None
    );
    assert_eq!(failure_reason_for_call("read", &input, mixed), None);
    let unknown = "Task: x\nStatus: unknown (no receipt). The command may have completed. Check the workspace and logs. Do not rerun it automatically.\n";
    for prefix in ["", "Error: [bg] ", "Task: y\nStatus: completed\n\n---\n"] {
        assert_eq!(
            failure_reason_for_call("bg", &input, &format!("{prefix}{unknown}")).as_deref(),
            Some("No receipt: verify the outcome before retrying")
        );
    }
    for prefix in [
        "[task x · status: completed · exit: 0]\n\n",
        "Task: y\nStatus: completed\nOutput preview:\n```text\n",
    ] {
        assert_eq!(
            failure_reason_for_call("bg", &input, &format!("{prefix}{unknown}")),
            None
        );
    }
}

#[test]
fn invalid_null_hints_require_a_matching_tool_field_and_error() {
    let error = "Error: invalid type: null, expected a boolean";
    let nested = json!({"edits": [
        {"replace_all": false}, {"replace_all": null, "old_string": "private text"},
        {"replace_all": null}
    ]});
    assert_eq!(
        failure_reason_for_call("functions.file_edit", &nested, error).as_deref(),
        Some("Edit 2: replace_all must be true or false, not null")
    );
    assert_eq!(
        failure_reason_for_call("Edit", &json!({"replace_all": null}), error).as_deref(),
        Some("replace_all must be true or false, not null")
    );
    assert_eq!(
        failure_reason_for_call(
            "schedule",
            &json!({"relevant_files": null}),
            "Error: invalid type: null, expected a sequence"
        )
        .as_deref(),
        Some("relevant_files must be a list, not null (use [] for none)")
    );
    for (name, input) in [
        ("edit", json!({"edits": [{}]})),
        ("edit", json!({"replace_all": true})),
        ("bash", nested.clone()),
    ] {
        assert_eq!(
            failure_reason_for_call(name, &input, error).as_deref(),
            Some("invalid type: null, expected a boolean")
        );
    }
    assert_eq!(
        failure_reason_for_call("edit", &nested, "Error: File not found").as_deref(),
        Some("File not found")
    );
    assert_eq!(
        failure_reason_for_call("edit", &nested, "Edited a.rs"),
        None
    );
}

#[test]
fn inspection_tools_do_not_inherit_a_printed_failure() {
    let log = "build log\nthread 'check' panicked at lib.rs:5:3:\nassertion failed: available";
    for (name, command) in [
        ("functions.bash", Some("cat build.log")),
        ("shell_exec", Some("git show HEAD:build.log")),
        ("bash", Some("git -C repo diff | tail")),
        ("bash", Some("cd src && cat test.log | nl | sed -n '3,9p'")),
        ("bash", Some("journalctl -n 10 | grep error || true")),
        ("read", None),
        ("agentgrep", None),
    ] {
        let input = json!({"command": command});
        assert_eq!(failure_reason_for_call(name, &input, log), None);
        assert_eq!(
            failure_reason_for_call(
                name,
                &input,
                "[tool timing: duration=3ms] Error: permission denied"
            )
            .as_deref(),
            Some("permission denied")
        );
    }
    for command in [
        "cargo test",
        "cd repo && cargo test | tail",
        "git pull | tail",
    ] {
        assert!(failure_reason_for_call("bash", &json!({"command":command}), log).is_some());
    }
    assert_eq!(
        failure_reason_for_call("Bash", &json!({"command":"rg sample"}), "Exit code: 1").as_deref(),
        Some("no matches · exit 1")
    );
    assert_eq!(
        failure_reason_for_call(
            "bash",
            &json!({"command":"cat file"}),
            "cat: file: Permission denied\nExit code: 1"
        )
        .as_deref(),
        Some("cat: file: Permission denied")
    );
    assert_eq!(
        failure_reason_for_call(
            "bash",
            &json!({"command":"false && rg foo"}),
            "Exit code: 1"
        )
        .as_deref(),
        Some("exit 1")
    );
}
