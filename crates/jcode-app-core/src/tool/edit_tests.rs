// Purpose: Check canonical and legacy edit input, ordered replacements and numbered diff excerpts.
// Invariants: Retain required operation fields through provider normalization and reject incomplete or ambiguous edits.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/edit_tests.rs
// ├── crates/jcode-app-core/src/tool/edit.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-schema-dialect/src/lib.rs
// └── external: serde_json [test]
use super::*;

#[test]
fn schema_requires_canonical_nonempty_edits() {
    let schema = EditTool::new().parameters_schema();
    assert_eq!(schema["required"], json!(["file_path", "edits"]));
    for legacy_field in ["old_string", "new_string", "replace_all"] {
        assert!(schema["properties"].get(legacy_field).is_none());
    }
    let edits = &schema["properties"]["edits"];
    assert_eq!(edits["type"], "array");
    assert_eq!(edits["minItems"], 1);
    assert_eq!(edits["items"]["type"], "object");
    assert_eq!(
        edits["items"]["required"],
        json!(["old_string", "new_string"])
    );
    for field in ["old_string", "new_string"] {
        assert_eq!(edits["items"]["properties"][field]["type"], "string");
    }
}

#[test]
fn legacy_single_edit_remains_executable_without_advertising_it() {
    let input: EditInput = serde_json::from_value(json!({
        "file_path": "f", "old_string": "a", "new_string": "b", "replace_all": true
    }))
    .unwrap();
    let operations = input.operations().unwrap();
    let (updated, applied) = apply_edits("a a", &operations, "f").unwrap();
    assert_eq!(updated, "b b");
    assert_eq!(applied[0].occurrences, 2);
}

#[test]
fn schema_normalization_preserves_required_edit_operations() {
    let schema = EditTool::new().parameters_schema();
    for spec in jcode_schema_dialect::registry::ALL {
        let normalized = jcode_schema_dialect::dialect::apply(&schema, spec);
        assert_eq!(normalized["required"], schema["required"], "{}", spec.id);
        assert_eq!(
            normalized["properties"]["edits"]["items"]["required"],
            json!(["old_string", "new_string"]),
            "{}",
            spec.id
        );
        assert!(
            jcode_schema_dialect::must_not_contain_unsupported_constructs(&normalized, spec)
                .is_empty(),
            "{}",
            spec.id
        );
        // Some dialects strip minItems, so executor validation remains essential.
    }
    let strict = jcode_provider_core::openai_schema::strict_normalize_schema(&schema);
    // Strict mode makes optional fields nullable. Canonical edits and their
    // replacement strings must remain non-nullable now that they are required.
    assert_eq!(strict["properties"]["edits"]["type"], "array");
    assert_eq!(strict["properties"]["edits"]["minItems"], 1);
    for field in ["old_string", "new_string"] {
        assert_eq!(
            strict["properties"]["edits"]["items"]["properties"][field]["type"],
            "string"
        );
    }
}

#[test]
fn input_rejects_empty_or_incomplete_canonical_edits() {
    let empty: EditInput = serde_json::from_value(json!({"file_path":"f","edits":[]})).unwrap();
    assert!(empty.operations().is_err());
    for edit in [
        json!({}),
        json!({"old_string":"a"}),
        json!({"new_string":"b"}),
    ] {
        assert!(
            serde_json::from_value::<EditInput>(json!({"file_path":"f","edits":[edit]})).is_err()
        );
    }
}

#[test]
fn test_generate_diff_single_line_change() {
    let old = "hello world";
    let new = "hello rust";
    let diff = generate_diff(old, new, 10);

    // Compact format: "10- content" / "10+ content"
    assert!(diff.contains("10- hello world"), "Should show deleted line");
    assert!(diff.contains("10+ hello rust"), "Should show added line");
}

#[test]
fn test_generate_diff_multi_line() {
    let old = "line one\nline two\nline three";
    let new = "line one\nmodified two\nline three";
    let diff = generate_diff(old, new, 5);

    // Line 6 should be the changed line (5 + 1 for "line two")
    assert!(diff.contains("6- line two"), "Should show deleted line");
    assert!(diff.contains("6+ modified two"), "Should show added line");
    // Equal lines should not appear
    assert!(
        !diff.contains("line one"),
        "Should not show unchanged lines"
    );
    assert!(
        !diff.contains("line three"),
        "Should not show unchanged lines"
    );
}

#[test]
fn test_generate_diff_addition_only() {
    let old = "first\nthird";
    let new = "first\nsecond\nthird";
    let diff = generate_diff(old, new, 1);

    assert!(diff.contains("+ second"), "Should show added line");
}

#[test]
fn test_generate_diff_deletion_only() {
    let old = "first\nsecond\nthird";
    let new = "first\nthird";
    let diff = generate_diff(old, new, 1);

    assert!(diff.contains("- second"), "Should show deleted line");
}

#[test]
fn test_generate_diff_no_changes() {
    let old = "same content";
    let new = "same content";
    let diff = generate_diff(old, new, 1);

    assert!(diff.is_empty(), "No changes should produce empty diff");
}

#[test]
fn test_generate_diff_line_number_format() {
    let old = "old";
    let new = "new";
    let diff = generate_diff(old, new, 42);

    // Compact format: no padding
    assert!(
        diff.contains("42- old"),
        "Should have line number directly before minus"
    );
    assert!(
        diff.contains("42+ new"),
        "Should have line number directly before plus"
    );
}

fn op(old: &str, new: &str) -> EditOperation {
    EditOperation {
        old_string: old.into(),
        new_string: new.into(),
        replace_all: false,
    }
}

#[test]
fn apply_edits_is_all_or_nothing() {
    let error = apply_edits(
        "alpha\nbeta\ngamma\n",
        &[op("alpha", "a"), op("missing", "x"), op("gamma", "g")],
        "f.rs",
    )
    .err()
    .unwrap()
    .to_string();
    assert!(error.contains("No changes written to f.rs"), "{error}");
    assert!(error.contains("1 of 3 edits failed"), "{error}");
    assert!(error.contains("Edit 2: old_string not found"), "{error}");
}

#[test]
fn apply_edits_applies_sequentially() {
    let (content, applied) = apply_edits(
        "alpha\nbeta\n",
        &[op("alpha", "temp"), op("temp", "done"), op("beta", "b")],
        "f.rs",
    )
    .unwrap();
    assert_eq!(content, "done\nb\n");
    assert_eq!(applied.len(), 3);
    assert_eq!(applied[2].start_line, 2);
}

#[test]
fn apply_edits_rejects_ambiguous_match_without_replace_all() {
    assert!(apply_edits("x x", &[op("x", "y")], "f").is_err());
    let mut all = op("x", "y");
    all.replace_all = true;
    let (content, applied) = apply_edits("x x", &[all], "f").unwrap();
    assert_eq!(content, "y y");
    assert_eq!(applied[0].occurrences, 2);
}

#[test]
fn input_accepts_single_or_array_but_not_both() {
    let parse = |value: Value| serde_json::from_value::<EditInput>(value).unwrap();
    assert_eq!(
        parse(json!({"file_path":"f","old_string":"a","new_string":"b"}))
            .operations()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
            parse(json!({"file_path":"f","edits":[{"old_string":"a","new_string":"b"},{"old_string":"c","new_string":"d"}]}))
                .operations()
                .unwrap()
                .len(),
            2
        );
    assert!(
        parse(json!({"file_path":"f","edits":[],"old_string":"a","new_string":"b"}))
            .operations()
            .is_err()
    );
    assert!(parse(json!({"file_path":"f"})).operations().is_err());
    assert!(
        parse(json!({"file_path":"f","old_string":"a"}))
            .operations()
            .is_err()
    );
}

#[test]
fn test_find_line_number() {
    let content = "line 1\nline 2\nline 3\nline 4";

    assert_eq!(find_line_number(content, "line 1"), 1);
    assert_eq!(find_line_number(content, "line 2"), 2);
    assert_eq!(find_line_number(content, "ine 2"), 2);
    assert_eq!(find_line_number(content, "line 3"), 3);
    assert_eq!(find_line_number(content, "line 4"), 4);
    assert_eq!(find_line_number(content, "not found"), 1);
}

#[test]
fn test_extract_context() {
    let content = "line 1\nline 2\nline 3\nline 4\nline 5\nline 6\nline 7\nline 8\nline 9\nline 10";

    // Edit at line 5, with 2 lines padding
    let (start, end, ctx) = extract_context(content, 5, 5, 2);

    assert_eq!(start, 3, "Should start at line 3 (5 - 2)");
    assert_eq!(end, 7, "Should end at line 7 (5 + 2)");
    assert!(ctx.contains("line 3"), "Should include line 3");
    assert!(ctx.contains("line 5"), "Should include edited line 5");
    assert!(ctx.contains("line 7"), "Should include line 7");
    assert!(!ctx.contains("line 2"), "Should not include line 2");
    assert!(!ctx.contains("line 8"), "Should not include line 8");
}

#[test]
fn test_extract_context_at_start() {
    let content = "line 1\nline 2\nline 3\nline 4\nline 5";

    // Edit at line 1, with 2 lines padding - shouldn't go negative
    let (start, _end, ctx) = extract_context(content, 1, 1, 2);

    assert_eq!(start, 1, "Should start at line 1 (can't go before)");
    assert!(ctx.contains("line 1"), "Should include line 1");
    assert!(ctx.contains("line 3"), "Should include line 3");
}

#[test]
fn test_extract_context_at_end() {
    let content = "line 1\nline 2\nline 3\nline 4\nline 5";

    // Edit at line 5, with 2 lines padding - shouldn't go past end
    let (_start, end, ctx) = extract_context(content, 5, 5, 2);

    assert_eq!(end, 5, "Should end at line 5 (can't go past)");
    assert!(ctx.contains("line 5"), "Should include line 5");
    assert!(ctx.contains("line 3"), "Should include line 3");
}

#[test]
fn test_extract_context_range_past_end() {
    let content = "line 1\nline 2\nline 3\nline 4\nline 5";

    // Edit range extends past the end of the file.
    let (start, end, ctx) = extract_context(content, 4, 10, 1);

    assert_eq!(start, 3, "Should start at line 3 (4 - 1)");
    assert_eq!(end, 5, "Should clamp to last line");
    assert!(ctx.contains("line 3"), "Should include line 3");
    assert!(ctx.contains("line 5"), "Should include line 5");
}
