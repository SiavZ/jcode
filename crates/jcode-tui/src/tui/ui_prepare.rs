// Purpose: Prepare the wrapped chat frame for one width, from cache when nothing relevant changed.
// Invariants: Every input that changes the layout is part of the cache key. A cache hit and a rebuild give the same frame.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_prepare.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-tui-mermaid/src/deferred.rs
// ├── crates/jcode-tui-mermaid/src/render_profile.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui-tool-display/src/lib.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui/full_prep_cache.rs
// ├── crates/jcode-tui/src/tui/ui/idle_caches.rs
// ├── crates/jcode-tui/src/tui/ui_frame_metrics/perf_stats.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image/payloads.rs
// ├── crates/jcode-tui/src/tui/ui_input_status_rendering.rs
// ├── crates/jcode-tui/src/tui/ui_memory_estimates.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/active_tools.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/assistant_aux.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/aux_memo.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/body_builder.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/body_cached.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/body_incremental.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/body_prepended.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/copy_targets.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/frame_compose.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/header_cache.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/history_preview.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/live_rows.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/mermaid_pending.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/preview_fallback.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/prompt_lines.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/streaming.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/tests.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/viewport_preview_tests.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/wrapping.rs
// ├── crates/jcode-tui/src/tui/ui_prepare_logical_lines.rs
// ├── crates/jcode-tui/src/tui/ui_prepare_message_rendering.rs
// ├── crates/jcode-tui/src/tui/ui_todo_changes.rs
// ├── external: ratatui [runtime]
// └── external: std [runtime]
#[path = "ui_prepare/active_tools.rs"]
mod active_tools;
pub(super) use active_tools::active_batch_progress_hash;
use active_tools::{active_batch_progress, active_codemode, prepare_active_batch_progress};
#[path = "ui_prepare_logical_lines.rs"]
mod logical_lines;
use logical_lines::{map_display_lines_to_logical_lines, semantic_swarm_line_text};

#[path = "ui_prepare/assistant_aux.rs"]
mod assistant_aux;
#[path = "ui_prepare/live_rows.rs"]
mod live_rows;
use assistant_aux::*;
#[path = "ui_prepare_message_rendering.rs"]
mod message_rendering;
use message_rendering::render_message_into;

use super::*;
use crate::tui::ui::{self, WrappedLineMap};

#[path = "ui_prepare/aux_memo.rs"]
mod aux_memo;
#[path = "ui_prepare/body_builder.rs"]
mod body_builder;
#[path = "ui_prepare/body_cached.rs"]
mod body_cached;
#[path = "ui_prepare/body_incremental.rs"]
mod body_incremental;
#[path = "ui_prepare/body_prepended.rs"]
mod body_prepended;
#[path = "ui_prepare/frame_compose.rs"]
mod frame_compose;
#[path = "ui_prepare/header_cache.rs"]
mod header_cache;
#[cfg(test)]
#[path = "ui_prepare/history_preview.rs"]
mod history_preview;
#[path = "ui_prepare/mermaid_pending.rs"]
mod mermaid_pending;
#[path = "ui_prepare/prompt_lines.rs"]
mod prompt_lines;
#[path = "ui_prepare/streaming.rs"]
mod streaming;
#[path = "ui_prepare/wrapping.rs"]
mod wrapping;
#[cfg(test)]
use aux_memo::AssistantAuxCacheState;
pub(super) use aux_memo::debug_assistant_aux_memory_profile;
use aux_memo::{ASSISTANT_AUX_CACHE_LIMIT, AssistantAuxData, AssistantAuxKey, assistant_aux_cache};
pub(super) use body_builder::prepare_body;
use body_builder::{BodyAcc, BodyRenderCtx};
#[cfg(test)]
pub(super) use body_cached::build_body_from_base;
use body_cached::prepare_body_cached;
pub(super) use body_incremental::{
    matching_prefix_len, matching_suffix_len, prepare_body_incremental, suffix_reuse_compatible,
    truncate_prepared_to_boundary,
};
pub(super) use body_prepended::prepare_body_prepended;
use frame_compose::prepare_messages_inner;
pub(crate) use header_cache::invalidate_header_prep_cache;
use header_cache::prepare_header_cached;
#[cfg(test)]
use header_cache::{HEADER_PREP_CACHE_TTL, HeaderPrepCacheState, header_prep_cache};
#[cfg(test)]
use history_preview::prepare_history_preview_bounded;
#[cfg(test)]
pub(crate) use history_preview::{prepare_history_preview, prepare_history_preview_for_viewport};
use mermaid_pending::{
    first_mermaid_pending_message, merge_mermaid_pending, stamp_mermaid_pending,
};
use prompt_lines::push_user_prompt_lines;
#[cfg(test)]
use streaming::append_wrapped_tail;
use streaming::{STREAMING_HEAD_WRAP, prepare_streaming_cached};
use wrapping::{wrap_lines, wrap_lines_with_map};

fn content_prefers_display_as_logical_lines(content: &str) -> bool {
    content.lines().any(|line| {
        let trimmed = line.trim();
        trimmed.starts_with('|') && trimmed.matches('|').count() >= 2
    })
}

fn default_message_alignment(role: &str, centered: bool) -> ratatui::layout::Alignment {
    if centered
        && !matches!(
            role,
            "tool" | "system" | "swarm" | "background_task" | "overnight" | "todos"
        )
    {
        ratatui::layout::Alignment::Center
    } else {
        ratatui::layout::Alignment::Left
    }
}

fn is_error_copy_content(content: &str) -> bool {
    let trimmed = content.trim_start();
    trimmed.starts_with("Error:") || trimmed.starts_with("error:") || trimmed.starts_with("Failed:")
}

#[path = "ui_prepare/copy_targets.rs"]
mod copy_targets;
pub(super) use copy_targets::{
    assistant_message_copy_targets, compute_image_regions, error_copy_target, offset_copy_target,
    tool_message_copy_target,
};

/// Build the inline "what changed" delta lines for a `todo` tool message, if it
/// is a successful write. `messages` is the full transcript and `abs_idx` is the
/// absolute index of the todo message, so the previous todo list can be found.
fn todo_change_lines(
    messages: &[DisplayMessage],
    abs_idx: usize,
    msg: &DisplayMessage,
    width: u16,
) -> Vec<Line<'static>> {
    let Some(tc) = msg.tool_data.as_ref() else {
        return Vec::new();
    };
    if tools_ui::canonical_tool_name(&tc.name) != "todo" {
        return Vec::new();
    }
    let Some(next) = super::todo_changes::todos_from_tool_input(tc) else {
        return Vec::new();
    };
    let prev = super::todo_changes::previous_todos(messages, abs_idx);
    super::todo_changes::render_todo_change_lines(prev.as_deref(), &next, width)
}

fn empty_prepared_messages() -> PreparedMessages {
    PreparedMessages {
        wrapped_lines: Vec::new(),
        wrapped_plain_lines: Arc::new(Vec::new()),
        wrapped_copy_offsets: Arc::new(Vec::new()),
        raw_plain_lines: Arc::new(Vec::new()),
        wrapped_line_map: Arc::new(Vec::new()),
        wrapped_user_indices: Vec::new(),
        wrapped_user_prompt_starts: Vec::new(),
        wrapped_user_prompt_ends: Vec::new(),
        user_prompt_texts: Vec::new(),
        image_regions: Vec::new(),
        edit_tool_ranges: Vec::new(),
        copy_targets: Vec::new(),
        message_boundaries: Vec::new(),
        mermaid_pending_epoch: None,
    }
}

fn swarm_members_signature(members: &[crate::protocol::SwarmMemberStatus]) -> u64 {
    // Chat only renders a stable one-line identity/status summary. Excluding
    // elapsed time, age, output tails, todos and tool progress
    // prevents high-frequency live swarm updates from invalidating the entire
    // transcript preparation cache.
    let mut ordered: Vec<_> = members.iter().collect();
    ordered.sort_by(|a, b| a.session_id.cmp(&b.session_id));
    let mut hasher = DefaultHasher::new();
    for member in ordered {
        member.session_id.hash(&mut hasher);
        member.friendly_name.hash(&mut hasher);
        member.status.hash(&mut hasher);
        member.task_label.hash(&mut hasher);
        member.runtime.wait_reason.is_some().hash(&mut hasher);
        member.runtime.model.hash(&mut hasher);
        member.runtime.provider.hash(&mut hasher);
        member.runtime.auth_method.hash(&mut hasher);
    }
    hasher.finish()
}

fn spawned_member_for_tool<'a>(
    msg: &DisplayMessage,
    members: &'a [crate::protocol::SwarmMemberStatus],
) -> Option<&'a crate::protocol::SwarmMemberStatus> {
    let tool = msg.tool_data.as_ref()?;
    if tools_ui::canonical_tool_name(&tool.name) != "swarm" {
        return None;
    }

    // Live remote tool output is decorated as `[swarm] Spawned new agent: …`.
    // The completed ToolCall can also lose its parsed input across a reload or
    // event race, so the server-issued session ID is the authoritative signal.
    let session_id = msg
        .content
        .lines()
        .find_map(|line| line.split_once("Spawned new agent: ").map(|(_, id)| id))
        .map(str::trim);
    if let Some(member) = session_id.and_then(|session_id| {
        members
            .iter()
            .find(|member| member.session_id == session_id)
    }) {
        return Some(member);
    }

    // The server may publish the member snapshot before or after the tool result,
    // and older/reformatted tool results may not retain the exact session-id line.
    // The spawn label is copied into `task_label`, so use a unique label match as
    // a safe fallback. Requiring uniqueness prevents an old spawn row from
    // adopting a newer worker when labels are reused.
    if tool.input.get("action").and_then(|value| value.as_str()) != Some("spawn") {
        return None;
    }
    let label = tool.input.get("label").and_then(|value| value.as_str())?;
    let mut matching = members
        .iter()
        .filter(|member| member.task_label.as_deref() == Some(label));
    let member = matching.next()?;
    matching.next().is_none().then_some(member)
}

pub(super) fn prepare_messages(
    app: &dyn TuiState,
    width: u16,
    height: u16,
) -> Arc<PreparedChatFrame> {
    // A cached prepared frame intentionally owns only image ids. Recover any
    // staged source evicted by the byte budget or a visibility toggle before an
    // exact frame-cache hit can bypass the normal anchored-image resolver.
    let restage_start = Instant::now();
    super::inline_image_ui::restage_requested_payloads(app);
    super::frame_metrics::note_prep_restage(restage_start.elapsed());
    if prep_cache_bypassed() {
        return Arc::new(prepare_messages_inner(app, width, height));
    }

    let key = FullPrepCacheKey {
        compact_thinking: crate::config::config().display.compact_thinking,
        width,
        height,
        diff_mode: app.diff_mode(),
        // Pinning changes which tool messages participate in the transcript.
        // The live todo payload also owns the trailing blocker explanations.
        messages_version: app
            .display_messages_version()
            .wrapping_mul(2)
            .wrapping_add(u64::from(crate::config::config().display.pin_todos))
            .wrapping_mul(31)
            .wrapping_add(super::hash_text_for_cache(
                app.pinned_todos_payload().unwrap_or(""),
            )),
        diagram_mode: app.diagram_mode(),
        centered: app.centered_mode(),
        mermaid_aspect_bucket: crate::tui::mermaid::current_preferred_aspect_ratio_bucket(),
        is_processing: app.is_processing(),
        streaming_text_len: app.streaming_text().len(),
        streaming_text_hash: app.streaming_text_hash(),
        batch_progress_hash: active_batch_progress_hash(app),
        // An unpinned transcript must not reuse a previously prepared frame
        // containing anchored images. With no images, both modes are visually
        // identical and `(0, 0)` reuse is safe.
        inline_images_signature: if app.pin_images() {
            app.side_pane_images_signature()
        } else {
            (0, 0)
        },
        inline_images_visible: app.inline_images_visible(),
        expanded_images_version: app.expanded_images_version(),
        swarm_members_signature: swarm_members_signature(&app.swarm_members_for_transcript()),
        latex_rendering: crate::config::config().display.latex_rendering,
        show_link_urls: crate::config::config().display.show_link_urls,
        last_response_age_label: super::input_ui::last_response_age_for_footer(app),
    };

    super::frame_metrics::note_full_prep_request();
    let cache_lookup_start = Instant::now();

    {
        let cache = match full_prep_cache().lock() {
            Ok(c) => c,
            Err(poisoned) => {
                let mut c = poisoned.into_inner();
                c.entries.clear();
                c
            }
        };
        let mut cache = cache;
        if let Some((prepared, kind, prepared_bytes)) = cache.get_exact_with_kind(&key) {
            // A completed deferred mermaid render does not bump
            // `messages_version`/`streaming_text_hash`, so an exact hit can
            // still bake in a stale "rendering..." placeholder. Fall through
            // to a rebuild, which re-renders the pending tail.
            let stale = prepared
                .mermaid_pending_epoch()
                .is_some_and(|stamp| crate::tui::mermaid::deferred_render_epoch() != stamp);
            if !stale {
                super::frame_metrics::note_full_prep_cache_lookup(cache_lookup_start.elapsed());
                super::frame_metrics::note_full_prep_cache_hit(
                    kind,
                    prepared.as_ref(),
                    prepared_bytes,
                );
                return prepared;
            }
        }
    }

    super::frame_metrics::note_full_prep_cache_lookup(cache_lookup_start.elapsed());
    super::frame_metrics::note_full_prep_cache_miss();

    let build_start = Instant::now();
    let prepared = Arc::new(prepare_messages_inner(app, width, height));
    let build_elapsed = build_start.elapsed();
    let prepared_bytes = super::estimate_prepared_chat_frame_bytes(&prepared);
    super::frame_metrics::note_full_prep_built(prepared.as_ref(), prepared_bytes, build_elapsed);

    {
        if let Ok(mut cache) = full_prep_cache().lock() {
            cache.insert_with_bytes(key, prepared.clone(), prepared_bytes);
        }
    }

    prepared
}

#[cfg(test)]
#[path = "ui_prepare/preview_fallback.rs"]
mod preview_fallback;

#[cfg(test)]
#[path = "ui_prepare/viewport_preview_tests.rs"]
mod viewport_preview_tests;

#[cfg(test)]
#[path = "ui_prepare/tests.rs"]
mod tests;

#[cfg(test)]
thread_local! {
    // Thread-local so a probe that opts into the caches does not make tests
    // running in parallel share (and clobber) its cache entries and metrics.
    static ENABLE_PREP_CACHE_IN_TESTS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Tests bypass the prep caches by default for determinism. Perf probes opt in
/// so they measure the production cached path.
#[cfg(test)]
pub(crate) fn set_prep_cache_enabled_for_tests(enabled: bool) {
    ENABLE_PREP_CACHE_IN_TESTS.with(|flag| flag.set(enabled));
}

#[inline]
fn prep_cache_bypassed() -> bool {
    #[cfg(test)]
    {
        !ENABLE_PREP_CACHE_IN_TESTS.with(|flag| flag.get())
    }
    #[cfg(not(test))]
    {
        false
    }
}
