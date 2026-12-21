// Purpose: Exercise edit aliases, error wrappers, ANSI sequences, cause chains, panic output and exit summaries.
// Invariants: Keep success output clear of false failures and favor specific causes over generic status lines and backtraces.
// Outbound module/file tree:
// crates/jcode-tui-tool-display/src/tests.rs
// └── crates/jcode-tui-tool-display/src/lib.rs
use super::*;

#[test]
fn canonicalizes_edit_tool_names() {
    assert_eq!(canonical_tool_name("ApplyPatch"), "apply_patch");
    assert!(is_edit_tool_name("MultiEdit"));
    assert!(!is_edit_tool_name("read"));
}

#[test]
fn diagnostics_after_long_plain_output_keep_case_and_unicode() {
    let mut output = "\toutput: File✓  Error✓  failed to open a demo\n".repeat(512);
    assert_eq!(parse_tool_failure(&output), None);
    output.push_str("  [stderr] fAiLeD:  [read]  FaTaL:  accès refusé 界  \n");
    output.push_str("error: weaker trailing error\nExit code: 128\n");
    assert_eq!(
        parse_tool_failure(&output),
        Some(ToolFailureSummary {
            reason: "accès refusé 界".into(),
            exit_code: Some(128),
        })
    );
}

#[test]
fn summarizes_tool_errors() {
    assert_eq!(
        concise_tool_error_summary("Error: missing field `command`").as_deref(),
        Some("missing field `command`")
    );
    assert_eq!(
        concise_tool_error_summary("--- Command finished with exit code: 2 ---").as_deref(),
        Some("exit 2")
    );
}

#[test]
fn structural_failure_regressions() {
    for (input, reason, code) in [
        (
            "Error: [selfdev] Error: source metadata was for /old/path",
            "source metadata was for /old/path",
            None,
        ),
        (
            "Error: error: Error: Unexpected string",
            "Unexpected string",
            None,
        ),
        (
            "[stderr] warning: unused variable\n[stderr] error[E0308]: mismatched types",
            "[E0308]: mismatched types",
            None,
        ),
        (
            "Command exited code101\nError: /src/main.rs: incorrect argument",
            "/src/main.rs: incorrect argument",
            Some(101),
        ),
        (
            "error: could not compile `demo` due to 1 previous error\nerror[E0308]: mismatched types",
            "[E0308]: mismatched types",
            None,
        ),
        ("Error: Command exited with code 101", "exit 101", Some(101)),
        ("Exit code: 2", "exit 2", Some(2)),
        (
            "Error: request failed\nCaused by:\n    0: opening /tmp/data\n    1: permission denied",
            "permission denied",
            None,
        ),
        (
            "thread 'main' panicked at src/main.rs:4:2:\nmissing configuration /etc/demo",
            "src/main.rs:4:2: missing configuration /etc/demo",
            None,
        ),
        (
            "Traceback (most recent call last):\n  File \"main.py\", line 3\nValueError: invalid value",
            "ValueError: invalid value",
            None,
        ),
        (
            "[tool timing: duration=3ms]\nError: [read] Failed: unavailable",
            "unavailable",
            None,
        ),
    ] {
        assert_eq!(
            parse_tool_failure(input),
            Some(ToolFailureSummary {
                reason: reason.into(),
                exit_code: code
            }),
            "{input}"
        );
        assert!(tool_output_looks_failed(input));
        assert_eq!(concise_tool_error_summary(input).as_deref(), Some(reason));
    }
}

#[test]
fn preserves_full_diagnostics_and_ignores_success() {
    let reason = format!("/a/long/path: {}", "detail ".repeat(100));
    assert_eq!(
        concise_tool_error_summary(&format!("Error: {reason}")),
        Some(reason.trim_end().into())
    );
    for output in [
        "",
        "Exit code: 0",
        "Command exited code0",
        "[stderr] warning: unused variable",
        "[read] completed successfully",
        "There was an error: in the example",
        "[tool timing: duration=3ms]",
        "Finished successfully\n0 errors, 0 failures",
    ] {
        assert_eq!(parse_tool_failure(output), None, "{output}");
        assert!(!tool_output_looks_failed(output));
    }
}

#[test]
fn preserves_codes_and_normalizes_ansi() {
    for (raw, expected) in [
        (
            "Error: [read] [ENOENT] /tmp/missing",
            "[ENOENT] /tmp/missing",
        ),
        ("[stderr] [EACCES] /private/data", "[EACCES] /private/data"),
        (
            "\u{1b}[31mError:\u{1b}[0m [selfdev] Error: denied",
            "denied",
        ),
        (
            "\u{1b}[1;31merror[E0308]\u{1b}[0m: mismatched types",
            "[E0308]: mismatched types",
        ),
        (
            "Error: expected literal [tool timing: duration=3ms] here",
            "expected literal [tool timing: duration=3ms] here",
        ),
        (
            "Error: expected literal [tool timing: duration=3ms]",
            "expected literal [tool timing: duration=3ms]",
        ),
        (
            "\u{1b}]8;;https://example.invalid\u{1b}\\Error: denied\u{1b}]8;;\u{1b}\\",
            "denied",
        ),
    ] {
        assert_eq!(
            concise_tool_error_summary(raw).as_deref(),
            Some(expected),
            "{raw:?}"
        );
        assert!(tool_output_looks_failed(raw));
    }
    assert!(!tool_output_looks_failed(
        "\u{1b}[32m[stderr] warning: unused\u{1b}[0m"
    ));
}

#[test]
fn panic_notes_and_backtraces_are_not_causes() {
    let header = "thread 'main' panicked at src/main.rs:42:9:";
    for suffix in [
        "note: run with RUST_BACKTRACE=1\nstack backtrace:\n   0: demo::main",
        "stack backtrace:\n   0: demo::main",
    ] {
        assert_eq!(
            concise_tool_error_summary(&format!("{header}\n{suffix}")).as_deref(),
            Some(header)
        );
    }
    assert_eq!(
        concise_tool_error_summary(&format!(
            "{header}\nactual cause\nnote: run with RUST_BACKTRACE=1"
        ))
        .as_deref(),
        Some("src/main.rs:42:9: actual cause")
    );
    let inline = "thread 'main' panicked at src/main.rs:42:9: actual cause";
    assert_eq!(
        concise_tool_error_summary(&format!("{inline}\nnote: run with RUST_BACKTRACE=1"))
            .as_deref(),
        Some(inline)
    );
}

#[test]
fn exit_only_is_canonical_even_with_boilerplate() {
    for raw in [
        "Error: Command exited with code 101",
        "error: could not compile `demo` due to 1 previous error\nExit code: 101",
        "\u{1b}[31mExit code: 101\u{1b}[0m",
    ] {
        assert_eq!(
            parse_tool_failure(raw),
            Some(ToolFailureSummary {
                reason: "exit 101".into(),
                exit_code: Some(101)
            })
        );
    }
}

#[test]
fn fatal_diagnostics_outrank_generic_errors() {
    let reason = "loose object abc123 is corrupt";
    for (output, exit_code) in [
        ("fatal: loose object abc123 is corrupt", None),
        (
            "error: object file .git/objects/ab/c123 is empty\nfatal: loose object abc123 is corrupt",
            None,
        ),
        (
            "Error: Command exited with code 128\nerror: object file .git/objects/ab/c123 is empty\n[stderr] fatal: loose object abc123 is corrupt",
            Some(128),
        ),
        (
            "Error: [stderr] FATAL: loose object abc123 is corrupt",
            None,
        ),
    ] {
        assert_eq!(
            parse_tool_failure(output),
            Some(ToolFailureSummary {
                reason: reason.into(),
                exit_code
            })
        );
        assert!(tool_output_looks_failed(output));
    }
}

#[test]
fn detects_failed_tool_output() {
    assert!(tool_output_looks_failed("Status: failed"));
    assert!(tool_output_looks_failed("Exit code: 1"));
    assert!(tool_output_looks_failed(
        "✗ demo.txt: failed to find expected lines"
    ));
    assert!(tool_output_looks_failed(
        "[apply_patch] ✗ demo.txt: failed to find expected lines"
    ));
    assert!(!tool_output_looks_failed("Exit code: 0"));
    assert!(!tool_output_looks_failed("completed successfully"));
}
