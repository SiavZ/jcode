// Purpose: Manage memory, review, judge and swarm settings and classify experimental tool use.
// Invariants: Clear memory activity when disabled and suppress duplicate injections by signature.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/conversation_state/features.rs
// ├── crates/jcode-base/src/memory/activity.rs
// ├── crates/jcode-base/src/memory/pending.rs
// ├── crates/jcode-base/src/memory_agent.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-tui/src/tui/app.rs
// └── crates/jcode-tui/src/tui/app/conversation_state.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/conversation_state/features.rs
// ├── crates/jcode-tui/src/tui/app/commands/metadata.rs
// ├── crates/jcode-tui/src/tui/app/commands/session.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/review_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/session_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/stream.rs
// ├── crates/jcode-tui/src/tui/app/swarm_hint.rs
// ├── crates/jcode-tui/src/tui/app/turn/tool_events.rs
// └── crates/jcode-tui/src/tui/app/turn_memory.rs
use super::*;

const MEMORY_INJECTION_SUPPRESSION_SECS: u64 = 90;

impl App {
    pub(in crate::tui::app) fn set_memory_feature_enabled(&mut self, enabled: bool) {
        self.memory_enabled = enabled;
        if !enabled {
            crate::memory::clear_pending_memory(&self.session.id);
            crate::memory::clear_activity();
            crate::memory_agent::reset();
            self.last_injected_memory_signature = None;
        }
    }

    pub(in crate::tui::app) fn set_autoreview_feature_enabled(&mut self, enabled: bool) {
        self.autoreview_enabled = enabled;
        self.session.autoreview_enabled = Some(enabled);
    }

    pub(in crate::tui::app) fn set_autojudge_feature_enabled(&mut self, enabled: bool) {
        self.autojudge_enabled = enabled;
        self.session.autojudge_enabled = Some(enabled);
    }

    pub(in crate::tui::app) fn trigger_save_memory_extraction(&self) {
        let provider_messages = self.materialized_provider_messages();
        if self.is_remote || !self.memory_enabled || provider_messages.len() < 4 {
            return;
        }

        let transcript = crate::memory_agent::build_transcript_for_extraction(&provider_messages);
        crate::memory_agent::trigger_final_extraction_with_dir(
            transcript,
            self.session.id.clone(),
            self.session.working_dir.clone(),
        );
    }

    pub(in crate::tui::app) fn memory_prompt_signature(prompt: &str) -> String {
        prompt
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_lowercase)
            .collect::<Vec<String>>()
            .join("\n")
    }

    pub(in crate::tui::app) fn should_inject_memory_context(&mut self, prompt: &str) -> bool {
        let signature = Self::memory_prompt_signature(prompt);
        let now = Instant::now();
        if let Some((last_signature, last_injected_at)) =
            self.last_injected_memory_signature.as_ref()
            && *last_signature == signature
            && now.duration_since(*last_injected_at).as_secs() < MEMORY_INJECTION_SUPPRESSION_SECS
        {
            return false;
        }
        self.last_injected_memory_signature = Some((signature, now));
        true
    }

    pub(in crate::tui::app) fn clear_active_experimental_feature_notice(&mut self) {
        self.active_experimental_feature_notice = None;
    }

    pub(in crate::tui::app) fn note_experimental_feature_use(
        &mut self,
        key: &'static str,
    ) -> Option<&'static str> {
        const NOTICE: &str = "experimental feature";
        if self
            .experimental_feature_warnings_seen
            .insert(key.to_string())
        {
            self.active_experimental_feature_notice = Some(NOTICE.to_string());
            Some(NOTICE)
        } else {
            None
        }
    }

    pub(in crate::tui::app) fn experimental_feature_key_for_tool(
        tool: &crate::message::ToolCall,
    ) -> Option<&'static str> {
        if tool.name != "swarm" {
            return None;
        }

        let action = tool.input.get("action").and_then(|value| value.as_str());
        let spawns_agents = matches!(action, Some("spawn") | Some("fill_slots"))
            || matches!(action, Some("assign_task") | Some("assign_next"))
                && (tool
                    .input
                    .get("spawn_if_needed")
                    .and_then(|value| value.as_bool())
                    .unwrap_or(false)
                    || tool
                        .input
                        .get("prefer_spawn")
                        .and_then(|value| value.as_bool())
                        .unwrap_or(false));

        spawns_agents.then_some("swarm_spawn")
    }

    pub(in crate::tui::app) fn set_swarm_feature_enabled(&mut self, enabled: bool) {
        self.swarm_enabled = enabled;
        if !enabled {
            self.remote_swarm_members.clear();
        }
    }
}
