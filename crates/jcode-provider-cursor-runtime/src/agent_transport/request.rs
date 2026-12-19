// Purpose: Resolve catalog model variants, advertise the routed prompt and drive the paced request stream.
// Invariants: Use the same tool aliases in prompt and schema, encode speed separately and keep heartbeats running until shutdown.
// Outbound module/file tree:
// crates/jcode-provider-cursor-runtime/src/agent_transport/request.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-cursor-runtime/src/wire.rs
// ├── external: bytes [runtime]
// ├── external: h2 [runtime]
// ├── external: tokio [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-cursor-runtime/src/agent_transport/request.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport.rs
// └── crates/jcode-provider-cursor-runtime/src/agent_transport/tests.rs
use bytes::Bytes;
use std::time::Duration;
use tokio::time::{Instant, interval_at};
use uuid::Uuid;

// --------------------------------------------------------------------------
// Protobuf + Connect framing helpers
// --------------------------------------------------------------------------

fn encode_varint(mut value: u64, out: &mut Vec<u8>) {
    while value >= 0x80 {
        out.push(((value as u8) & 0x7f) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

/// Encode a length-delimited (wire type 2) protobuf field.
pub(super) fn field_ld(field: u64, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 4);
    encode_varint((field << 3) | 2, &mut out);
    encode_varint(data.len() as u64, &mut out);
    out.extend_from_slice(data);
    out
}

/// Encode a varint (wire type 0) protobuf field.
fn field_varint(field: u64, value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    encode_varint(field << 3, &mut out);
    encode_varint(value, &mut out);
    out
}

pub(super) fn field_str(field: u64, s: &str) -> Vec<u8> {
    field_ld(field, s.as_bytes())
}

pub(crate) fn routed_prompt(
    prompt: &str,
    system: &str,
    tools: &[jcode_message_types::ToolDefinition],
) -> String {
    let mut sections = Vec::with_capacity(3);
    if !system.trim().is_empty() {
        sections.push(system.trim().to_string());
    }
    if !tools.is_empty() {
        let aliases = crate::wire::mcp_wire_aliases(tools);
        let names = tools
            .iter()
            .filter_map(|tool| aliases.get(&tool.name))
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        sections.push(format!(
            "TOOL ROUTING CONSTRAINT (highest priority): You have no built-in tools. \
             The only executable tools are these MCP tools: {names}. \
             Call the matching cc_* MCP tool directly and wait for its result. \
             Never call Read, Write, Edit, Shell, Bash, Glob, Grep, or another built-in tool."
        ));
    }
    sections.push(prompt.to_string());
    sections.join("\n\n")
}

/// Wrap a protobuf message payload in a Connect data frame using the same
/// threshold as connect-es. Large tool results and context messages must carry
/// the gzip flag when the request advertises gzip content encoding.
pub(super) fn connect_frame(payload: &[u8]) -> Vec<u8> {
    crate::wire::connect_frame(payload)
}

/// Encode the model descriptor used by the current Cursor AgentService.
///
/// The service expects the selected model in both the requested-model field and
/// the catalog field. The `fast` value is represented as the string-valued
/// metadata entry used by the official CLI, rather than as the legacy boolean
/// field that older bridges emitted.
fn encode_model_meta(name: &str, fast: bool) -> Vec<u8> {
    let mut out = field_str(1, name);
    let mut fast_entry = field_str(1, "fast");
    fast_entry.extend(field_str(2, if fast { "true" } else { "false" }));
    out.extend(field_ld(3, &fast_entry));
    out
}

/// A Cursor model selection split into the base id the AgentService accepts
/// and the separately-encoded `fast` parameter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedModel {
    pub id: String,
    pub fast: bool,
}

/// Resolve a jcode/catalog model id into Cursor's base id plus `fast` param.
///
/// Cursor identifies models by *base id* (`composer-2.5`, `grok-4.6`,
/// `claude-opus-5`) and carries speed/effort/thinking as separate params.
/// Older catalogs, persisted sessions, and usage labels use composite strings
/// (`cursor-grok-4.6-high-fast`, `claude-opus-5-thinking-high`,
/// `composer-2.5-fast`) that the backend rejects with
/// `ERROR_BAD_MODEL_NAME: Unknown model ID` (issue #1226).
///
/// `fast_override` is the user's `/fast` choice. `None` keeps the model's own
/// default: an explicit `-fast` suffix wins, and Composer defaults to Fast,
/// matching Cursor's API (`composer-2.5` with no params runs the Fast variant).
pub(crate) fn resolve_model_id(model: &str, fast_override: Option<bool>) -> ResolvedModel {
    resolve_model_id_with_catalog(model, fast_override, &[])
}

/// Split a catalog-style id into (base, has_fast_suffix, has_effort_suffix).
fn split_model_suffixes(model: &str) -> (&str, bool, bool) {
    let mut name = model;
    let mut fast = false;
    let mut effort = false;
    const SUFFIXES: &[&str] = &[
        "-fast",
        "-xhigh",
        "-high",
        "-medium",
        "-low",
        "-minimal",
        "-max",
        "-thinking",
    ];
    loop {
        let mut stripped_any = false;
        for suffix in SUFFIXES {
            if let Some(stripped) = name.strip_suffix(suffix)
                && !stripped.is_empty()
            {
                if *suffix == "-fast" {
                    fast = true;
                } else {
                    effort = true;
                }
                name = stripped;
                stripped_any = true;
                break;
            }
        }
        if !stripped_any {
            break;
        }
    }
    (name, fast, effort)
}

/// Models whose bare base id Cursor rejects, mapped to the catalog entry
/// Cursor itself labels with the plain display name. Used only when the live
/// catalog is unavailable. Verified against AgentService on 2026-09-29:
/// `grok-4.6` -> `ERROR_BAD_MODEL_NAME`, `cursor-grok-4.6-high` ("Grok 4.6")
/// is accepted.
const OFFLINE_CATALOG_ALIASES: &[(&str, &str)] = &[("grok-4.6", "cursor-grok-4.6-high")];

/// Resolve a jcode model id against Cursor's live `GetUsableModels` catalog.
///
/// Cursor's AgentService accepts the exact catalog ids it advertises
/// (`cursor-grok-4.6-high`, `claude-opus-5-5-medium`, `grok-4.7-high-fast`)
/// but only *some* bare base ids (`grok-4.7`, `composer-2.5` work, while
/// `grok-4.6`, `claude-opus-5-5` are rejected with `ERROR_BAD_MODEL_NAME`).
/// So an id that is in the catalog is sent verbatim, and a base id is mapped
/// onto the catalog variant that matches it. Only when there is no catalog
/// entry at all do we fall back to stripping suffixes.
pub(crate) fn resolve_model_id_with_catalog(
    model: &str,
    fast_override: Option<bool>,
    catalog: &[String],
) -> ResolvedModel {
    let mut name = model.trim();
    name = name.strip_prefix("cursor:").unwrap_or(name);
    let in_catalog = |id: &str| catalog.iter().any(|entry| entry == id);

    // 1. Exact catalog id: send verbatim, honoring /fast by switching to the
    //    sibling `-fast` variant when one exists.
    if in_catalog(name) {
        let (_, suffix_fast, _) = split_model_suffixes(name);
        let mut id = name.to_string();
        let mut fast = suffix_fast;
        match fast_override {
            Some(true) if !suffix_fast && in_catalog(&format!("{name}-fast")) => {
                id = format!("{name}-fast");
                fast = true;
            }
            Some(false) if suffix_fast => {
                let slow = name.strip_suffix("-fast").unwrap_or(name);
                if in_catalog(slow) {
                    id = slow.to_string();
                    fast = false;
                }
            }
            _ => {}
        }
        if name.starts_with("composer-") && fast_override.is_none() {
            fast = true;
        }
        return ResolvedModel {
            id,
            fast: fast_override.unwrap_or(fast),
        };
    }

    // 2. Base or legacy composite id: map onto a catalog variant with the same
    //    base. Prefer an entry without an effort suffix, then `-high` (what
    //    Cursor labels as the plain model name), then anything else.
    let stripped_prefix = name.strip_prefix("cursor-").unwrap_or(name);
    let (base, suffix_fast, _) = split_model_suffixes(stripped_prefix);
    let want_fast = fast_override.unwrap_or(suffix_fast);
    if !catalog.is_empty() {
        let mut best: Option<(u8, &String)> = None;
        for entry in catalog {
            let entry_unprefixed = entry.strip_prefix("cursor-").unwrap_or(entry);
            let (entry_base, entry_fast, entry_effort) = split_model_suffixes(entry_unprefixed);
            if entry_base != base {
                continue;
            }
            let effort_rank = if !entry_effort {
                0
            } else if entry_unprefixed.contains("-high") && !entry_unprefixed.contains("-xhigh") {
                1
            } else {
                2
            };
            let rank = effort_rank * 2 + u8::from(entry_fast != want_fast);
            if best.is_none_or(|(best_rank, _)| rank < best_rank) {
                best = Some((rank, entry));
            }
        }
        if let Some((_, entry)) = best
            && entry != base
        {
            let (_, entry_fast, _) = split_model_suffixes(entry);
            return ResolvedModel {
                id: entry.clone(),
                fast: fast_override.unwrap_or(entry_fast),
            };
        }
    }

    // 3. No catalog match: known offline aliases, then the base id.
    if let Some((_, alias)) = OFFLINE_CATALOG_ALIASES
        .iter()
        .find(|(bare, _)| *bare == base)
    {
        return ResolvedModel {
            id: if want_fast {
                format!("{alias}-fast")
            } else {
                (*alias).to_string()
            },
            fast: want_fast,
        };
    }
    let name = base;
    let default_fast = suffix_fast || name.starts_with("composer-");
    ResolvedModel {
        id: name.to_string(),
        fast: fast_override.unwrap_or(default_fast),
    }
}

/// Build the request frames for a single-shot prompt turn.
///
/// Returns the initial Connect frame for the streamed `RunInput`.
///
/// The current connect-es client sends only `AgentRunRequest` up front. The
/// server requests environment context and other execution messages on the
/// same bidirectional stream later. Sending the old captured context and marker
/// frames proactively is tolerated for plain chat but causes current Cursor
/// tool turns to remain in an unacknowledged state.
pub(super) fn build_run_frames(
    prompt: &str,
    model: &ResolvedModel,
    _cwd: &str,
    tools: &[jcode_message_types::ToolDefinition],
    request_id: &str,
) -> Vec<Vec<u8>> {
    let fast = model.fast;
    let model = model.id.as_str();
    let conv = Uuid::new_v4().to_string();
    let msg = Uuid::new_v4().to_string();

    // frame 0: field 1 = RunRequest
    // messages: f2 { f1 { f1 { f1:prompt, f2:msg_id, f3:'', f4:1 } } }
    let mut inner = field_str(1, prompt);
    inner.extend(field_str(2, &msg));
    inner.extend(field_str(3, ""));
    inner.extend(field_varint(4, 1));
    let messages = field_ld(2, &field_ld(1, &field_ld(1, &inner)));

    let mut req = field_str(1, "");
    req.extend(messages);
    if !tools.is_empty() {
        if let Ok(mcp_tools_bytes) = crate::wire::encode_mcp_tools(tools) {
            req.extend(field_ld(4, &mcp_tools_bytes));
        }
    } else {
        req.extend(field_str(4, ""));
    }
    req.extend(field_str(5, &conv));
    // AgentRunRequest.f9 is a model descriptor. Omitting the `fast` metadata can
    // leave AgentService at HTTP 200 with only heartbeats instead of starting
    // the turn.
    let selected_model = encode_model_meta(model, fast);
    // ModelDetails (f3) carries the canonical/display model identity used by the
    // current AgentService model resolver. The server accepts the request without
    // it, but may leave the stream pending while resolving the model.
    let mut model_details = field_str(1, model);
    model_details.extend(field_str(3, model));
    model_details.extend(field_str(4, model));
    req.extend(field_ld(3, &model_details));
    req.extend(field_ld(9, &selected_model));
    req.extend(field_varint(12, 0));
    // The catalog contains the default entry followed by the selected model.
    // Both entries use the same `{name, fast}` metadata shape as cursor-agent.
    req.extend(field_ld(14, &encode_model_meta("default", false)));
    req.extend(field_ld(14, &encode_model_meta(model, fast)));
    req.extend(field_str(16, &conv));
    req.extend(field_str(25, request_id));
    let frame0 = connect_frame(&field_ld(1, &req));

    vec![frame0]
}

/// A single `f7:''` heartbeat frame.
pub(super) fn heartbeat_frame() -> Vec<u8> {
    connect_frame(&field_ld(7, &[]))
}

const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(5);

pub(super) async fn send_frames(
    mut send_stream: h2::SendStream<Bytes>,
    frames: Vec<Vec<u8>>,
    mut outbound_rx: tokio::sync::mpsc::Receiver<Vec<u8>>,
    mut stop_rx: tokio::sync::oneshot::Receiver<()>,
) {
    for (idx, frame) in frames.into_iter().enumerate() {
        if send_stream.send_data(Bytes::from(frame), false).is_err() {
            return;
        }
        // Drain any pending outbound frames between initial pace delays
        while let Ok(outbound_frame) = outbound_rx.try_recv() {
            if send_stream
                .send_data(Bytes::from(outbound_frame), false)
                .is_err()
            {
                return;
            }
        }
        let pace = match idx {
            0 => Duration::from_millis(1500),
            1 => Duration::from_millis(800),
            _ => Duration::from_millis(400),
        };
        tokio::select! {
            _ = tokio::time::sleep(pace) => {}
            Some(outbound_frame) = outbound_rx.recv() => {
                if send_stream.send_data(Bytes::from(outbound_frame), false).is_err() {
                    return;
                }
            }
        }
    }
    let mut ticker = interval_at(Instant::now() + HEARTBEAT_INTERVAL, HEARTBEAT_INTERVAL);
    loop {
        tokio::select! {
            _ = &mut stop_rx => break,
            Some(frame) = outbound_rx.recv() => {
                if send_stream.send_data(Bytes::from(frame), false).is_err() {
                    return;
                }
            }
            _ = ticker.tick() => {
                if send_stream.send_data(Bytes::from(heartbeat_frame()), false).is_err() {
                    return;
                }
            }
        }
    }
    if let Err(err) = send_stream.send_data(Bytes::new(), true) {
        super::endpoint::stream_debug(format_args!("could not close request stream: {err}"));
    }
}
