// Purpose: Manage session page records, focus, linked refresh, snapshots and explicit artifact imports.
// Invariants: Validate page identifiers and PDF budgets before writes and preserve linked sources and focus revisions.
// Outbound module/file tree:
// crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-base/src/artifacts/migration.rs
// ├── crates/jcode-base/src/artifacts/mod.rs
// ├── crates/jcode-base/src/artifacts/schema.rs
// ├── crates/jcode-base/src/side_panel/document.rs
// ├── crates/jcode-base/src/side_panel/status.rs
// ├── crates/jcode-base/src/side_panel_tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-side-panel-types/src/lib.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-app-core/src/protocol_tests/core_events.rs
// ├── crates/jcode-app-core/src/server/client_state/history.rs
// ├── crates/jcode-app-core/src/server/client_state/live_history.rs
// ├── crates/jcode-app-core/src/server/client_state_tests/history_snapshot.rs
// ├── crates/jcode-app-core/src/server/client_writer.rs
// ├── crates/jcode-app-core/src/tool/goal.rs
// ├── crates/jcode-app-core/src/tool/goal_tests.rs
// ├── crates/jcode-app-core/src/tool/panel.rs
// ├── crates/jcode-app-core/src/tool/panel_tests.rs
// ├── crates/jcode-app-core/src/tool/side_panel.rs
// ├── crates/jcode-app-core/src/tool/side_panel_tests.rs
// ├── crates/jcode-base/src/artifacts/migration_tests.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-base/src/generated_image.rs
// ├── crates/jcode-base/src/goal.rs
// ├── crates/jcode-base/src/goal_tests.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/side_panel_tests.rs
// ├── crates/jcode-tui/src/tui/app/commands/goals.rs
// ├── crates/jcode-tui/src/tui/app/commands_review/controls.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/recovery.rs
// ├── crates/jcode-tui/src/tui/app/debug/scroll_state.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench_fixture.rs
// ├── crates/jcode-tui/src/tui/app/navigation_repository_links.rs
// ├── crates/jcode-tui/src/tui/app/observe.rs
// ├── crates/jcode-tui/src/tui/app/observe/events.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests.rs
// ├── crates/jcode-tui/src/tui/app/session_fields.rs
// ├── crates/jcode-tui/src/tui/app/split_view.rs
// ├── crates/jcode-tui/src/tui/app/split_view/panel.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01/panel_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/issue_1642_panel_dismiss.rs
// ├── crates/jcode-tui/src/tui/app/tests/issue_605_clear_side_panel.rs
// ├── crates/jcode-tui/src/tui/app/tests/release_history.rs
// ├── crates/jcode-tui/src/tui/app/tests/reload_handoff.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/history_previews.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/interrupted_followups.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/post_connect_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/remote_live_status.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/remote_rewind.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/compacted_windows.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/history_panel_authority.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/recovery_directives.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/restored_session_state.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/panel_shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01/drag_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/markdown_clicks.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/panel_close.rs
// ├── crates/jcode-tui/src/tui/app/tests/ssh_remote.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01/diagram_layout.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01/panel_scroll.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/panel_image_preview.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01/command_catalog.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/side_panel_input_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card/todo_hit_testing.rs
// ├── crates/jcode-tui/src/tui/app/todos_view/panel.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_history.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime_session.rs
// ├── crates/jcode-tui/src/tui/memory_profile.rs
// ├── crates/jcode-tui/src/tui/mod_helpers_01.rs
// ├── crates/jcode-tui/src/tui/panel_state.rs
// ├── crates/jcode-tui/src/tui/ui_pinned.rs
// ├── crates/jcode-tui/src/tui/ui_pinned/cache_tests.rs
// ├── crates/jcode-tui/src/tui/ui_pinned/draw.rs
// ├── crates/jcode-tui/src/tui/ui_pinned/image_paths.rs
// ├── crates/jcode-tui/src/tui/ui_pinned/render.rs
// ├── crates/jcode-tui/src/tui/ui_pinned/render_tests.rs
// ├── crates/jcode-tui/src/tui/ui_pinned_tests.rs
// ├── crates/jcode-tui/src/tui/ui_pinned_utils.rs
// ├── src/bin/tui_bench/bench_state.rs
// ├── src/bin/tui_bench/session_import.rs
// └── src/bin/tui_bench/tui_state.rs
use anyhow::{Context, Result};
pub use jcode_side_panel_types::{
    PersistedSidePanelPage, PersistedSidePanelState, SidePanelPage, SidePanelPageFormat,
    SidePanelPageSource, SidePanelSnapshot, snapshot_is_empty,
};
use std::path::{Path, PathBuf};

mod document;
use document::*;
pub use document::{MAX_PDF_BYTES, MAX_SESSION_PDF_BYTES};

pub fn snapshot_for_session(session_id: &str) -> Result<SidePanelSnapshot> {
    let state = load_state(session_id)?;
    hydrate_snapshot(state)
}

/// Explicit snapshot import. Original files, index and side-panel identity remain intact.
/// The host must authorize access to this source session before calling.
pub fn import_artifact(
    repository: &crate::artifacts::Repository,
    principal: &crate::artifacts::LocalPrincipal,
    session_id: &str,
    page_id: &str,
    include_linked: bool,
) -> Result<crate::artifacts::Receipt> {
    crate::artifacts::schema::valid_id(session_id)?;
    validate_page_id(page_id)?;
    let state = load_state(session_id)?;
    let page = state
        .pages
        .iter()
        .find(|p| p.id == page_id)
        .ok_or_else(|| anyhow::anyhow!("panel page unavailable"))?;
    crate::artifacts::migration::panel(repository, principal, session_id, page, include_linked)
}

pub fn write_markdown_page(
    session_id: &str,
    page_id: &str,
    title: Option<&str>,
    content: &str,
    focus: bool,
) -> Result<SidePanelSnapshot> {
    write_page(session_id, page_id, title, content, focus, false)
}

pub fn append_markdown_page(
    session_id: &str,
    page_id: &str,
    title: Option<&str>,
    content: &str,
    focus: bool,
) -> Result<SidePanelSnapshot> {
    write_page(session_id, page_id, title, content, focus, true)
}

pub fn load_markdown_file(
    session_id: &str,
    page_id: &str,
    title: Option<&str>,
    source_path: &Path,
    focus: bool,
) -> Result<SidePanelSnapshot> {
    validate_markdown_source_path(source_path)?;
    load_file(session_id, page_id, title, source_path, focus)
}

/// Load a linked Markdown or PDF file without copying or modifying the source.
pub fn load_file(
    session_id: &str,
    page_id: &str,
    title: Option<&str>,
    source_path: &Path,
    focus: bool,
) -> Result<SidePanelSnapshot> {
    validate_page_id(page_id)?;
    let format = source_format(source_path)?;

    let (_, pdf_data) = read_page_content(source_path, format)?;
    let source_path =
        std::fs::canonicalize(source_path).unwrap_or_else(|_| source_path.to_path_buf());

    let mut state = load_state(session_id)?;
    let now = now_ms();
    validate_pdf_budget(
        &state,
        page_id,
        pdf_data.as_deref().map(pdf_byte_len).unwrap_or(0),
    )?;

    upsert_page_record(
        &mut state,
        page_id,
        title,
        PageRecordLocation {
            file_path: &source_path,
            source: SidePanelPageSource::LinkedFile,
            format,
        },
        now,
        focus,
    );
    save_state(session_id, &state)?;

    hydrate_snapshot(state)
}

pub fn refresh_linked_page_content(
    snapshot: &mut SidePanelSnapshot,
    page_id: Option<&str>,
) -> bool {
    let target_page_id = page_id.or(snapshot.focused_page_id.as_deref());
    let mut changed = false;

    for page in &mut snapshot.pages {
        if page.source != SidePanelPageSource::LinkedFile {
            continue;
        }
        if let Some(target_page_id) = target_page_id
            && page.id != target_page_id
            // PDF pages share a session-wide budget. A nonfocused PDF growing
            // or shrinking can change whether the focused page can be loaded.
            && page.format != SidePanelPageFormat::Pdf
        {
            continue;
        }

        let next_revision = linked_file_revision(Path::new(&page.file_path));
        if next_revision == page.updated_at_ms {
            continue;
        }

        let (content, pdf_data) = hydrated_content(Path::new(&page.file_path), page.format);
        page.content = content;
        page.pdf_data = pdf_data;
        page.updated_at_ms = next_revision;
        changed = true;
    }

    if changed {
        let mut budget = MAX_SESSION_PDF_BYTES;
        for page in &mut snapshot.pages {
            // Reconsider all PDFs when budget changes, including a previously
            // downgraded page whose own file revision has not changed.
            if page.source == SidePanelPageSource::LinkedFile
                && page.format == SidePanelPageFormat::Pdf
            {
                (page.content, page.pdf_data) =
                    hydrated_content(Path::new(&page.file_path), page.format);
                page.updated_at_ms = linked_file_revision(Path::new(&page.file_path));
            }
            enforce_pdf_budget(&mut page.content, &mut page.pdf_data, &mut budget);
        }
    }
    changed
}

pub fn focus_page(session_id: &str, page_id: &str) -> Result<SidePanelSnapshot> {
    validate_page_id(page_id)?;
    let mut state = load_state(session_id)?;
    if state.pages.iter().any(|page| page.id == page_id) {
        state.focused_page_id = Some(page_id.to_string());
        state.focus_revision = next_focus_revision(state.focus_revision);
        save_state(session_id, &state)?;
        hydrate_snapshot(state)
    } else {
        anyhow::bail!("Side panel page not found: {}", page_id);
    }
}

pub fn delete_page(session_id: &str, page_id: &str) -> Result<SidePanelSnapshot> {
    validate_page_id(page_id)?;
    let mut state = load_state(session_id)?;
    let before = state.pages.len();
    state.pages.retain(|page| page.id != page_id);
    if state.pages.len() == before {
        anyhow::bail!("Side panel page not found: {}", page_id);
    }

    let page_path = session_dir(session_id)?.join(format!("{}.md", page_id));
    let _ = std::fs::remove_file(page_path);

    if state.focused_page_id.as_deref() == Some(page_id) {
        state.focused_page_id = state
            .pages
            .iter()
            .max_by_key(|page| page.updated_at_ms)
            .map(|page| page.id.clone());
    }

    save_state(session_id, &state)?;
    hydrate_snapshot(state)
}

mod status;
pub use status::status_output;

fn write_page(
    session_id: &str,
    page_id: &str,
    title: Option<&str>,
    content: &str,
    focus: bool,
    append: bool,
) -> Result<SidePanelSnapshot> {
    validate_page_id(page_id)?;
    let dir = session_dir(session_id)?;
    crate::storage::ensure_dir(&dir)?;

    let page_path = dir.join(format!("{}.md", page_id));
    let mut state = load_state(session_id)?;
    let now = now_ms();
    if append
        && state
            .pages
            .iter()
            .any(|page| page.id == page_id && page.format == SidePanelPageFormat::Pdf)
    {
        anyhow::bail!("cannot append Markdown to a PDF panel; use write to replace it");
    }

    let combined_content = if append && page_path.exists() {
        let mut existing = std::fs::read_to_string(&page_path)
            .with_context(|| format!("failed to read {}", page_path.display()))?;
        if !existing.is_empty() && !existing.ends_with('\n') {
            existing.push('\n');
        }
        existing.push_str(content);
        existing
    } else {
        content.to_string()
    };

    std::fs::write(&page_path, &combined_content)
        .with_context(|| format!("failed to write {}", page_path.display()))?;

    upsert_page_record(
        &mut state,
        page_id,
        title,
        PageRecordLocation {
            file_path: &page_path,
            source: SidePanelPageSource::Managed,
            format: SidePanelPageFormat::Markdown,
        },
        now,
        focus,
    );

    save_state(session_id, &state)?;
    hydrate_snapshot(state)
}

/// Where a side panel page's content lives and how it is rendered.
struct PageRecordLocation<'a> {
    file_path: &'a Path,
    source: SidePanelPageSource,
    format: SidePanelPageFormat,
}

fn upsert_page_record(
    state: &mut PersistedSidePanelState,
    page_id: &str,
    title: Option<&str>,
    location: PageRecordLocation<'_>,
    updated_at_ms: u64,
    focus: bool,
) {
    let PageRecordLocation {
        file_path,
        source,
        format,
    } = location;
    let file_path = file_path.display().to_string();
    if let Some(existing) = state.pages.iter_mut().find(|page| page.id == page_id) {
        existing.title = title
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .unwrap_or(existing.title.as_str())
            .to_string();
        existing.file_path = file_path;
        existing.format = format;
        existing.source = source;
        existing.updated_at_ms = updated_at_ms;
    } else {
        state.pages.push(PersistedSidePanelPage {
            id: page_id.to_string(),
            title: title
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .unwrap_or(page_id)
                .to_string(),
            file_path,
            format,
            source,
            updated_at_ms,
        });
    }

    state.pages.sort_by(|a, b| {
        b.updated_at_ms
            .cmp(&a.updated_at_ms)
            .then_with(|| a.id.cmp(&b.id))
    });

    if focus {
        state.focus_revision = next_focus_revision(state.focus_revision);
    }
    if focus {
        state.focused_page_id = Some(page_id.to_string());
    }
}

fn hydrate_snapshot(state: PersistedSidePanelState) -> Result<SidePanelSnapshot> {
    let mut pdf_budget = MAX_SESSION_PDF_BYTES;
    let pages = state
        .pages
        .into_iter()
        .map(|page| {
            let (mut content, mut pdf_data) = if page.source == SidePanelPageSource::Ephemeral {
                (String::new(), None)
            } else {
                hydrated_content(Path::new(&page.file_path), page.format)
            };
            enforce_pdf_budget(&mut content, &mut pdf_data, &mut pdf_budget);
            let updated_at_ms = match page.source {
                SidePanelPageSource::Managed => page.updated_at_ms,
                SidePanelPageSource::LinkedFile => linked_file_revision(Path::new(&page.file_path)),
                SidePanelPageSource::Ephemeral => page.updated_at_ms,
            };
            SidePanelPage {
                id: page.id,
                title: page.title,
                file_path: page.file_path,
                format: page.format,
                source: page.source,
                content: if page.source == SidePanelPageSource::Ephemeral {
                    String::new()
                } else {
                    content
                },
                pdf_data,
                updated_at_ms,
            }
        })
        .collect();

    Ok(SidePanelSnapshot {
        focus_revision: state.focus_revision,
        focused_page_id: state.focused_page_id,
        pages,
    })
}

fn load_state(session_id: &str) -> Result<PersistedSidePanelState> {
    let path = state_file(session_id)?;
    if !path.exists() {
        return Ok(PersistedSidePanelState::default());
    }
    crate::storage::read_json(&path)
}

fn save_state(session_id: &str, state: &PersistedSidePanelState) -> Result<()> {
    let path = state_file(session_id)?;
    crate::storage::write_json_fast(&path, state)
}

fn session_dir(session_id: &str) -> Result<PathBuf> {
    let base = crate::storage::jcode_dir()?.join("side_panel");
    Ok(base.join(session_id))
}

fn state_file(session_id: &str) -> Result<PathBuf> {
    Ok(session_dir(session_id)?.join("index.json"))
}

#[cfg(test)]
#[path = "side_panel_tests.rs"]
mod side_panel_tests;
