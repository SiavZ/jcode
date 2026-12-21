// Purpose: Project cached image signatures, workspace rows, account visibility and selection metrics.
// Invariants: Keep replay and SSH isolated from local credentials and avoid materializing selection text.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tui_state_presentation.rs
// ├── crates/jcode-base/src/auth/status_cache.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/session/render.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-core/src/copy_selection.rs
// ├── crates/jcode-tui-workspace/src/workspace_map.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/copy_selection.rs
// ├── crates/jcode-tui/src/tui/app/helpers/git_cache.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_identity.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// └── crates/jcode-tui/src/tui/ui.rs
use super::*;

impl App {
    pub(super) fn view_hibernation_notice(&self) -> Option<&str> {
        self.idle_hibernation
            .frame
            .as_ref()
            .map(|_| self.idle_hibernation.notice.as_str())
    }

    pub(super) fn view_side_pane_images(&self) -> Vec<crate::session::RenderedImage> {
        if self.is_remote {
            self.remote_side_pane_images.clone()
        } else {
            // Native generated images are available before their visual-context
            // blocks are persisted to the session. Prefer those live, anchored
            // copies and merge in the remaining persisted images.
            let mut images = self.remote_side_pane_images.clone();
            for image in crate::session::render_images(&self.session) {
                let already_present = images.iter().any(|existing| {
                    existing.media_type == image.media_type && existing.data == image.data
                });
                if !already_present {
                    images.push(image);
                }
            }
            images
        }
    }

    pub(super) fn view_side_pane_images_signature(&self) -> (usize, u64) {
        // Recomputing the signature walks (and in local mode re-renders) every
        // image payload. Cache it until an image mutation explicitly invalidates
        // it; ordinary text/tool transcript updates do not change the image set.
        if let Some(signature) = self.side_pane_images_signature_cache.get() {
            return signature;
        }
        use std::hash::Hasher;
        let images = self.view_side_pane_images();
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for image in &images {
            crate::tui::hash_rendered_image_signature_fields(image, &mut hasher);
        }
        let signature = (images.len(), hasher.finish());
        self.side_pane_images_signature_cache.set(Some(signature));
        signature
    }

    pub(super) fn view_client_update_available(&self) -> bool {
        if self.is_replay {
            return false;
        }
        self.has_newer_binary()
    }

    pub(super) fn view_server_update_available(&self) -> Option<bool> {
        if self.is_remote {
            self.remote_server_has_update
        } else {
            None
        }
    }

    pub(super) fn view_workspace_map_rows(
        &self,
    ) -> Vec<crate::tui::workspace_map::VisibleWorkspaceRow> {
        let session_id = if self.is_remote {
            self.remote_session_id.as_deref()
        } else {
            Some(self.session.id.as_str())
        };
        self.workspace_client
            .visible_rows(5, session_id, self.is_processing)
    }

    pub(super) fn view_auth_status(&self) -> crate::auth::AuthStatus {
        if self.is_replay {
            return crate::auth::AuthStatus::default();
        }
        if crate::tui::is_ssh_remote() {
            // Host-local credentials say nothing about the remote provider.
            return crate::auth::AuthStatus::default();
        }
        // Render path: never pay a cold credential probe on the frame thread.
        // A TTL lapse serves the previous snapshot and refreshes in the
        // background; the auth generation bump repaints the header when the
        // refreshed snapshot differs.
        crate::auth::AuthStatus::check_fast_nonblocking()
    }

    pub(super) fn view_startup_oauth_account_label(&self) -> Option<String> {
        if self.is_replay {
            return None;
        }
        if !self.is_remote {
            if crate::tui::is_ssh_remote() {
                return None;
            }
            return self.provider.serving_oauth_account_label();
        }
        // SSH must avoid host-local credentials, not daemon-reported identity.
        if self.is_serverless_session()
            && self.remote_resolved_credential
                == Some(jcode_provider_core::ResolvedCredential::ApiKey)
        {
            return None;
        }
        remote_oauth_account_label(
            self.remote_provider_oauth_account_label.as_deref(),
            self.remote_credential_route_hint(),
        )
        .map(str::to_owned)
    }

    pub(super) fn view_pinned_images_auto_hide_remaining_secs(&self) -> Option<u64> {
        if self.side_panel_user_hidden
            || self.side_panel.focused_page().is_some()
            || self.diff_mode.is_file()
        {
            return None;
        }
        self.pinned_images_auto_hide_deadline.map(|deadline| {
            deadline
                .saturating_duration_since(std::time::Instant::now())
                .as_secs()
                .saturating_add(1)
        })
    }

    pub(super) fn view_git_branch(&self) -> Option<String> {
        if self.is_replay {
            return None;
        }
        gather_git_info().map(|info| info.branch)
    }

    pub(super) fn view_copy_selection_status(&self) -> Option<crate::tui::CopySelectionStatus> {
        if !self.copy_selection_mode {
            return None;
        }

        // Compute selection metrics without building the full selected string,
        // which previously re-allocated the entire selection on every render
        // frame and drag move (O(selection) per frame; a "select all" rebuilt
        // the whole transcript text repeatedly).
        let (selected_chars, selected_lines) = self
            .normalized_copy_selection()
            .and_then(crate::tui::ui::copy_selection_metrics)
            .unwrap_or((0, 0));
        let has_selection = selected_chars > 0;
        Some(crate::tui::CopySelectionStatus {
            pane: self
                .current_copy_selection_pane()
                .unwrap_or(crate::tui::CopySelectionPane::Chat),
            has_action: has_selection,
            selected_chars,
            selected_lines: if has_selection {
                selected_lines.max(1)
            } else {
                0
            },
            dragging: self.copy_selection_dragging,
        })
    }

    pub(super) fn view_suggestion_prompts(&self) -> Vec<(String, String)> {
        if self.is_replay {
            return Vec::new();
        }
        App::suggestion_prompts(self)
    }
}
