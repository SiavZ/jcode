// Purpose: Classify commands and prepare provider turns from the composer.
// Invariants: Enforce handoff, SSH and size checks before consuming input and keep command intent separate from image markers.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/prompt.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/render/user_input.rs
// ├── crates/jcode-base/src/skill.rs
// ├── crates/jcode-base/src/skill_overrides.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-tui-core/src/stream_buffer.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth/login_input.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_input.rs
// ├── crates/jcode-tui/src/tui/app/commands/ssh.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/handoff.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/drops.rs
// ├── crates/jcode-tui/src/tui/app/input/hooks.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/input/shell_commands.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/input/terminal_replies.rs
// ├── crates/jcode-tui/src/tui/app/input_dropped_files.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/input_submission_limits.rs
// ├── crates/jcode-tui/src/tui/app/navigation/chat.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/retry_policy.rs
// ├── crates/jcode-tui/src/tui/app/rewind.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_display_stats.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_undo.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/turn_system_reminder.rs
// └── crates/jcode-tui/src/tui/connection.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud_tests/destinations.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud_tests/queue.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch/tests.rs
// ├── crates/jcode-tui/src/tui/app/debug_cmds/automation.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/basic_keys.rs
// ├── crates/jcode-tui/src/tui/app/input/drop_tests.rs
// ├── crates/jcode-tui/src/tui/app/input/editing.rs
// ├── crates/jcode-tui/src/tui/app/input/session_routing.rs
// ├── crates/jcode-tui/src/tui/app/input/terminal_control_sequence_tests.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/transcript.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/enter.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/workflow_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/submission.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01/command_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01/command_help.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01/panel_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01/session_catchup.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_actions.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_routing.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_provenance.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_provenance/image_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/observe_tools.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/local_submission.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/reload_input_state.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/startup_update_progress.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint/assistant_checkpoints.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint/checkpoint_composer.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/panel_close.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/panel_diff_focus.rs
// ├── crates/jcode-tui/src/tui/app/tests/skills_and_mcp.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01/composer_keys.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01/command_catalog.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/voice_input.rs
// └── crates/jcode-tui/src/tui/app/tests/window_accounts_local.rs
use super::*;

impl App {
    /// Submit input - just sets up message and flags, processing happens in next loop iteration
    pub(in crate::tui::app) fn submit_input(&mut self) {
        let routing_input = expand_paste_placeholders_with(&self.pasted_contents, &self.input);
        self.submit_input_with_routing(routing_input);
    }

    pub(in crate::tui::app) fn submit_input_with_routing(&mut self, mut routing_input: String) {
        self.terminal_reply_filter.reset();
        let command = expand_paste_placeholders(self, &self.input)
            .trim()
            .to_string();
        if matches!(
            command.split_whitespace().next(),
            Some("/rewind" | "/subagent")
        ) && !self.pending_images.is_empty()
        {
            self.set_status_notice("Send or stash attached images before opening this dialog");
            return;
        }
        if !super::super::commands_cloud::check_cloud_handoff_input(self, &command) {
            return;
        }
        if self.cloud_handoff_blocks_work()
            && super::super::commands_cloud::parse_cloud_command(self.input.trim()).is_none()
        {
            self.set_status_notice(
                "Cloud handoff pending. Use /cloud cancel before submitting more work.",
            );
            return;
        }
        // Connected SSH input is dispatched through the wire client, never the
        // local submit fallback (which reads skills and persists prompts).
        if crate::tui::is_ssh_remote() {
            let input = self.input.clone();
            if super::super::commands_dispatch::dispatch_local_command(self, input.trim()) {
                self.input.clear();
                self.cursor_pos = 0;
            } else {
                super::super::commands_dispatch::ssh_local_action_blocked(
                    self,
                    "Local submission fallback",
                );
            }
            return;
        }
        if promote_dropped_images(self) {
            routing_input = expand_paste_placeholders_with(&self.pasted_contents, &self.input);
        }
        if self.activate_picker_from_preview() {
            return;
        }

        self.ensure_input_image_markers();
        let transport_text = self.input_without_owned_image_markers();
        let raw_input = std::mem::take(&mut self.input);
        // Persist to this session's prompt journal (no-op for slash/shell
        // commands and secret-intercept inputs).
        self.record_prompt_history(&raw_input);
        let mut input = self.expand_paste_placeholders(&transport_text);
        if let Some(notice) = input_exceeds_submit_limit(&input) {
            self.input = raw_input;
            self.cursor_pos = self.input.len();
            self.set_status_notice(notice.clone());
            self.push_display_message(DisplayMessage::system(notice));
            return;
        }
        self.pasted_contents.clear();
        self.cursor_pos = 0;
        self.clear_input_undo_history();
        self.follow_chat_bottom(); // Reset to bottom and resume auto-scroll on new input

        // If the previous assistant turn still has visible streamed text that has not yet been
        // committed into chat history, finalize it before inserting the next user turn.
        // Otherwise the new prompt can appear directly under the last tool call, and the final
        // assistant paragraph shows up later out of order.
        self.commit_pending_streaming_assistant_message();

        if let Some(pending) = self.pending_login.take() {
            self.handle_login_input(pending, input);
            return;
        }

        if let Some(pending) = self.pending_account_input.take() {
            self.handle_pending_account_input(pending, input);
            return;
        }

        if let Some(name) = self.pending_ssh_remote_name.take() {
            commands::handle_pending_ssh_remote_target(self, name, input);
            return;
        }

        let trimmed = routing_input.trim();
        let handled = super::super::commands_dispatch::dispatch_local_command(self, trimmed);
        if handled {
            let embedded =
                super::super::commands_dispatch::contains_registered_slash_command(trimmed);
            if trimmed.starts_with('/') || embedded {
                crate::telemetry::record_command_family(trimmed);
            }
            return;
        }

        if let Some(command) = extract_input_shell_command(&routing_input) {
            self.push_display_message(DisplayMessage::user(raw_input));

            if command.is_empty() {
                self.push_display_message(DisplayMessage::system(
                    "Shell command cannot be empty after !.",
                ));
                self.set_status_notice("Shell command is empty");
                return;
            }

            if self.is_remote {
                self.push_display_message(DisplayMessage::system(
                    "Input-line ! shell commands are only available in a local jcode TUI session.",
                ));
                self.set_status_notice("Local shell unavailable in remote mode");
                return;
            }

            self.set_status_notice(format!(
                "Running local shell: {}",
                crate::util::truncate_str(command, 48)
            ));
            spawn_input_shell_command(
                self.session.id.clone(),
                command.to_string(),
                self.session.working_dir.clone(),
            );
            return;
        }

        let original_prompt = input.clone();
        // File drops remain ordinary input. Registry-aware resolution supports
        // multi-word skill names without weakening that guard.
        let initial_snapshot = self.current_skills_snapshot();
        let skill_invocation = parse_dropped_paths(&routing_input)
            .is_none()
            .then(|| initial_snapshot.resolve_invocation(&routing_input))
            .flatten();

        // Check for skill invocation.
        if let Some(invocation) = skill_invocation {
            let skill_name = invocation.name.to_string();
            let trailing_prompt = invocation
                .prompt_from_input(&input)
                .filter(|prompt| !prompt.is_empty())
                .map(str::to_string);
            let mut skill = initial_snapshot.get(&skill_name).cloned();

            // Remote/minimal TUI clients may start with an empty skill snapshot, and
            // daemon-side `skill_manage reload_all` can update a different process.
            // On a slash miss, synchronously refresh from the active session working
            // directory before reporting Unknown skill so project-local skills such
            // as .jcode/skills/optimization work immediately after reload/build.
            if skill.is_none() {
                self.refresh_skills_snapshot();
                skill = self.current_skills_snapshot().get(&skill_name).cloned();
            }

            if skill.is_some()
                && crate::skill_overrides::mode(&crate::skill_overrides::load(), &skill_name)
                    == crate::skill_overrides::SkillMode::Off
            {
                self.push_display_message(DisplayMessage::error(format!(
                    "Skill /{} is turned off. Turn it back on in /skills.",
                    skill_name
                )));
                return;
            }
            if let Some(skill) = skill {
                self.active_skill = Some(skill_name.clone());
                if !self.is_remote {
                    self.append_turn_system_reminder(Some(format!(
                        "# Active Skill\n\n{}",
                        skill.get_prompt().trim()
                    )));
                }
                self.push_display_message(DisplayMessage {
                    role: "system".to_string(),
                    content: format!("Activated skill: {} - {}", skill.name, skill.description),
                    tool_calls: vec![],
                    duration_secs: None,
                    title: None,
                    tool_data: None,
                });
                match trailing_prompt {
                    Some(prompt) => input = prompt,
                    None if self.pending_images.is_empty() => return,
                    None => input.clear(),
                }
            } else {
                // Distinguish an endorsed-but-not-installed skill from a
                // typo: the skill list advertises endorsed skills, so a bare
                // "Unknown skill" for them reads like a bug (issue #445).
                let endorsed_hint = crate::skill::endorsed_skills()
                    .iter()
                    .find(|endorsed| endorsed.name == skill_name)
                    .map(|endorsed| match endorsed.install {
                        Some(install) => format!(
                            "Skill /{} is endorsed but not installed. Install it with `{}`, then run /skills or skill_manage reload_all.",
                            skill_name, install
                        ),
                        None => format!(
                            "Skill /{} is endorsed but not installed (source: {}). Install it into ~/.jcode/skills/{}/SKILL.md.",
                            skill_name, endorsed.source, skill_name
                        ),
                    });
                self.push_display_message(DisplayMessage {
                    role: "error".to_string(),
                    content: endorsed_hint
                        .unwrap_or_else(|| format!("Unknown skill: /{}", skill_name)),
                    tool_calls: vec![],
                    duration_secs: None,
                    title: None,
                    tool_data: None,
                });
                return;
            }
        }

        // Leaving the preview should happen as soon as the user acts on it.
        self.onboarding_preview_mode = false;

        // Keep the raw draft for failure recovery. Transport expands pastes
        // and excludes only explicitly owned attachment marker text.
        self.last_submitted_input = Some(raw_input.clone());
        self.restored_failed_input = None;
        self.automatic_failover_targets.clear();
        self.automatic_failover_stopped = false;

        // See `stage_turn_for_remote_tick_loop`: a remote client must never
        // park on the local-only `pending_turn` flag.
        if super::super::remote::stage_turn_for_remote_tick_loop(self, &input) {
            return;
        }
        let rewind_checkpoint_id =
            match crate::session::is_authentic_user_input(&input, !self.pending_images.is_empty())
                .then(|| self.session.create_rewind_checkpoint(&original_prompt))
                .transpose()
            {
                Ok(checkpoint) => checkpoint.map(|checkpoint| checkpoint.id),
                Err(error) => {
                    self.push_display_message(DisplayMessage::error(format!(
                        "Could not create rewind checkpoint: {error}"
                    )));
                    None
                }
            };
        // A new prompt supersedes a local turn held on a usage limit; that
        // held turn's context is sent with this one.
        self.rate_limit_reset = None;
        self.local_usage_limit_resume_attempts = 0;
        self.account_change_resend_at = None;

        self.push_display_message(DisplayMessage {
            role: "user".to_string(),
            content: input.clone(),
            tool_calls: vec![],
            duration_secs: None,
            title: None,
            tool_data: None,
        });
        // Send expanded content (with actual pasted text) to model
        let images = self.take_pending_image_payloads();
        if !images.is_empty() {
            self.invalidate_side_pane_images_signature();
        }
        if !images.is_empty() {
            crate::logging::info(&format!(
                "Submitting with {} image(s): {}",
                images.len(),
                images
                    .iter()
                    .map(|(t, d)| format!("{} ({}KB)", t, d.len() / 1024))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        let model_input = crate::prompt::with_swarm_user_message_reminder(
            &input,
            self.provider.reasoning_effort().as_deref(),
        );
        if images.is_empty() {
            self.add_provider_message(Message::user(&model_input));
            self.session.add_message(
                Role::User,
                vec![ContentBlock::Text {
                    text: model_input.clone(),
                    cache_control: None,
                }],
            );
        } else {
            self.add_provider_message(Message::user_with_images(&model_input, images.clone()));
            let mut blocks: Vec<ContentBlock> = images
                .into_iter()
                .map(|(media_type, data)| ContentBlock::Image { media_type, data })
                .collect();
            blocks.push(ContentBlock::Text {
                text: model_input.clone(),
                cache_control: None,
            });
            self.session.add_message(Role::User, blocks);
        }
        self.bind_local_rewind_checkpoint(rewind_checkpoint_id);
        let reminder = merge_turn_reminders(
            mission_turn_reminder(&self.session.id),
            self.take_cloud_recovery_reminder(),
        );
        self.append_turn_system_reminder(reminder);
        crate::telemetry::record_turn();
        self.session_save_pending = true;

        // A fresh user turn supersedes any post-error fallback offer from the
        // previous turn; drop it so a stale keypress can't switch+resend.
        self.clear_pending_fallback_offer();
        // Likewise drop any armed "merge the diverged update" offer.
        self.clear_update_merge_offer();

        // Set up processing state - actual processing happens after UI redraws
        self.is_processing = true;
        self.status = ProcessingStatus::Sending;
        self.clear_streaming_render_state();
        // A new prompt starts a new turn: the previous turn's anchored
        // reasoning traces leave the transcript (ephemeral `current` mode).
        self.clear_turn_reasoning_traces();
        self.stream_buffer.clear();
        self.thought_line_inserted = false;
        self.thinking_prefix_emitted = false;
        self.thinking_buffer.clear();
        self.streaming_tool_calls.clear();
        self.streaming.streaming_input_tokens = 0;
        self.streaming.streaming_output_tokens = 0;
        self.streaming.streaming_cache_read_tokens = None;
        self.streaming.streaming_cache_creation_tokens = None;
        self.kv_cache.current_api_usage_recorded = false;
        self.upstream_provider = None;
        self.status_detail = None;
        self.streaming.streaming_tps_start = None;
        self.streaming.streaming_tps_elapsed = Duration::ZERO;
        self.streaming.streaming_tps_collect_output = false;
        self.streaming.streaming_total_output_tokens = 0;
        self.streaming.streaming_tps_observed_output_tokens = 0;
        self.streaming.streaming_tps_observed_elapsed = Duration::ZERO;
        self.processing_started = Some(Instant::now());
        self.visible_turn_started = Some(Instant::now());
        self.pending_turn = true;
    }

    pub(in crate::tui::app) fn clear_update_merge_offer(&mut self) {
        self.pending_merge_offer = None;
    }
}

impl ComposerHooks for App {
    fn sync_model_picker_preview_from_input(&mut self) {
        App::sync_model_picker_preview_from_input(self);
    }

    fn submit_input(&mut self) {
        App::submit_input(self);
    }
}
