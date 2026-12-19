// Purpose: Exercise assignment, token, preview and no-match redaction behavior.
// Invariants: Compare replacements to regex semantics, preserve unmatched buffers and leave ordinary prose intact.
// Outbound module/file tree:
// crates/jcode-base/src/message/tests/redaction.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/message/redaction.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: regex [test]
// └── external: std [test]
use super::*;
use crate::message::redaction::replace_redaction_matches;
use regex::Regex;

#[test]
fn redaction_replacement_matches_legacy_for_borrowed_owned_and_capture_cases() {
    for pattern in [
        r"token-[A-Za-z0-9]+",
        r"(?m)^(API_KEY=)[^\r\n]+",
        r"不存在",
        r"^$",
    ] {
        let pattern = Regex::new(pattern).unwrap();
        for text in [
            "plain 🦀 output",
            "token-one token-two",
            "API_KEY=private\nnext line",
            "",
        ] {
            for replacement in ["[REDACTED_SECRET]", "${1}[REDACTED_SECRET]", "$$"] {
                let expected = pattern.replace_all(text, replacement).into_owned();
                let mut actual = text.to_owned();
                replace_redaction_matches(&mut actual, &pattern, replacement);
                assert_eq!(actual, expected);
            }
        }
    }
}

#[test]
fn redaction_replacement_reuses_large_unmatched_buffer() {
    let pattern = Regex::new(r"(?m)^(API_KEY=)[^\r\n]+").unwrap();
    let mut text = "ordinary diagnostic output\n".repeat(40_000);
    let pointer = text.as_ptr();
    let capacity = text.capacity();
    for _ in 0..50 {
        replace_redaction_matches(&mut text, &pattern, "${1}[REDACTED_SECRET]");
        assert_eq!(text.as_ptr(), pointer);
        assert_eq!(text.capacity(), capacity);
    }
    assert!(text.starts_with("ordinary diagnostic output\n"));
}

#[test]
#[ignore = "manual allocation-ownership and timing probe"]
fn redaction_no_match_copy_probe() {
    let pattern = Regex::new(r"(?m)^(API_KEY=)[^\r\n]+").unwrap();
    let source = "diagnostic token count, not a credential\n".repeat(27_000);
    let mut legacy = source.clone();
    let mut reused = source.clone();
    let mut legacy_replacements = 0;
    let mut reused_replacements = 0;
    let mut legacy_ns = 0;
    let mut reused_ns = 0;
    // Alternate order to avoid attributing all cache warming to one path.
    for iteration in 0..50 {
        for old in if iteration % 2 == 0 {
            [true, false]
        } else {
            [false, true]
        } {
            if old {
                let pointer = legacy.as_ptr();
                let at = std::time::Instant::now();
                legacy = pattern
                    .replace_all(&legacy, "${1}[REDACTED_SECRET]")
                    .into_owned();
                legacy_ns += at.elapsed().as_nanos();
                legacy_replacements += usize::from(pointer != legacy.as_ptr());
            } else {
                let pointer = reused.as_ptr();
                let at = std::time::Instant::now();
                replace_redaction_matches(&mut reused, &pattern, "${1}[REDACTED_SECRET]");
                reused_ns += at.elapsed().as_nanos();
                reused_replacements += usize::from(pointer != reused.as_ptr());
            }
        }
    }
    assert_eq!(legacy, source);
    assert_eq!(reused, source);
    assert_eq!(legacy_replacements, 50);
    assert_eq!(reused_replacements, 0);
    eprintln!(
        "redaction_no_match bytes={} iterations=50 legacy_storage_replacements={legacy_replacements} reused_storage_replacements={reused_replacements} legacy_ns={legacy_ns} reused_ns={reused_ns}",
        source.len()
    );
}

#[test]
fn redact_secrets_redacts_known_direct_token_formats() {
    let input = "access=sk-ant-oat01-ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789\nopenrouter=sk-or-v1-abcdefghijklmnopqrstuvwxyz0123456789\ngithub=ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZ0123\n";
    let out = redact_secrets(input);
    assert!(!out.contains("sk-ant-oat01-"));
    assert!(!out.contains("sk-or-v1-"));
    assert!(!out.contains("ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZ0123"));
    assert!(out.matches("[REDACTED_SECRET]").count() >= 3);
}

#[test]
fn redact_secrets_redacts_env_style_assignments() {
    let input = "OPENROUTER_API_KEY=sk-or-v1-abc123abc123abc123abc123\nOPENCODE_API_KEY=oc_test_secret\nOPENCODE_GO_API_KEY=ocgo_test_secret\nZAI_API_KEY=zai_secret\nCHUTES_API_KEY=chutes_secret\nCEREBRAS_API_KEY=cerebras_secret\nOPENAI_COMPAT_API_KEY=compat_secret\nCURSOR_API_KEY='my_cursor_secret_value'\nOPENAI_API_KEY=sk-test-openai-example\nAZURE_OPENAI_API_KEY=azure-openai-secret\n";
    let out = redact_secrets(input);
    assert!(out.contains("OPENROUTER_API_KEY=[REDACTED_SECRET]"));
    assert!(out.contains("OPENCODE_API_KEY=[REDACTED_SECRET]"));
    assert!(out.contains("OPENCODE_GO_API_KEY=[REDACTED_SECRET]"));
    assert!(out.contains("ZAI_API_KEY=[REDACTED_SECRET]"));
    assert!(out.contains("CHUTES_API_KEY=[REDACTED_SECRET]"));
    assert!(out.contains("CEREBRAS_API_KEY=[REDACTED_SECRET]"));
    assert!(out.contains("OPENAI_COMPAT_API_KEY=[REDACTED_SECRET]"));
    assert!(out.contains("CURSOR_API_KEY=[REDACTED_SECRET]"));
    assert!(out.contains("OPENAI_API_KEY=[REDACTED_SECRET]"));
    assert!(out.contains("AZURE_OPENAI_API_KEY=[REDACTED_SECRET]"));
    assert!(!out.contains("my_cursor_secret_value"));
}

#[test]
fn redact_secrets_redacts_runtime_key_assignment() {
    let key_var = "JCODE_OPENAI_COMPAT_API_KEY_NAME";
    let prev = jcode_env::var(key_var).ok();
    crate::env::set_var(key_var, "GROQ_API_KEY");

    let input = "GROQ_API_KEY=my_secret_token_value";
    let out = redact_secrets(input);
    assert_eq!(out, "GROQ_API_KEY=[REDACTED_SECRET]");

    if let Some(v) = prev {
        crate::env::set_var(key_var, v);
    } else {
        crate::env::remove_var(key_var);
    }
}

#[test]
fn redact_secrets_redacts_mixed_case_token_assignments() {
    let input = "my_token=ya29.ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let out = redact_secrets(input);
    assert!(out.contains("[REDACTED_SECRET]"));
    assert!(!out.contains("ya29.ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"));
}

#[test]
fn redact_secrets_leaves_normal_output_unchanged() {
    let input = "Found 5 files\nfn token_count(input: &str) -> usize { input.len() }\nNo auth errors\nDone.";
    assert_eq!(redact_secrets(input), input);
}

#[test]
fn redact_secrets_redacts_bearer_jwt_aws_and_private_keys() {
    let input = concat!(
        "Authorization: Bearer abcdefghijklmnopqrstuvwxyz0123456789\n",
        // Split so the repo secret scanner does not flag this synthetic key.
        "aws=AKIA",
        "ABCDEFGHIJKLMNOP\n",
        "jwt=eyJabcdefghijk.abcdefghijkl.abcdefghijkl\n",
        "-----BEGIN PRIVATE KEY-----\nsecret-material\n-----END PRIVATE KEY-----\n",
    );
    let out = redact_secrets(input);
    assert!(!out.contains("abcdefghijklmnopqrstuvwxyz0123456789"));
    assert!(!out.contains(concat!("AKIA", "ABCDEFGHIJKLMNOP")));
    assert!(!out.contains("eyJabcdefghijk"));
    assert!(!out.contains("secret-material"));
    assert!(out.matches("[REDACTED_SECRET]").count() >= 4);
}

#[test]
fn redact_preview_secrets_handles_inline_and_truncated_credentials() {
    // A collapsed, truncated status preview: the assignment is mid-line and
    // the token is cut short, so the line-anchored patterns never match.
    let preview = "please deploy to prod with DB_PASSWORD=hunter2hunter2 and api-key: abc123def then use sk-ant-oat01-ABCDE...";
    let out = redact_preview_secrets(preview);
    assert!(!out.contains("hunter2"), "{out}");
    assert!(!out.contains("abc123def"), "{out}");
    assert!(!out.contains("sk-ant-oat01"), "{out}");
    assert!(out.contains("DB_PASSWORD=[REDACTED_SECRET]"), "{out}");
    assert!(out.starts_with("please deploy to prod with"), "{out}");

    let url = redact_preview_secrets("clone https://bot:s3cr3tvalue@git.example.com/repo.git");
    assert!(!url.contains("s3cr3tvalue"), "{url}");
    assert!(url.contains("git.example.com/repo.git"), "{url}");

    let quoted = redact_preview_secrets("set token = \"two words\" now");
    assert!(!quoted.contains("two words"), "{quoted}");
    assert!(quoted.ends_with("now"), "{quoted}");
}

#[test]
fn redact_preview_secrets_leaves_ordinary_prose_alone() {
    for text in [
        "Fix the tokenizer: it drops the last token",
        "investigate password reset flow and cookie banner",
        "review PR #42 at https://github.com/1jehuang/jcode/pull/42",
        "skip flaky test in secret_store.rs",
    ] {
        assert_eq!(redact_preview_secrets(text), text);
    }
}
