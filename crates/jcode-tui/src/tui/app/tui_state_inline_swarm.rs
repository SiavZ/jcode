// Purpose: Select managed descendants, tick active durations and recover spawned agents for transcript cards.
// Invariants: Exclude self and unrelated peers, guard cycles and never mutate server timestamps.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tui_state_inline_swarm.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-config-types/src/lib_agents_defaults.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/member.rs
// └── crates/jcode-tui/src/tui/app.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tui_state_inline_swarm.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_inline_swarm_tests.rs
// └── crates/jcode-tui/src/tui/app/tui_state_widget.rs
use super::*;

impl App {
    pub(super) fn inline_swarm_members_unticked(&self) -> Vec<crate::protocol::SwarmMemberStatus> {
        if self.debug_force_inline_gallery {
            return self.remote_swarm_members.clone();
        }
        if !self.swarm_enabled {
            return Vec::new();
        }
        // Scope the inline gallery to the subtree this session actually spawned.
        // Other sessions can share the same swarm (e.g. same repo) without this
        // session having spawned them; showing those would be noise. The spawn
        // tree is reconstructed from each member's `report_back_to_session_id`
        // parent edge.
        let self_id = if self.is_remote {
            self.remote_session_id.as_deref()
        } else {
            Some(self.session.id.as_str())
        };
        match self_id {
            Some(self_id) => filter_inline_swarm_subtree(&self.remote_swarm_members, self_id),
            // Session identity is not known yet (e.g. right after connect,
            // before the History event sets `remote_session_id`). Showing all
            // swarm members here caused the inline strip to flash on startup
            // and then disappear once the subtree filter kicked in. Hide the
            // strip until we know who we are.
            None => Vec::new(),
        }
    }
}

/// Restrict swarm members to the descendants `self_id` actually spawned: every
/// member whose `report_back_to_session_id` chain reaches `self_id`, *excluding*
/// `self_id` itself.
///
/// This keeps the inline swarm strip scoped to the agents a session manages,
/// without listing the viewing session as one of "its" agents and without
/// showing unrelated members that merely share the swarm (e.g. other sessions in
/// the same repository).
///
/// Returns empty when the session has not spawned anyone, which the caller uses
/// to hide the strip entirely.
pub(crate) fn filter_inline_swarm_subtree(
    members: &[crate::protocol::SwarmMemberStatus],
    self_id: &str,
) -> Vec<crate::protocol::SwarmMemberStatus> {
    use std::collections::{HashMap, HashSet};

    // Build the parent -> children index once, then walk outward from this
    // session. The previous implementation rebuilt a cycle-detection HashSet
    // while walking the parent chain for every member, on every frame. Large,
    // long-lived swarms made that input render path needlessly expensive.
    let mut children_by_parent: HashMap<&str, Vec<&str>> = HashMap::new();
    for member in members {
        if let Some(parent) = member.report_back_to_session_id.as_deref() {
            children_by_parent
                .entry(parent)
                .or_default()
                .push(member.session_id.as_str());
        }
    }

    let mut descendants: HashSet<&str> = HashSet::new();
    let mut pending = vec![self_id];
    while let Some(parent) = pending.pop() {
        let Some(children) = children_by_parent.get(parent) else {
            continue;
        };
        for &child in children {
            // This both excludes cycles and ensures each subtree node is
            // expanded at most once.
            if child != self_id && descendants.insert(child) {
                pending.push(child);
            }
        }
    }

    members
        .iter()
        .filter(|m| descendants.contains(m.session_id.as_str()))
        .cloned()
        .collect()
}

/// A nonempty descendant traversal must start with a non-self direct child.
/// Conversely that child's own record is in the result, even with duplicate
/// IDs or cycles. No indexing, cloning, or elapsed-time updates are needed.
pub(super) fn has_inline_swarm_descendants(
    members: &[crate::protocol::SwarmMemberStatus],
    self_id: &str,
) -> bool {
    members.iter().any(|member| {
        member.session_id != self_id && member.report_back_to_session_id.as_deref() == Some(self_id)
    })
}

impl App {
    pub(super) fn view_inline_swarm_gallery_active(&self) -> bool {
        if self.debug_force_inline_gallery {
            return self.view_has_inline_swarm_members();
        }
        self.swarm_enabled
            && matches!(
                crate::config::config().agents.swarm_spawn_mode,
                crate::config::SwarmSpawnMode::Inline
            )
            && self.view_has_inline_swarm_members()
    }

    pub(super) fn view_has_inline_swarm_members(&self) -> bool {
        if self.debug_force_inline_gallery {
            return !self.remote_swarm_members.is_empty();
        }
        if !self.swarm_enabled {
            return false;
        }
        let self_id = if self.is_remote {
            self.remote_session_id.as_deref()
        } else {
            Some(self.session.id.as_str())
        };
        self_id.is_some_and(|id| has_inline_swarm_descendants(&self.remote_swarm_members, id))
    }

    pub(super) fn view_inline_swarm_members(&self) -> Vec<crate::protocol::SwarmMemberStatus> {
        let mut members = self.inline_swarm_members_unticked();
        // Server snapshots only arrive on state changes, so advance active
        // workers' stopwatches locally to make them tick every second.
        if let Some(received_at) = self.remote_swarm_members_received_at {
            let since = received_at.elapsed().as_secs();
            for member in &mut members {
                if jcode_tui_render::swarm_gallery::is_active_status(&member.status)
                    && let Some(elapsed) = member.runtime.elapsed_secs.as_mut()
                {
                    *elapsed = elapsed.saturating_add(since);
                }
            }
        }
        members
    }

    pub(super) fn view_swarm_members_for_transcript(
        &self,
    ) -> Vec<crate::protocol::SwarmMemberStatus> {
        if !self.swarm_enabled {
            return Vec::new();
        }

        // Start with the ownership-scoped gallery members. Then recover any
        // exact session IDs recorded by spawn tool results. The latter remains
        // safe in shared-repository swarms and survives a missing/stale parent
        // edge in the live member snapshot.
        let mut members = self.view_inline_swarm_members();
        let mut included: std::collections::HashSet<String> = members
            .iter()
            .map(|member| member.session_id.clone())
            .collect();
        let spawned_ids: std::collections::HashSet<&str> = self
            .display_messages
            .iter()
            .filter_map(|message| message.tool_data.as_ref().map(|tool| (message, tool)))
            .filter(|(_, tool)| tool.name.eq_ignore_ascii_case("swarm"))
            .flat_map(|(message, _)| message.content.lines())
            .filter_map(|line| {
                line.split_once("Spawned new agent: ")
                    .map(|(_, id)| id.trim())
            })
            .collect();

        for member in &self.remote_swarm_members {
            if spawned_ids.contains(member.session_id.as_str())
                && included.insert(member.session_id.clone())
            {
                members.push(member.clone());
            }
        }
        members
    }

    pub(super) fn view_swarm_panel_selected(&self) -> usize {
        let count = self.view_inline_swarm_members().len();
        if count == 0 {
            0
        } else {
            self.swarm_panel_selected.min(count - 1)
        }
    }
}
