// Purpose: Build the synthetic chat, side panel and diff content for a run.
// Invariants: Temporary files are removed when the state is dropped.
// Outbound module/file tree:
// src/bin/tui_bench/bench_state.rs
// ├── crates/jcode-app-core/src/replay.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/prompt.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── src/bin/tui_bench.rs
// ├── src/bin/tui_bench/bench_args.rs
// ├── src/bin/tui_bench/session_import.rs
// └── src/bin/tui_bench/side_panel.rs
use super::bench_args::{BenchMode, SidePanelSource};
use super::make_text;
use super::session_import::{
    reconstruct_side_panel_snapshot_from_session, session_to_display_messages,
};
use super::tui_bench_side_panel::{
    make_bench_file, make_bench_side_panel, make_side_panel_refresh_content,
};
use anyhow::{Context, Result};
use jcode::message::ToolCall;
use jcode::prompt::ContextInfo;
use jcode::side_panel::{SidePanelPageSource, SidePanelSnapshot};
use jcode::tui::info_widget::InfoWidgetData;
use jcode::tui::{DisplayMessage, ProcessingStatus};
use serde_json::json;
use std::fs;
use std::path::PathBuf;
use std::time::Instant;

pub(super) struct BenchState {
    pub(super) messages: Vec<DisplayMessage>,
    pub(super) messages_version: u64,
    pub(super) streaming_text: String,
    pub(super) input: String,
    pub(super) cursor_pos: usize,
    pub(super) queued_messages: Vec<String>,
    pub(super) scroll_offset: usize,
    pub(super) is_processing: bool,
    pub(super) status: ProcessingStatus,
    pub(super) diff_mode: jcode::config::DiffDisplayMode,
    pub(super) queue_mode: bool,
    pub(super) context_info: ContextInfo,
    pub(super) info_widget: InfoWidgetData,
    pub(super) provider_name: String,
    pub(super) provider_model: String,
    pub(super) started_at: Instant,
    pub(super) diff_pane_scroll: usize,
    pub(super) diff_pane_scroll_x: i32,
    pub(super) diff_pane_focus: bool,
    pub(super) side_panel: SidePanelSnapshot,
    pub(super) bench_file_paths: Vec<PathBuf>,
    pub(super) linked_refresh_path: Option<PathBuf>,
    pub(super) linked_refresh_generation: usize,
    pub(super) session_source: Option<String>,
    pub(super) copy_selection_range: Option<jcode::tui::CopySelectionRange>,
    pub(super) copy_selection_mode: bool,
}

impl BenchState {
    pub(super) fn new(
        turns: usize,
        user_len: usize,
        assistant_len: usize,
        mode: BenchMode,
        side_panel_source: SidePanelSource,
        side_panel_mermaids: usize,
    ) -> Result<Self> {
        let mut messages = Vec::with_capacity(turns * 2);
        let mut bench_file_paths = Vec::new();
        let side_panel = if matches!(mode, BenchMode::SidePanel | BenchMode::MermaidUi) {
            make_bench_side_panel(
                assistant_len.max(240),
                side_panel_source,
                side_panel_mermaids,
                &mut bench_file_paths,
            )?
        } else {
            SidePanelSnapshot::default()
        };
        for idx in 0..turns {
            let user_text = make_text(user_len);
            messages.push(DisplayMessage::user(user_text));

            let mut assistant = String::new();
            assistant.push_str("### Update\n");
            assistant.push_str(&make_text(assistant_len));
            if idx % 4 == 0 {
                assistant.push_str("\n\n```rs\nfn bench() {\n    println!(\"hello\");\n}\n```\n");
            }
            if idx % 7 == 0 {
                assistant
                    .push_str("\n\n| col | val |\n| --- | --- |\n| a   | 1   |\n| b   | 2   |\n");
            }
            messages.push(DisplayMessage::assistant(assistant));

            if matches!(mode, BenchMode::FileDiff) {
                let file_path = make_bench_file(idx, assistant_len.max(240))?;
                let file_path_str = file_path.to_string_lossy().to_string();
                bench_file_paths.push(file_path.clone());
                let tool = ToolCall {
                    id: format!("bench_edit_{idx}"),
                    name: "edit".to_string(),
                    input: json!({
                        "file_path": file_path_str,
                        "old_string": format!("target line {}", idx),
                        "new_string": format!("target line {} updated", idx),
                    }),
                    intent: None,
                    thought_signature: None,
                };
                let tool_output = format!(
                    "{line}- target line {idx}\n{line}+ target line {idx} updated",
                    line = idx + 1,
                );
                messages.push(DisplayMessage::tool(tool_output, tool));
            }
        }

        let is_processing = matches!(mode, BenchMode::Streaming);
        let status = if is_processing {
            ProcessingStatus::Streaming
        } else {
            ProcessingStatus::Idle
        };

        Ok(Self {
            messages,
            messages_version: 1,
            streaming_text: String::new(),
            input: String::new(),
            cursor_pos: 0,
            queued_messages: Vec::new(),
            scroll_offset: 0,
            is_processing,
            status,
            diff_mode: jcode::config::DiffDisplayMode::Off,
            queue_mode: true,
            context_info: ContextInfo::default(),
            info_widget: InfoWidgetData::default(),
            provider_name: "bench".to_string(),
            provider_model: "gpt-5.2-codex".to_string(),
            started_at: Instant::now(),
            diff_pane_scroll: usize::MAX,
            diff_pane_scroll_x: 0,
            diff_pane_focus: matches!(mode, BenchMode::FileDiff | BenchMode::SidePanel),
            side_panel,
            bench_file_paths,
            linked_refresh_path: matches!(mode, BenchMode::SidePanel)
                .then(|| match side_panel_source {
                    SidePanelSource::LinkedFile => Some(
                        std::env::temp_dir()
                            .join("jcode_tui_bench")
                            .join("side_panel_linked.md"),
                    ),
                    SidePanelSource::Managed => None,
                })
                .flatten(),
            linked_refresh_generation: 0,
            session_source: None,
            copy_selection_range: None,
            copy_selection_mode: matches!(mode, BenchMode::CopySelection),
        })
    }

    pub(super) fn from_session(
        id_or_path: &str,
        mode: BenchMode,
        focused_page_id: Option<&str>,
        max_messages: usize,
    ) -> Result<Self> {
        let session = jcode::replay::load_session(id_or_path)
            .with_context(|| format!("failed to load session '{}'", id_or_path))?;
        let mut side_panel =
            jcode::side_panel::snapshot_for_session(&session.id).unwrap_or_default();
        if side_panel.pages.is_empty() {
            side_panel = reconstruct_side_panel_snapshot_from_session(&session);
        }
        if matches!(mode, BenchMode::SidePanel) && side_panel.pages.is_empty() {
            anyhow::bail!(
                "session '{}' has no side-panel content in storage or recoverable tool history",
                session.id
            );
        }

        if let Some(page_id) = focused_page_id {
            if side_panel.pages.iter().any(|page| page.id == page_id) {
                side_panel.focused_page_id = Some(page_id.to_string());
            } else {
                anyhow::bail!(
                    "side-panel page '{}' not found in session '{}'",
                    page_id,
                    session.id
                );
            }
        } else if side_panel.focused_page_id.is_none() {
            side_panel.focused_page_id = side_panel.pages.first().map(|page| page.id.clone());
        }

        Ok(Self {
            messages: session_to_display_messages(&session, max_messages),
            messages_version: 1,
            streaming_text: String::new(),
            input: String::new(),
            cursor_pos: 0,
            queued_messages: Vec::new(),
            scroll_offset: 0,
            is_processing: matches!(mode, BenchMode::Streaming),
            status: if matches!(mode, BenchMode::Streaming) {
                ProcessingStatus::Streaming
            } else {
                ProcessingStatus::Idle
            },
            diff_mode: if matches!(mode, BenchMode::FileDiff) {
                jcode::config::DiffDisplayMode::File
            } else {
                jcode::config::DiffDisplayMode::Off
            },
            queue_mode: true,
            context_info: ContextInfo::default(),
            info_widget: InfoWidgetData::default(),
            provider_name: session
                .provider_key
                .clone()
                .unwrap_or_else(|| "session".to_string()),
            provider_model: session
                .model
                .clone()
                .unwrap_or_else(|| "session-replay".to_string()),
            started_at: Instant::now(),
            diff_pane_scroll: usize::MAX,
            diff_pane_scroll_x: 0,
            diff_pane_focus: matches!(mode, BenchMode::FileDiff | BenchMode::SidePanel),
            side_panel,
            bench_file_paths: Vec::new(),
            linked_refresh_path: None,
            linked_refresh_generation: 0,
            session_source: Some(session.id),
            copy_selection_range: None,
            copy_selection_mode: matches!(mode, BenchMode::CopySelection),
        })
    }

    pub(super) fn simulate_linked_refresh(&mut self) -> Result<()> {
        let Some(path) = self.linked_refresh_path.as_ref() else {
            return Ok(());
        };
        let Some(page) = self.side_panel.focused_page() else {
            return Ok(());
        };
        if page.source != SidePanelPageSource::LinkedFile {
            return Ok(());
        }

        self.linked_refresh_generation += 1;
        let content = make_side_panel_refresh_content(self.linked_refresh_generation);
        fs::write(path, &content).with_context(|| {
            format!(
                "failed to rewrite linked side-panel bench file {}",
                path.display()
            )
        })?;
        let _ = jcode::side_panel::refresh_linked_page_content(&mut self.side_panel, None);
        Ok(())
    }

    pub(super) fn prewarm_side_panel(&self, width: u16, height: u16) -> bool {
        jcode::tui::prewarm_focused_side_panel(
            &self.side_panel,
            width,
            height,
            40,
            jcode::tui::mermaid::protocol_type().is_some(),
            false,
        )
    }
}

impl Drop for BenchState {
    fn drop(&mut self) {
        for path in &self.bench_file_paths {
            let _ = fs::remove_file(path);
        }
    }
}
