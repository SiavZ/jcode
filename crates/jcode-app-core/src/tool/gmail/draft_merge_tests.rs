// Purpose: Check search schema compatibility, recipient summaries and draft field precedence.
// Invariants: Distinguish missing fields from explicit empty headers and retain the existing reply reference.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/gmail/draft_merge_tests.rs
// ├── crates/jcode-app-core/src/tool/gmail.rs
// ├── crates/jcode-app-core/src/tool/gmail/compose.rs
// ├── crates/jcode-base/src/gmail.rs
// ├── crates/jcode-base/src/gmail/messages.rs
// ├── crates/jcode-tool-core/src/lib.rs
// └── external: serde_json [test]
use super::*;
use crate::tool::Tool;
use serde_json::json;

#[test]
fn schema_advertises_search_without_legacy_list_alias() {
    let schema = GmailTool::new().parameters_schema();
    let actions = schema["properties"]["action"]["enum"].as_array().unwrap();
    assert!(actions.contains(&json!("search")));
    assert!(!actions.contains(&json!("list")));
    // The runtime deserializer still accepts old transcripts. Execution
    // continues to route both spellings through the same list_messages arm.
    let legacy: GmailInput = serde_json::from_value(json!({
        "action": "list", "query": "is:unread", "label_ids": ["INBOX"], "max_results": 5
    }))
    .unwrap();
    assert_eq!(legacy.action, "list");
    assert_eq!(legacy.query.as_deref(), Some("is:unread"));
    assert_eq!(legacy.label_ids.unwrap(), vec!["INBOX"]);
    assert_eq!(legacy.max_results, Some(5));
}

fn draft_message() -> gmail::Message {
    serde_json::from_value(json!({
        "id": "m1",
        "threadId": "t1",
        "payload": {
            "headers": [
                {"name": "To", "value": "richard@varrock.vc"},
                {"name": "Bcc", "value": "bflora@ycombinator.com"},
                {"name": "Subject", "value": "Re: Intro"},
                {"name": "In-Reply-To", "value": "<abc@mail.gmail.com>"}
            ],
            "mimeType": "text/plain",
            "body": {"data": "SGVsbG8"}
        }
    }))
    .unwrap()
}

#[test]
fn omitted_fields_keep_current_values_and_threading() {
    let msg = draft_message();
    let merged = merge_draft_fields(
        Some(&msg),
        DraftFieldInput {
            body: Some("New body"),
            ..Default::default()
        },
    );
    assert_eq!(merged.to.as_deref(), Some("richard@varrock.vc"));
    assert_eq!(merged.bcc.as_deref(), Some("bflora@ycombinator.com"));
    assert_eq!(merged.cc, None);
    assert_eq!(merged.subject, "Re: Intro");
    assert_eq!(merged.body, "New body");
    assert_eq!(merged.in_reply_to.as_deref(), Some("<abc@mail.gmail.com>"));
}

#[test]
fn explicit_fields_override() {
    let msg = draft_message();
    let merged = merge_draft_fields(
        Some(&msg),
        DraftFieldInput {
            to: Some("a@b.c"),
            cc: Some("c@d.e"),
            subject: Some("Hi"),
            ..Default::default()
        },
    );
    assert_eq!(merged.to.as_deref(), Some("a@b.c"));
    assert_eq!(merged.cc.as_deref(), Some("c@d.e"));
    assert_eq!(merged.subject, "Hi");
    assert_eq!(merged.body, "Hello");
}

#[test]
fn empty_bcc_clears_existing() {
    let msg = draft_message();
    let merged = merge_draft_fields(
        Some(&msg),
        DraftFieldInput {
            bcc: Some(""),
            ..Default::default()
        },
    );
    assert_eq!(merged.bcc, None);
}

#[test]
fn recipient_summary_lists_only_set_headers() {
    let r = gmail::Recipients {
        to: "david@hey.com",
        cc: Some(" "),
        bcc: Some("bflora@ycombinator.com"),
    };
    assert_eq!(
        recipient_summary(&r),
        "To: david@hey.com\nBcc: bflora@ycombinator.com"
    );
}

#[test]
fn no_current_message() {
    let merged = merge_draft_fields(None, DraftFieldInput::default());
    assert_eq!(merged.to, None);
    assert_eq!(merged.subject, "");
}
