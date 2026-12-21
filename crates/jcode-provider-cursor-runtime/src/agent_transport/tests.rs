// Purpose: Exercise model routing, host overrides, request envelopes, text decoding and bidirectional acknowledgements.
// Invariants: Use synthetic frames, restore the host override and verify MCP correlation and opaque blob bytes.
// Outbound module/file tree:
// crates/jcode-provider-cursor-runtime/src/agent_transport/tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport/blobs.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport/endpoint.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport/exec.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport/request.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport/response.rs
// ├── crates/jcode-provider-cursor-runtime/src/catalog.rs
// ├── crates/jcode-provider-cursor-runtime/src/wire.rs
// ├── external: serde_json [test]
// └── external: tokio [test]
use super::endpoint::normalize_agent_host;
use super::request::{ResolvedModel, connect_frame, field_ld, field_str, heartbeat_frame};
use super::response::iter_fields;
use super::*;

#[test]
fn usable_model_decoder_reads_wire_ids_and_deduplicates() {
    let response = ["composer-2.5", "gpt-5.4-high", "composer-2.5"]
        .into_iter()
        .flat_map(|model| field_ld(1, &field_str(1, model)))
        .collect::<Vec<_>>();
    assert_eq!(
        crate::decode_agent_models(&response).unwrap(),
        vec!["composer-2.5", "gpt-5.4-high"]
    );
}

/// Issue #1226 and the Cursor support guidance: the AgentService accepts
/// only base ids, with speed/effort carried as separate params.
#[test]
fn resolve_model_id_reduces_composite_ids_to_base_ids() {
    let cases = [
        // Cursor rejects bare `grok-4.6` (ERROR_BAD_MODEL_NAME); its
        // catalog only serves the `cursor-grok-4.6-*` ids.
        (
            "cursor-grok-4.6-high-fast",
            "cursor-grok-4.6-high-fast",
            true,
        ),
        ("grok-4.6", "cursor-grok-4.6-high", false),
        ("grok-4.7", "grok-4.7", false),
        ("claude-opus-5-thinking-high", "claude-opus-5", false),
        ("claude-opus-5-thinking-high-fast", "claude-opus-5", true),
        ("gpt-5.4-high", "gpt-5.4", false),
        ("gpt-5.6-sol-xhigh", "gpt-5.6-sol", false),
        ("gemini-3.7-flash-high", "gemini-3.7-flash", false),
        ("gemini-3.1-pro", "gemini-3.1-pro", false),
        ("sonnet-4.6", "sonnet-4.6", false),
        ("cursor:grok-4.6", "cursor-grok-4.6-high", false),
    ];
    for (input, id, fast) in cases {
        assert_eq!(
            resolve_model_id(input, None),
            ResolvedModel {
                id: id.to_string(),
                fast
            },
            "{input}"
        );
    }
}

/// Cursor: `composer-2.5` with no params defaults to the Fast variant.
/// Live catalog (GetUsableModels, 2026-09-29): exact ids pass through,
/// base ids map to the variant Cursor labels with the plain model name.
#[test]
fn resolve_model_id_uses_live_catalog_ids() {
    let catalog: Vec<String> = [
        "composer-2.5",
        "composer-2.5-fast",
        "grok-4.7-high",
        "grok-4.7-high-fast",
        "grok-4.7-low",
        "cursor-grok-4.6-low",
        "cursor-grok-4.6-high",
        "cursor-grok-4.6-high-fast",
        "cursor-grok-4.6-xhigh",
        "claude-opus-5-5-low",
        "claude-opus-5-5-high",
        "claude-opus-5-5-high-fast",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let r = |m: &str, f: Option<bool>| resolve_model_id_with_catalog(m, f, &catalog);

    // Exact ids are sent verbatim.
    assert_eq!(r("cursor-grok-4.6-xhigh", None).id, "cursor-grok-4.6-xhigh");
    assert_eq!(r("grok-4.7-low", None).id, "grok-4.7-low");
    // Bare base ids Cursor rejects map onto the catalog.
    assert_eq!(r("grok-4.6", None).id, "cursor-grok-4.6-high");
    assert_eq!(r("grok-4.6", Some(true)).id, "cursor-grok-4.6-high-fast");
    assert_eq!(r("cursor:grok-4.6", None).id, "cursor-grok-4.6-high");
    assert_eq!(r("claude-opus-5-5", None).id, "claude-opus-5-5-high");
    assert_eq!(r("grok-4.7", None).id, "grok-4.7-high");
    // /fast toggles between catalog siblings.
    let fast = r("cursor-grok-4.6-high", Some(true));
    assert_eq!(
        (fast.id.as_str(), fast.fast),
        ("cursor-grok-4.6-high-fast", true)
    );
    let slow = r("cursor-grok-4.6-high-fast", Some(false));
    assert_eq!(
        (slow.id.as_str(), slow.fast),
        ("cursor-grok-4.6-high", false)
    );
    // Composer keeps its Fast default.
    let composer = r("composer-2.5", None);
    assert_eq!(
        (composer.id.as_str(), composer.fast),
        ("composer-2.5", true)
    );
    // Unknown models fall back to the base id.
    assert_eq!(r("gpt-5.4-high", None).id, "gpt-5.4");
}

#[test]
fn composer_defaults_to_fast_and_respects_override() {
    assert!(resolve_model_id("composer-2.5", None).fast);
    assert_eq!(
        resolve_model_id("composer-2.5-fast", None).id,
        "composer-2.5"
    );
    assert_eq!(resolve_model_id("composer-2-fast", None).id, "composer-2");
    assert!(!resolve_model_id("composer-2.5", Some(false)).fast);
    assert!(resolve_model_id("grok-4.6", Some(true)).fast);
    assert!(!resolve_model_id("grok-4.6-high-fast", Some(false)).fast);
}

#[test]
fn run_request_encodes_base_id_and_fast_param() {
    let frame = build_run_frames(
        "hi",
        &resolve_model_id("cursor-grok-4.6-high-fast", None),
        "/tmp",
        &[],
        "req",
    )
    .unwrap()
    .into_iter()
    .next()
    .unwrap();
    let (_, payload, _) = next_frame(&frame).unwrap().unwrap();
    let run_request = iter_fields(&payload)
        .find(|field| field.field == 1 && field.wire == 2)
        .unwrap();
    let requested_model = iter_fields(run_request.data)
        .find(|field| field.field == 9 && field.wire == 2)
        .unwrap();
    let id = iter_fields(requested_model.data)
        .find(|field| field.field == 1 && field.wire == 2)
        .and_then(|field| std::str::from_utf8(field.data).ok());
    assert_eq!(id, Some("cursor-grok-4.6-high-fast"));
    let fast = iter_fields(requested_model.data)
        .find(|field| field.field == 3 && field.wire == 2)
        .and_then(|meta| {
            iter_fields(meta.data)
                .find(|field| field.field == 2 && field.wire == 2)
                .and_then(|field| std::str::from_utf8(field.data).ok())
        });
    assert_eq!(fast, Some("true"));
}

#[test]
fn run_request_uses_current_model_metadata_shape() {
    let frame = build_run_frames(
        "hello",
        &resolve_model_id("composer-2.5", Some(false)),
        "/tmp",
        &[],
        "request-id",
    )
    .unwrap()
    .into_iter()
    .next()
    .unwrap();
    let (_, payload, _) = next_frame(&frame).unwrap().unwrap();
    let run_request = iter_fields(&payload)
        .find(|field| field.field == 1 && field.wire == 2)
        .unwrap();

    let requested_model = iter_fields(run_request.data)
        .find(|field| field.field == 9 && field.wire == 2)
        .unwrap();
    assert_eq!(
        iter_fields(requested_model.data)
            .find(|field| field.field == 1 && field.wire == 2)
            .and_then(|field| std::str::from_utf8(field.data).ok()),
        Some("composer-2.5")
    );
    let fast_metadata = iter_fields(requested_model.data)
        .find(|field| field.field == 3 && field.wire == 2)
        .unwrap();
    assert_eq!(
        iter_fields(fast_metadata.data)
            .find(|field| field.field == 1 && field.wire == 2)
            .and_then(|field| std::str::from_utf8(field.data).ok()),
        Some("fast")
    );
    assert_eq!(
        iter_fields(fast_metadata.data)
            .find(|field| field.field == 2 && field.wire == 2)
            .and_then(|field| std::str::from_utf8(field.data).ok()),
        Some("false")
    );
    assert!(iter_fields(run_request.data).any(|field| field.field == 3 && field.wire == 2));

    let catalog_entries = iter_fields(run_request.data)
        .filter(|field| field.field == 14 && field.wire == 2)
        .collect::<Vec<_>>();
    let catalog_ids = catalog_entries
        .iter()
        .map(|field| {
            iter_fields(field.data)
                .find(|nested| nested.field == 1 && nested.wire == 2)
                .and_then(|nested| std::str::from_utf8(nested.data).ok())
                .unwrap()
        })
        .collect::<Vec<_>>();
    assert_eq!(catalog_ids, vec!["default", "composer-2.5"]);
    for entry in catalog_entries {
        let metadata = iter_fields(entry.data)
            .find(|field| field.field == 3 && field.wire == 2)
            .unwrap();
        assert_eq!(
            iter_fields(metadata.data)
                .find(|field| field.field == 1 && field.wire == 2)
                .and_then(|field| std::str::from_utf8(field.data).ok()),
            Some("fast")
        );
    }
}

/// Regression test for issue #637: teams routed to a region reject the
/// hardcoded `global` agent host, so a regional endpoint expressed as a full
/// URL must reduce to a bare host.
#[test]
fn normalize_agent_host_reduces_urls_to_bare_hosts() {
    assert_eq!(
        normalize_agent_host("https://agentn.us.api5.cursor.sh"),
        Some("agentn.us.api5.cursor.sh".to_string())
    );
    assert_eq!(
        normalize_agent_host("http://agentn.eu.api5.cursor.sh/agent.v1.AgentService/Run"),
        Some("agentn.eu.api5.cursor.sh".to_string())
    );
    // Already-bare hosts pass through, case-normalized.
    assert_eq!(
        normalize_agent_host("  AgentN.US.api5.cursor.sh  "),
        Some("agentn.us.api5.cursor.sh".to_string())
    );
    assert_eq!(normalize_agent_host(""), None);
    assert_eq!(normalize_agent_host("   "), None);
    assert_eq!(normalize_agent_host("https://"), None);
}

/// The normalized host is used as both the DNS name and the TLS
/// `ServerName`, so an explicit port must be stripped rather than carried
/// into either. Raised in review of the #637 fix.
#[test]
fn normalize_agent_host_strips_explicit_ports() {
    assert_eq!(
        normalize_agent_host("https://agentn.us.api5.cursor.sh:443/agent.v1.AgentService/Run"),
        Some("agentn.us.api5.cursor.sh".to_string())
    );
    assert_eq!(
        normalize_agent_host("agentn.us.api5.cursor.sh:443"),
        Some("agentn.us.api5.cursor.sh".to_string())
    );
    // A bare port with no host is not a usable host.
    assert_eq!(normalize_agent_host(":443"), None);
}

/// `agent_host()` must normalize env overrides the same way it normalizes
/// the cached CLI value: people copy these out of `cli-config.json` or a
/// browser, so the full-URL spelling has to work. Raised in review of #637.
#[test]
fn agent_host_normalizes_env_overrides() {
    // Serialized against other env-mutating tests in this module by the
    // shared lock in jcode-base.
    let _guard = jcode_base::storage::lock_test_env();
    let prev = jcode_env::var_os("JCODE_CURSOR_AGENT_HOST");

    jcode_base::env::set_var(
        "JCODE_CURSOR_AGENT_HOST",
        "https://agentn.us.api5.cursor.sh/agent.v1.AgentService/Run",
    );
    assert_eq!(agent_host(), "agentn.us.api5.cursor.sh");

    jcode_base::env::set_var("JCODE_CURSOR_AGENT_HOST", "agentn.eu.api5.cursor.sh:443");
    assert_eq!(agent_host(), "agentn.eu.api5.cursor.sh");

    // A blank override must not win; it falls through to the next source.
    jcode_base::env::set_var("JCODE_CURSOR_AGENT_HOST", "   ");
    assert_ne!(agent_host(), "   ");

    match prev {
        Some(value) => jcode_base::env::set_var("JCODE_CURSOR_AGENT_HOST", value),
        None => jcode_base::env::remove_var("JCODE_CURSOR_AGENT_HOST"),
    }
}

#[test]
fn frames_are_well_formed_connect_frames() {
    let frames = build_run_frames(
        "hi",
        &resolve_model_id("composer-2.5", None),
        "/tmp",
        &[],
        "req",
    )
    .unwrap();
    assert!(!frames.is_empty());
    for frame in &frames {
        assert!(frame.len() >= 5);
        let len = u32::from_be_bytes([frame[1], frame[2], frame[3], frame[4]]) as usize;
        assert_eq!(
            len + 5,
            frame.len(),
            "frame length prefix must match payload"
        );
        assert_eq!(frame[0], 0, "request frames are uncompressed data frames");
    }
}

#[test]
fn frame0_contains_prompt_and_model() {
    let frames = build_run_frames(
        "PROMPT_MARKER",
        &resolve_model_id("composer-2.5", None),
        "/tmp",
        &[],
        "req",
    )
    .unwrap();
    let frame0 = &frames[0];
    let hay = String::from_utf8_lossy(frame0);
    assert!(hay.contains("PROMPT_MARKER"));
    assert!(hay.contains("composer-2.5"));
}

#[test]
fn frame0_advertises_mcp_tools() {
    let tool = jcode_message_types::ToolDefinition {
        name: "read_file".to_string(),
        description: "Read a file".to_string(),
        input_schema: serde_json::json!({"type": "object", "properties": {"path": {"type": "string"}}}),
        defer_loading: false,
    };
    let frames = build_run_frames(
        "hi",
        &resolve_model_id("composer-2.5", None),
        "/tmp",
        &[tool],
        "req",
    )
    .unwrap();
    let frame0 = &frames[0];
    let hay = String::from_utf8_lossy(frame0);
    assert!(hay.contains("read_file"));
    assert!(hay.contains("Read a file"));
}

#[test]
fn routed_prompt_uses_the_same_collision_safe_aliases_as_wire_tools() {
    let tools = vec![
        jcode_message_types::ToolDefinition {
            name: "mcp__server-a__tool.name".to_string(),
            description: "First".to_string(),
            input_schema: serde_json::json!({"type": "object"}),
            defer_loading: false,
        },
        jcode_message_types::ToolDefinition {
            name: "mcp__server_a__tool_name".to_string(),
            description: "Second".to_string(),
            input_schema: serde_json::json!({"type": "object"}),
            defer_loading: false,
        },
    ];
    let prompt = routed_prompt("Do the task", "", &tools);
    let aliases = crate::wire::mcp_wire_aliases(&tools);
    for tool in &tools {
        assert!(prompt.contains(aliases.get(&tool.name).unwrap()));
    }
    assert!(prompt.contains("__"));
    assert!(!prompt.contains("mcp__server-a__tool.name"));
}

#[test]
fn extract_answer_text_reads_nested_chunk() {
    // f1 { f1 { f1: "AUTH" } }
    let leaf = field_str(1, "AUTH");
    let mid = field_ld(1, &leaf);
    let top = field_ld(1, &mid);
    assert_eq!(extract_answer_text(&top).as_deref(), Some("AUTH"));
}

#[test]
fn extract_answer_text_ignores_reasoning() {
    // f1 { f4 { f1: "thinking" } } should not be surfaced as answer text.
    let leaf = field_str(1, "thinking");
    let f4 = field_ld(4, &leaf);
    let top = field_ld(1, &f4);
    assert_eq!(extract_answer_text(&top), None);
    assert_eq!(extract_thinking_text(&top).as_deref(), Some("thinking"));
}

#[test]
fn next_frame_parses_uncompressed() {
    let payload = field_str(1, "hello");
    let frame = connect_frame(&payload);
    let (flag, out, consumed) = next_frame(&frame).unwrap().unwrap();
    assert_eq!(flag, 0);
    assert_eq!(consumed, frame.len());
    assert_eq!(out, payload);
}

#[test]
fn heartbeat_is_stable() {
    assert_eq!(heartbeat_frame(), vec![0, 0, 0, 0, 2, 0x3a, 0x00]);
}

#[test]
fn context_ack_is_framed_once_and_mcp_calls_are_forwarded() {
    use crate::wire::{ExecServerMessage, ExecServerMessageVariant, McpArgs, RequestContextArgs};
    let mut sent = Vec::new();
    let request = |variant| ExecServerMessage {
        id: 7,
        exec_id: "exec:step".into(),
        variant,
    };
    let context = request(ExecServerMessageVariant::RequestContext(
        RequestContextArgs {},
    ));
    let forwarded = exec::handle_exec(context, &[], |frame| {
        sent.push(frame);
        Ok(())
    });
    assert!(forwarded.unwrap().is_none());
    assert_eq!(
        sent,
        vec![connect_frame(&crate::wire::encode_request_context_result(
            7,
            "exec:step",
            &[]
        ))]
    );
    let args = McpArgs {
        name: "cc_read".into(),
        args: serde_json::json!({"path": "notes.txt"}),
        tool_call_id: "call".into(),
        provider_identifier: crate::wire::JCODE_TOOL_PROVIDER.into(),
        tool_name: "read".into(),
    };
    let call = request(ExecServerMessageVariant::Mcp(args.clone()));
    let forwarded = exec::handle_exec(call, &[], |frame| {
        sent.push(frame);
        Ok(())
    });
    assert_eq!(forwarded.unwrap(), Some((7, "exec:step".into(), args)));
    assert_eq!(sent.len(), 1);
}

#[test]
fn blob_exchange_preserves_opaque_bytes_and_request_ids() {
    use crate::wire::{encode_kv_get_blob_result, encode_kv_set_blob_ack, field_varint};
    let mut sent = Vec::new();
    let mut store = HashMap::new();
    let key = field_ld(1, &[0, 255]);
    let value = [255, 0, 1];
    let entry = [key.clone(), field_ld(2, &value)].concat();
    let set = [field_varint(1, 12), field_ld(3, &entry)].concat();
    let get = [field_varint(1, 13), field_ld(2, &key)].concat();
    for request in [&set, &get] {
        blobs::handle_blob(request, &mut store, |frame| {
            sent.push(frame);
            Ok(())
        })
        .unwrap();
    }
    assert_eq!(
        sent,
        vec![
            connect_frame(&encode_kv_set_blob_ack(12)),
            connect_frame(&encode_kv_get_blob_result(13, &value)),
        ]
    );
    assert!(blobs::handle_blob(&[], &mut store, |_| Ok(())).is_err());
}
