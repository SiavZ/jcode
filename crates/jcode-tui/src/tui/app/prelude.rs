// Purpose: Share terminal bindings, event types and common Rust imports across the TUI application modules.
// Invariants: Keep these names private to the application and use the shared terminal event reader.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/prelude.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/compaction.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/runtime_memory_log.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/skill.rs
// ├── crates/jcode-tui/src/tui/keybind.rs
// ├── crates/jcode-tui/src/tui/terminal_events.rs
// ├── external: anyhow [runtime]
// ├── external: crossterm [runtime]
// ├── external: futures [runtime]
// ├── external: ratatui [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/prelude.rs
// └── crates/jcode-tui/src/tui/app.rs
pub(super) use crate::bus::{Bus, BusEvent, LoginCompleted, ToolEvent, ToolStatus};
pub(super) use crate::compaction::CompactionEvent;
pub(super) use crate::config::config;
pub(super) use crate::id;
pub(super) use crate::mcp::McpManager;
pub(super) use crate::message::{
    ContentBlock, Message, Role, StreamEvent, TOOL_OUTPUT_MISSING_TEXT, ToolCall, ToolDefinition,
};
pub(super) use crate::provider::Provider;
pub(super) use crate::runtime_memory_log::RuntimeMemoryLogController;
pub(super) use crate::session::{Session, StoredMessage};
pub(super) use crate::skill::SkillRegistry;
pub(super) use crate::tool::selfdev::ReloadContext;
pub(super) use crate::tool::{Registry, ToolContext};
pub(super) use crate::tui::keybind::{
    CenteredToggleKeys, ModelSwitchKeys, OptionalBinding, ScrollKeys, WorkspaceNavigationKeys,
};
pub(super) use crate::tui::terminal_events::EventStream;
pub(super) use anyhow::Result;
pub(super) use crossterm::event::{
    Event, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
pub(super) use futures::StreamExt;
pub(super) use ratatui::DefaultTerminal;
pub(super) use std::cell::RefCell;
pub(super) use std::collections::HashSet;
pub(super) use std::hash::{Hash, Hasher};
pub(super) use std::path::PathBuf;
pub(super) use std::sync::atomic::AtomicBool;
pub(super) use std::sync::{Arc, mpsc};
pub(super) use std::time::{Duration, Instant};
pub(super) use tokio::sync::RwLock;
