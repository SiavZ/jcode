// Purpose: Inject synthetic or explicit swarm members to force the inline swarm gallery and report swarm status for debug commands.
// Invariants: Local sessions report one member derived from the current processing status, and unmatched commands return None.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/debug_cmds/debug_swarm.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/todos_view.rs
// └── external: serde_json [runtime]
use super::*;

impl App {
    pub(super) fn debug_swarm(&mut self, cmd: &str) -> Option<String> {
        Some(if let Some(raw) = cmd.strip_prefix("swarm-gallery:") {
            // Debug-only: inject synthetic inline swarm members and force the
            // inline gallery active so the band can be captured in a frame.
            // Format: swarm-gallery:<N>  (N synthetic agents), or
            //         swarm-gallery:off  (clear injected members + force flag).
            let raw = raw.trim();
            if raw == "off" {
                self.debug_force_inline_gallery = false;
                self.remote_swarm_members.clear();
                "OK: inline swarm gallery cleared".to_string()
            } else if raw.starts_with('[') {
                match serde_json::from_str::<Vec<crate::protocol::SwarmMemberStatus>>(raw) {
                    Ok(members) => {
                        let n = members.len();
                        self.remote_swarm_members = members;
                        self.debug_force_inline_gallery = true;
                        self.refresh_pinned_todos_now();
                        format!("OK: injected {n} explicit swarm members; gallery forced active")
                    }
                    Err(error) => format!("Invalid swarm member fixture: {error}"),
                }
            } else {
                let n: usize = raw.parse().unwrap_or(3);
                let statuses = ["running", "thinking", "ready", "completed", "blocked"];
                let names = [
                    "fox", "owl", "bee", "elk", "ant", "cat", "dog", "jay", "ram", "yak", "ox",
                    "emu",
                ];
                let samples = [
                    "Editing crates/jcode-tui/src/tui/ui.rs\n  carving the gallery band off chat_area",
                    "Thinking about how to wire the bus tap\n  into the streaming loop without",
                    "Running cargo build --profile selfdev\n  Compiling jcode-app-core",
                    "Done: 4 tests passed, committed.",
                    "Waiting on coordinator approval for plan",
                ];
                self.remote_swarm_members = (0..n)
                    .map(|i| crate::protocol::SwarmMemberStatus {
                        session_id: format!("session_{:02}", i),
                        friendly_name: Some(names[i % names.len()].to_string()),
                        status: statuses[i % statuses.len()].to_string(),
                        detail: Some(format!("task {}", i + 1)),
                        task_label: None,
                        role: if i == 0 {
                            Some("coordinator".to_string())
                        } else {
                            Some("agent".to_string())
                        },
                        is_headless: Some(i != 0),
                        live_attachments: Some(1),
                        status_age_secs: Some((i as u64) * 7),
                        output_tail: Some(samples[i % samples.len()].to_string()),
                        report_back_to_session_id: None,
                        todo_progress: Some(((i as u32 * 3) % 9, 9)),
                        todo_items: (0..5)
                            .map(|t| {
                                let status = if (t as u32) < (i as u32 * 3) % 9 {
                                    "completed".to_string()
                                } else if t as u32 == (i as u32 * 3) % 9 {
                                    "in_progress".to_string()
                                } else {
                                    "pending".to_string()
                                };
                                let tool_intents = if status == "in_progress" {
                                    vec![
                                        crate::protocol::SwarmToolIntent {
                                            tool_call_id: String::new(),
                                            tool_name: "agentgrep".into(),
                                            intent: "Locate the affected rendering path".into(),
                                            status: "completed".into(),
                                            progress: None,
                                        },
                                        crate::protocol::SwarmToolIntent {
                                            tool_call_id: String::new(),
                                            tool_name: "read".into(),
                                            intent: "Inspect the active todo state".into(),
                                            status: "completed".into(),
                                            progress: None,
                                        },
                                        crate::protocol::SwarmToolIntent {
                                            tool_call_id: String::new(),
                                            tool_name: "bash".into(),
                                            intent: "Run targeted swarm card tests".into(),
                                            status: "running".into(),
                                            progress: Some(crate::protocol::SwarmToolProgress {
                                                current: 27,
                                                total: 43,
                                                unit: Some("tests".into()),
                                            }),
                                        },
                                    ]
                                } else {
                                    Vec::new()
                                };
                                crate::protocol::SwarmTodoItem {
                                    content: format!("step {} of synthetic plan", t + 1),
                                    status,
                                    tool_intents,
                                }
                            })
                            .collect(),
                        runtime: crate::protocol::SwarmMemberRuntime {
                            model: Some("gpt-5.6".into()),
                            provider: Some("OpenAI".into()),
                            auth_method: Some("OAuth".into()),
                            effort: Some("high".into()),
                            elapsed_secs: Some(18),
                            activity_age_secs: None,
                            ..Default::default()
                        },
                    })
                    .collect();
                self.debug_force_inline_gallery = true;
                format!("OK: injected {n} inline swarm members; gallery forced active")
            }
        } else if cmd == "swarm" || cmd == "swarm-status" {
            if self.is_remote {
                serde_json::json!({
                    "session_count": self.remote_sessions.len(),
                    "client_count": self.remote_client_count,
                    "members": self.remote_swarm_members,
                })
                .to_string()
            } else {
                serde_json::json!({
                    "session_count": 1,
                    "client_count": null,
                    "members": vec![crate::protocol::SwarmMemberStatus {
                        session_id: self.session.id.clone(),
                        friendly_name: Some(self.session.display_name().to_string()),
                        status: match &self.status {
                            ProcessingStatus::Idle => "ready".to_string(),
                            ProcessingStatus::Sending | ProcessingStatus::Connecting(_) => "running".to_string(),
                            ProcessingStatus::Thinking(_) => "thinking".to_string(),
                            ProcessingStatus::Streaming => "running".to_string(),
                            ProcessingStatus::WaitingForNetwork { .. } => "waiting_network".to_string(),
                            ProcessingStatus::RunningTool(_) => "running".to_string(),
                        },
                        detail: self.subagent_status.clone(),
                        task_label: None,
                        role: None,
                        is_headless: Some(false),
                        live_attachments: Some(1),
                        status_age_secs: Some(0),
                        output_tail: None,
                        report_back_to_session_id: None,
                        todo_progress: None,
                        todo_items: Vec::new(),
                        runtime: crate::protocol::SwarmMemberRuntime::default(),
                    }],
                })
                .to_string()
            }
        } else {
            return None;
        })
    }
}
