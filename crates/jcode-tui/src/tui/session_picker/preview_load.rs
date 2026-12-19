// Purpose: Resolve local, remote or external resume targets and apply asynchronous transcript and search updates.
// Invariants: Avoid duplicate loads, refresh streaming sessions sooner and publish the transcript before workspace probes.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/preview_load.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-storage/src/active_pids.rs
// ├── crates/jcode-storage/src/session_lease.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/todos_view/payload.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/access.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_preview.rs
// ├── crates/jcode-tui/src/tui/session_picker/latency.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/claude_codex.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/cursor.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/external.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/native.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/opencode_db.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/pi_sessions.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_search_text.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_chrome.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_io.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_metadata.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_state.rs
// ├── crates/jcode-tui/src/tui/session_picker/progressive_preview.rs
// └── crates/jcode-tui/src/tui/session_picker/transcript_search/source.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker/preview_load.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/benchmark_io.rs
// ├── crates/jcode-tui/src/tui/session_picker/canvas.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_preview/tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/performance_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_refresh_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_render.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/ranking.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/resume_canvas.rs
// └── crates/jcode-tui/src/tui/session_picker_tests/scrolling.rs
use super::*;

impl SessionPicker {
    pub(super) fn load_preview_for_target(
        resume_target: ResumeTarget,
        external_path: Option<String>,
    ) -> Option<LoadedSessionPreview> {
        if let ResumeTarget::JcodeSession { session_id } = &resume_target {
            let cloud_host = crate::storage::read_session_lease(session_id)
                .and_then(|lease| lease.away_host)
                .filter(|host| !host.trim().is_empty());
            let (session, remote_snapshot) = if let Some(host) = cloud_host.as_deref() {
                cloud_preview::load(session_id, host)?
            } else {
                (
                    preview_result(Session::load(session_id), "local transcript")?,
                    None,
                )
            };
            let info_data = if cloud_host.is_some() {
                preview_chrome::persisted_info_from_snapshot(&session, remote_snapshot)
            } else {
                preview_chrome::persisted_info(&session)
            };
            let (messages, hidden_prompts) = build_messages_preview_with_offset(&session);
            return Some(LoadedSessionPreview {
                messages,
                search: None,
                extras: PreviewExtras {
                    hidden_prompts,
                    todos_payload: crate::tui::app::pinned_todos_payload_for_session(session_id),
                    info_data: Some(info_data),
                    loaded_at: None,
                },
            });
        }
        Self::load_external_preview_for_target(resume_target, external_path).map(|preview| {
            LoadedSessionPreview {
                messages: preview.messages,
                search: Some(preview.search),
                extras: PreviewExtras::default(),
            }
        })
    }

    fn load_external_preview_for_target(
        resume_target: ResumeTarget,
        external_path: Option<String>,
    ) -> Option<loading::ExternalPreview> {
        match resume_target {
            ResumeTarget::JcodeSession { session_id } => {
                let Ok(session) = Session::load(&session_id) else {
                    return None;
                };
                Some(loading::ExternalPreview {
                    messages: build_messages_preview(&session),
                    search: Default::default(),
                })
            }
            ResumeTarget::ClaudeCodeSession { session_id, .. } => external_path
                .as_deref()
                .and_then(|path| {
                    loading::load_claude_code_external_preview(std::path::Path::new(path))
                })
                .or_else(|| loading::load_claude_code_external_preview_by_id(&session_id)),
            ResumeTarget::CodexSession { session_id, .. } => external_path
                .as_deref()
                .and_then(|path| loading::load_codex_external_preview(std::path::Path::new(path)))
                .or_else(|| loading::load_codex_external_preview_by_id(&session_id)),
            ResumeTarget::PiSession { session_path } => {
                loading::load_pi_external_preview(std::path::Path::new(&session_path))
            }
            ResumeTarget::OpenCodeSession { session_id, .. } => {
                external_path.as_deref().and_then(|path| {
                    loading::load_opencode_external_preview(std::path::Path::new(path), &session_id)
                })
            }
            ResumeTarget::CursorSession { .. } => external_path
                .as_deref()
                .and_then(|path| loading::load_cursor_external_preview(std::path::Path::new(path))),
        }
    }

    #[cfg(test)]
    pub(super) fn apply_session_preview(&mut self, session_id: &str, preview: Vec<PreviewMessage>) {
        self.apply_session_preview_with_search(session_id, preview, None);
    }

    fn apply_session_preview_with_search(
        &mut self,
        session_id: &str,
        preview: Vec<PreviewMessage>,
        search: Option<loading::SourceBuckets>,
    ) {
        let Some(session_ref) = self.session_ref_for_id(session_id) else {
            return;
        };
        if let Some(s) = self.session_by_ref_mut(session_ref) {
            s.search_index = match search.filter(|search| !search.is_empty()) {
                Some(search) => loading::build_classified_search_index(
                    &s.id,
                    &s.short_name,
                    &s.title,
                    s.working_dir.as_deref(),
                    s.save_label.as_deref(),
                    &search,
                ),
                None => build_search_index(
                    &s.id,
                    &s.short_name,
                    &s.title,
                    s.working_dir.as_deref(),
                    s.save_label.as_deref(),
                    &preview,
                ),
            };
            s.messages_preview = preview;
        }
    }

    pub(super) fn poll_preview_load(&mut self) -> bool {
        let Some(pending) = self.pending_preview_load.as_ref() else {
            return false;
        };

        match pending.receiver.try_recv() {
            Ok(Some(preview)) => {
                let session_id = pending.session_id.clone();
                self.pending_preview_load = None;
                self.preview_load_failures.remove(&session_id);
                self.preview_extras
                    .insert(session_id.clone(), preview.extras);
                self.apply_session_preview_with_search(
                    &session_id,
                    preview.messages,
                    preview.search,
                );
                true
            }
            Ok(None) => {
                if let Some(pending) = self.pending_preview_load.take() {
                    self.resume_latency.fail(&pending.session_id);
                    self.preview_load_failures.insert(pending.session_id);
                }
                true
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                if let Some(pending) = self.pending_preview_load.take() {
                    self.resume_latency.fail(&pending.session_id);
                    self.preview_load_failures.insert(pending.session_id);
                }
                true
            }
        }
    }

    pub(super) fn ensure_selected_preview_loading(&mut self) {
        let Some(session_ref) = self.selected_session_ref() else {
            return;
        };
        let Some((cache_session_id, resume_target, external_path, working_dir, is_cloud)) =
            self.session_by_ref(session_ref).map(|s| {
                (
                    s.id.clone(),
                    s.resume_target.clone(),
                    s.external_path.clone(),
                    s.working_dir.clone(),
                    s.server_icon.as_deref() == Some("☁"),
                )
            })
        else {
            return;
        };

        // A running turn keeps appending to its transcript. Follow it closely
        // so the preview tracks the session like its own chat view would.
        let refresh_after = if self
            .live_presence
            .get(&cache_session_id)
            .is_some_and(|presence| presence.streaming)
        {
            Duration::from_secs(1)
        } else {
            Duration::from_secs(15)
        };
        if self
            .preview_extras
            .get(&cache_session_id)
            .is_some_and(|extras| {
                extras
                    .loaded_at
                    .is_none_or(|at| at.elapsed() < refresh_after)
            })
            || self.preview_load_failures.contains(&cache_session_id)
            || self
                .pending_preview_load
                .as_ref()
                .is_some_and(|pending| pending.session_id == cache_session_id)
        {
            return;
        }

        let (tx, rx) = std::sync::mpsc::channel();
        let (workspace_tx, workspace_rx) = std::sync::mpsc::channel();
        let thread_session_id = cache_session_id.clone();
        let worker = std::thread::Builder::new()
            .name("jcode-session-preview-loader".to_string())
            .spawn(move || {
                let session_id = match &resume_target {
                    ResumeTarget::JcodeSession { session_id } => Some(session_id.clone()),
                    _ => None,
                };
                let preview = Self::load_preview_for_target(resume_target, external_path);
                progressive_preview::publish_then_hydrate(preview, tx, workspace_tx, |data| {
                    let target = preview_metadata::WorkspaceTarget::for_identity(
                        session_id.as_deref(),
                        working_dir,
                        is_cloud,
                    );
                    preview_metadata::hydrate_workspace(data, &target);
                });
            });
        if preview_result(worker, "loader worker startup").is_none() {
            self.preview_load_failures.insert(cache_session_id);
            return;
        }
        self.pending_workspace_load = Some(PendingWorkspaceLoad {
            session_id: cache_session_id,
            receiver: workspace_rx,
        });
        self.pending_preview_load = Some(PendingSessionPreviewLoad {
            session_id: thread_session_id,
            receiver: rx,
        });
    }

    #[cfg(test)]
    pub(super) fn ensure_selected_preview_loaded(&mut self) {
        let Some(session_ref) = self.selected_session_ref() else {
            return;
        };
        let Some((session_id, resume_target, external_path)) =
            self.session_by_ref(session_ref).map(|s| {
                (
                    s.id.clone(),
                    s.resume_target.clone(),
                    s.external_path.clone(),
                )
            })
        else {
            return;
        };
        if let Some(preview) = Self::load_preview_for_target(resume_target, external_path) {
            self.preview_extras
                .insert(session_id.clone(), preview.extras);
            self.apply_session_preview_with_search(&session_id, preview.messages, preview.search);
        }
    }
}
