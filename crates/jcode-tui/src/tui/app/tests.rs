// Purpose: Assemble shared application fixtures and register command, input and session lifecycle tests.
// Invariants: Keep include-based fixtures in the parent test namespace and expose shared helpers to descendants.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/agent_profile_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/attachment_redirect.rs
// ├── crates/jcode-tui/src/tui/app/tests/background_todo_dependencies.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_attribution.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_diagnostics.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_retention_routes.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_usage.rs
// ├── crates/jcode-tui/src/tui/app/tests/chatgpt_web_efforts.rs
// ├── crates/jcode-tui/src/tui/app/tests/clear_runtime_state.rs
// ├── crates/jcode-tui/src/tui/app/tests/client_observation.rs
// ├── crates/jcode-tui/src/tui/app/tests/command_suggestions_cache.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/completion_contract_boundaries.rs
// ├── crates/jcode-tui/src/tui/app/tests/daemon_poke.rs
// ├── crates/jcode-tui/src/tui/app/tests/final_response_followup.rs
// ├── crates/jcode-tui/src/tui/app/tests/guided_choice_events.rs
// ├── crates/jcode-tui/src/tui/app/tests/held_retry_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/tests/hotkey_feedback_e2e.rs
// ├── crates/jcode-tui/src/tui/app/tests/identity.rs
// ├── crates/jcode-tui/src/tui/app/tests/idle_soft_interrupt_cancel.rs
// ├── crates/jcode-tui/src/tui/app/tests/image_placeholder_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_copy_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_text_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/interleave_images_guard.rs
// ├── crates/jcode-tui/src/tui/app/tests/issue_1642_panel_dismiss.rs
// ├── crates/jcode-tui/src/tui/app/tests/issue_1685_bounded_auto_resume.rs
// ├── crates/jcode-tui/src/tui/app/tests/issue_496_input_routing.rs
// ├── crates/jcode-tui/src/tui/app/tests/issue_497_copy_ctrl_c.rs
// ├── crates/jcode-tui/src/tui/app/tests/issue_544_paste_enter.rs
// ├── crates/jcode-tui/src/tui/app/tests/issue_699_ctrl_d_delete.rs
// ├── crates/jcode-tui/src/tui/app/tests/issue_832_remote_ctrl_k.rs
// ├── crates/jcode-tui/src/tui/app/tests/issue_998_model_status_overlay.rs
// ├── crates/jcode-tui/src/tui/app/tests/jarvis_command.rs
// ├── crates/jcode-tui/src/tui/app/tests/jump_to_bottom.rs
// ├── crates/jcode-tui/src/tui/app/tests/keybinding_hot_reload.rs
// ├── crates/jcode-tui/src/tui/app/tests/kv_cache_provider_identity.rs
// ├── crates/jcode-tui/src/tui/app/tests/latex_command.rs
// ├── crates/jcode-tui/src/tui/app/tests/live_api_cost.rs
// ├── crates/jcode-tui/src/tui/app/tests/local_account_route_pins.rs
// ├── crates/jcode-tui/src/tui/app/tests/long_session_todo_mouse.rs
// ├── crates/jcode-tui/src/tui/app/tests/long_transcript_scroll_perf.rs
// ├── crates/jcode-tui/src/tui/app/tests/merge_command.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_browser.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_effort_step.rs
// ├── crates/jcode-tui/src/tui/app/tests/native_citations.rs
// ├── crates/jcode-tui/src/tui/app/tests/oauth_login_link_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/oauth_login_progress.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_golden.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_sim.rs
// ├── crates/jcode-tui/src/tui/app/tests/plugin_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/poke_timing.rs
// ├── crates/jcode-tui/src/tui/app/tests/prompt_history_cross_session.rs
// ├── crates/jcode-tui/src/tui/app/tests/prompt_history_lifecycle.rs
// ├── crates/jcode-tui/src/tui/app/tests/prompt_history_peer_owner.rs
// ├── crates/jcode-tui/src/tui/app/tests/provider_env.rs
// ├── crates/jcode-tui/src/tui/app/tests/queued_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/tests/recent_history.rs
// ├── crates/jcode-tui/src/tui/app/tests/release_history.rs
// ├── crates/jcode-tui/src/tui/app/tests/reload_handoff.rs
// ├── crates/jcode-tui/src/tui/app/tests/reload_recovery_replay.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_05.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_feedback_roles.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_header_hint_facts.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_model_picker_hotkeys.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_04.rs
// ├── crates/jcode-tui/src/tui/app/tests/resize_anchor.rs
// ├── crates/jcode-tui/src/tui/app/tests/resize_viewport.rs
// ├── crates/jcode-tui/src/tui/app/tests/resume_selection_intent.rs
// ├── crates/jcode-tui/src/tui/app/tests/retained_cache_warning_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_boundaries.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03.rs
// ├── crates/jcode-tui/src/tui/app/tests/serverless_local_resume.rs
// ├── crates/jcode-tui/src/tui/app/tests/service_tier_dedup.rs
// ├── crates/jcode-tui/src/tui/app/tests/skill_invocation_multi_word.rs
// ├── crates/jcode-tui/src/tui/app/tests/skill_startup.rs
// ├── crates/jcode-tui/src/tui/app/tests/skills_and_mcp.rs
// ├── crates/jcode-tui/src/tui/app/tests/slash_command_boundaries.rs
// ├── crates/jcode-tui/src/tui/app/tests/smoothness_benchmark.rs
// ├── crates/jcode-tui/src/tui/app/tests/spinner_slash_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/ssh_remote.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03.rs
// ├── crates/jcode-tui/src/tui/app/tests/streaming_hash.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_no_inline_graph.rs
// ├── crates/jcode-tui/src/tui/app/tests/terminal_setup_command.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_completion.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_live_worker_lane_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/tool_duration.rs
// ├── crates/jcode-tui/src/tui/app/tests/voice_input.rs
// ├── crates/jcode-tui/src/tui/app/tests_additional_tests.rs
// └── crates/jcode-tui/src/tui/app/tests_turn_finalization.rs
#![cfg_attr(test, allow(clippy::clone_on_copy))]
#[path = "tests/agent_profile_commands.rs"]
mod agent_profile_commands;
#[path = "tests/completion_contract_boundaries.rs"]
mod completion_contract_boundaries;
#[cfg(unix)]
mod jarvis_command;
#[path = "tests/plugin_commands.rs"]
mod plugin_commands;
#[path = "tests/rewind_boundaries.rs"]
mod rewind_boundaries;
#[path = "tests/rewind_checkpoint.rs"]
mod rewind_checkpoint;
#[path = "tests/rewind_recovery.rs"]
mod rewind_recovery;
mod tool_duration;
include!("tests/streaming_hash.rs");
include!("tests/provider_env.rs");
include!("tests/cache_diagnostics.rs");
include!("tests/support_failover/part_01.rs");
include!("tests/support_failover/part_02.rs");
include!("tests/commands_accounts_01/part_01.rs");
include!("tests/commands_accounts_01/part_02.rs");
include!("tests/commands_accounts_02/part_01.rs");
include!("tests/commands_accounts_02/part_02.rs");
include!("tests/state_model_poke_01/part_01.rs");
include!("tests/state_model_poke_01/part_02.rs");
include!("tests/state_model_poke_02/part_01.rs");
include!("tests/state_model_poke_02/part_02.rs");
include!("tests/state_model_poke_03.rs");
#[path = "tests/daemon_poke.rs"]
mod daemon_poke;
mod poke_timing;
include!("tests/remote_startup_input_01/part_01.rs");
include!("tests/remote_startup_input_01/part_02.rs");
include!("tests/remote_startup_input_02/part_01.rs");
include!("tests/remote_startup_input_02/part_02.rs");
include!("tests/remote_startup_input_03/part_01.rs");
include!("tests/remote_startup_input_03/part_02.rs");
include!("tests/remote_startup_input_04.rs");
include!("tests/image_placeholder_commands.rs");
include!("tests/interleave_images_guard.rs");
include!("tests/queued_commands.rs");
include!("tests/remote_events_reload_01/part_01.rs");
include!("tests/remote_events_reload_01/part_02.rs");
include!("tests/remote_events_reload_02/part_01.rs");
include!("tests/remote_events_reload_02/part_02.rs");
include!("tests/service_tier_dedup.rs");
include!("tests/remote_events_reload_03/part_01.rs");
include!("tests/remote_events_reload_03/part_02.rs");
include!("tests/remote_events_reload_04.rs");
include!("tests/live_api_cost.rs");
include!("tests/idle_soft_interrupt_cancel.rs");
include!("tests/native_citations.rs");
include!("tests/remote_events_reload_05.rs");
include!("tests/swarm_plan_no_inline_graph.rs");
include!("tests/remote_model_picker_hotkeys.rs");
include!("tests/model_browser.rs");
include!("tests/model_effort_step.rs");
include!("tests/chatgpt_web_efforts.rs");
include!("tests/scroll_copy_01/part_01.rs");
include!("tests/scroll_copy_01/part_02.rs");
#[path = "tests/attachment_redirect.rs"]
mod attachment_redirect;
include!("tests/scroll_copy_02/part_01.rs");
include!("tests/scroll_copy_02/part_02.rs");
include!("tests/scroll_copy_03.rs");
include!("tests/resize_viewport.rs");
include!("tests/issue_1642_panel_dismiss.rs");
include!("tests/resize_anchor.rs");
include!("tests/recent_history.rs");
include!("tests/resume_selection_intent.rs");
include!("tests/input_copy_selection.rs");
include!("tests/input_text_selection.rs");
include!("tests/input_image_selection.rs");
include!("tests/onboarding_flow.rs");
include!("tests/guided_choice_events.rs");
mod client_observation;
include!("tests/onboarding_golden.rs");
include!("tests/onboarding_eval.rs");
include!("tests/onboarding_sim.rs");
include!("tests/reasoning_region.rs");
include!("tests/smoothness_benchmark.rs");
include!("tests/long_transcript_scroll_perf.rs");
include!("tests/hotkey_feedback_e2e.rs");
include!("tests/todo_card.rs");
#[path = "tests/todo_live_worker_lane_tests.rs"]
mod todo_live_worker_lane_tests;
include!("tests/long_session_todo_mouse.rs");
include!("tests/jump_to_bottom.rs");
include!("tests/background_todo_dependencies.rs");
include!("tests/todo_completion.rs");
include!("tests/final_response_followup.rs");
include!("tests/reload_recovery_replay.rs");
include!("tests/issue_496_input_routing.rs");
include!("tests/oauth_login_progress.rs");
#[path = "tests/oauth_login_link_tests.rs"]
mod oauth_login_link_tests;
include!("tests/issue_544_paste_enter.rs");
include!("tests/keybinding_hot_reload.rs");
include!("tests/latex_command.rs");
include!("tests/terminal_setup_command.rs");
include!("tests/issue_497_copy_ctrl_c.rs");
include!("tests/issue_699_ctrl_d_delete.rs");
include!("tests/issue_832_remote_ctrl_k.rs");
include!("tests/voice_input.rs");
include!("tests/issue_998_model_status_overlay.rs");
include!("tests/issue_1685_bounded_auto_resume.rs");
include!("tests/held_retry_dispatch.rs");
include!("tests/spinner_slash_commands.rs");
include!("tests/command_suggestions_cache.rs");
include!("tests/merge_command.rs");
include!("tests/skill_invocation_multi_word.rs");
include!("tests/remote_header_hint_facts.rs");
include!("tests/slash_command_boundaries.rs");
include!("tests/prompt_history_cross_session.rs");
include!("tests/prompt_history_lifecycle.rs");
include!("tests/ssh_remote.rs");
include!("tests/skill_startup.rs");
include!("tests/serverless_local_resume.rs");
#[path = "tests/remote_feedback_roles.rs"]
mod remote_feedback_roles;

include!("tests/retained_cache_warning_tests.rs");
mod cache_attribution;
mod cache_usage;
mod identity;
mod release_history;
mod reload_handoff;
mod skills_and_mcp;
include!("tests/clear_runtime_state.rs");

include!("tests/kv_cache_provider_identity.rs");
include!("tests/cache_retention_routes.rs");
include!("tests/cache_prompt_accounting.rs");

#[path = "tests_additional_tests.rs"]
mod additional_materialized_provider_messages_share_payload_and_detach_on_edit;
use additional_materialized_provider_messages_share_payload_and_detach_on_edit::store_two_claude_accounts;

#[path = "tests_turn_finalization.rs"]
mod turn_finalization;

include!("tests/local_account_route_pins.rs");

include!("tests/prompt_history_peer_owner.rs");
