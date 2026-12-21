// Purpose: Verify scoped prompt previews, client metadata and cumulative usage after restart.
// Invariants: Check unknown measurements independently of zero and test saturating totals.
// Outbound module/file tree:
// crates/jcode-serverless/src/gateway/session_usage/tests.rs
// ├── crates/jcode-build-meta/src/lib.rs
// ├── crates/jcode-serverless/src/gateway/session_usage.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;
#[test]
fn key_previews_are_masked_before_clipping_and_on_legacy_load() {
    let key = "hf_0123456789abcdefghijklmnop";
    let cropped = preview(&format!("hello {key}"), 12).unwrap();
    assert_eq!(cropped, "hello hf_[re");
    let root = tempfile::tempdir().unwrap();
    let mut records = UsageRecords::load(root.path());
    records.submitted("a", "s", key, None, None, Some(key));
    let file = records.dir.join(record_name("a", "s"));
    let saved = fs::read_to_string(&file).unwrap();
    assert!(!saved.contains(key));
    fs::write(&file, saved.replace("hf_[redacted]", key)).unwrap();
    let rows = UsageRecords::load(root.path()).snapshot(true);
    assert_eq!(rows[0].last_prompt.as_deref(), Some("hf_[redacted]"));
    assert_eq!(rows[0].plan_title.as_deref(), Some("hf_[redacted]"));
}

#[test]
fn previews_are_scoped_bounded_and_visible_before_completion() {
    let legacy: SessionUsageSnapshot =
        serde_json::from_str(r#"{"tenant_id":"a","session_id":"s"}"#).unwrap();
    assert_eq!((legacy.input_tokens, legacy.output_tokens), (None, None));
    assert_eq!(legacy.last_prompt, None);
    assert_eq!(legacy.prompt_count, None);
    assert_eq!(legacy.client_version, None);
    assert_eq!(legacy.client_os, None);
    assert_eq!((legacy.plan_title, legacy.runtime_version), (None, None));
    let dir = tempfile::tempdir().unwrap();
    let mut records = UsageRecords::load(dir.path());
    records.submitted(
        "a",
        "s",
        "  one\n\r\t\u{202e}\u{2069}two\u{2028}three\x1b ",
        Some("1.2.3"),
        Some("macos"),
        Some(&format!("  {}\n😀", "字".repeat(85))),
    );
    records.submitted(
        "b",
        "s",
        &format!("{}😀", "字".repeat(53)),
        None,
        None,
        None,
    );
    let rows = UsageRecords::load(dir.path()).snapshot(true);
    assert_eq!(rows[0].last_prompt.as_deref(), Some("one two three"));
    assert_eq!(rows[0].tokens, None);
    assert_eq!(rows[0].prompt_count, Some(1));
    assert_eq!(rows[1].prompt_count, Some(1));
    assert_eq!(rows[0].client_os.as_deref(), Some("macos"));
    assert_eq!(rows[0].plan_title, Some("字".repeat(85)));
    assert_eq!(
        rows[0].runtime_version,
        Some(jcode_build_meta::semver().to_owned())
    );
    assert_eq!(records.snapshot(false)[0].plan_title, None);
    assert_eq!(rows[0].client_version.as_deref(), Some("1.2.3"));
    assert_eq!(rows[1].client_version, None);
    assert_eq!(rows[1].last_prompt, Some("字".repeat(53)));
    let mut records = UsageRecords::load(dir.path());
    records.submitted("a", "s", "\u{200f}\n", None, None, None);
    assert_eq!(
        UsageRecords::load(dir.path()).snapshot(true)[0].client_os,
        None
    );
    assert_eq!(
        UsageRecords::load(dir.path()).snapshot(true)[0].client_version,
        None
    );
    assert_eq!(records.snapshot(true)[1].prompt_count, Some(1));
    assert!(
        serde_json::to_value(&records.snapshot(false)[0])
            .unwrap()
            .get("prompt_count")
            .is_none()
    );
    assert_eq!(
        UsageRecords::load(dir.path()).snapshot(true)[0].prompt_count,
        Some(2)
    );
    assert_eq!(records.snapshot(true)[0].last_prompt, None);
    assert_eq!(records.snapshot(true)[0].plan_title, None);
}
#[test]
fn scoped_totals_survive_restart_and_missing_data_is_not_zero() {
    let dir = tempfile::tempdir().unwrap();
    let mut rows = UsageRecords::load(dir.path());
    let turn = |tenant: &str, count, tokens, api_cost_usd| CompletedTurn {
        tenant: tenant.into(),
        session: "same".into(),
        provider: "anthropic".into(),
        count,
        usage: Some(TurnUsage {
            response_usage: None,
            execution_env: (tenant == "a" && count == 1).then(|| "station".into()),
            execution_env_local: (count == 1).then_some(true),
            model: "model".into(),
            tokens,
            input_tokens: Some(u64::MAX),
            output_tokens: Some(0),
            api_cost_usd,
        }),
    };
    rows.record(turn("a", 1, Some(10), Some(0.1)));
    rows.served_error("a", "same", "502 Bad Gateway", "earlier");
    rows.served_error("a", "same", "409 Conflict", "latest");
    rows.record(turn("b", 1, Some(0), Some(0.0)));
    rows.record(turn("c", 2, Some(1), Some(0.1)));
    let mut restored = UsageRecords::load(dir.path());
    restored.record(turn("a", 2, Some(2), None));
    assert_eq!(
        restored.snapshot(true)[0]
            .last_error
            .as_ref()
            .unwrap()
            .message,
        "409: latest"
    );
    assert!(restored.snapshot(true)[1].last_error.is_none());
    assert_eq!(
        restored.snapshot(true)[0].execution_env.as_deref(),
        Some("station")
    );
    assert_eq!(restored.snapshot(true)[1].execution_env, None);
    assert_eq!(restored.snapshot(true)[0].execution_env_local, Some(true));
    assert_eq!(restored.snapshot(true)[1].execution_env_local, Some(true));
    let rows = restored.snapshot(false);
    assert!(
        serde_json::to_value(&rows[0])
            .unwrap()
            .get("execution_env_local")
            .is_none()
    );
    let mut changed = turn("a", 3, None, None);
    let usage = changed.usage.as_mut().unwrap();
    usage.execution_env = Some("different".into());
    usage.execution_env_local = None;
    restored.record(changed);
    let row = &restored.snapshot(true)[0];
    assert_eq!(row.execution_env.as_deref(), Some("different"));
    assert_eq!(row.execution_env_local, None);
    assert_eq!(rows[0].execution_env, None);
    assert_eq!(
        (rows[0].input_tokens, rows[0].output_tokens),
        (None, Some(0))
    );
    assert_eq!((rows[2].input_tokens, rows[2].output_tokens), (None, None));
    assert_eq!((rows[0].tokens, rows[0].api_cost_usd), (Some(12), None));
    assert_eq!((rows[1].tokens, rows[1].api_cost_usd), (Some(0), Some(0.0)));
    assert_eq!((rows[2].tokens, rows[2].api_cost_usd), (None, None));
}
