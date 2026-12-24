// Purpose: Classify tools and workflows, track project languages and derive feedback, test-run and MCP labels.
// Invariants: Require a prompt and no tracked work for chat-only sessions. Strip unwanted feedback controls and limit trimmed feedback to 2000 characters.
// Outbound module/file tree:
// crates/jcode-usage-types/src/telemetry.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-usage-types/src/telemetry.rs
// ├── crates/jcode-usage-types/src/lib.rs
// └── crates/jcode-usage-types/src/telemetry_helper_tests.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TelemetryToolCategory {
    ReadSearch,
    Write,
    Shell,
    Web,
    Memory,
    Subagent,
    Swarm,
    Email,
    SidePanel,
    Goal,
    Todo,
    Mcp,
    Other,
}

pub fn classify_telemetry_tool_category(name: &str) -> TelemetryToolCategory {
    match name {
        "read"
        | "glob"
        | "grep"
        | "agentgrep"
        | "ls"
        | "conversation_search"
        | "session_search" => TelemetryToolCategory::ReadSearch,
        "write" | "edit" | "multiedit" | "patch" | "apply_patch" | "replace" => {
            TelemetryToolCategory::Write
        }
        "bash" | "bg" | "schedule" => TelemetryToolCategory::Shell,
        "webfetch" | "websearch" | "codesearch" | "open" => TelemetryToolCategory::Web,
        "memory" => TelemetryToolCategory::Memory,
        "subagent" => TelemetryToolCategory::Subagent,
        "swarm" | "communicate" => TelemetryToolCategory::Swarm,
        "gmail" => TelemetryToolCategory::Email,
        "side_panel" | "panel" => TelemetryToolCategory::SidePanel,
        "initiative" => TelemetryToolCategory::Goal,
        "todo" | "todowrite" | "todo_write" | "todoread" | "todo_read" => {
            TelemetryToolCategory::Todo
        }
        "mcp" => TelemetryToolCategory::Mcp,
        other if other.starts_with("mcp__") => TelemetryToolCategory::Mcp,
        _ => TelemetryToolCategory::Other,
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TelemetryWorkflowCounts {
    pub had_user_prompt: bool,
    pub file_write_calls: u32,
    pub tests_run: u32,
    pub tests_passed: u32,
    pub feature_web_used: bool,
    pub feature_background_used: bool,
    pub feature_subagent_used: bool,
    pub feature_swarm_used: bool,
    pub tool_cat_write: u32,
    pub tool_cat_web: u32,
    pub tool_cat_subagent: u32,
    pub tool_cat_swarm: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TelemetryWorkflowFlags {
    pub chat_only: bool,
    pub coding_used: bool,
    pub research_used: bool,
    pub tests_used: bool,
    pub background_used: bool,
    pub subagent_used: bool,
    pub swarm_used: bool,
}

pub fn telemetry_workflow_flags_from_counts(
    counts: TelemetryWorkflowCounts,
) -> TelemetryWorkflowFlags {
    let coding_used = counts.file_write_calls > 0 || counts.tool_cat_write > 0;
    let research_used = counts.feature_web_used || counts.tool_cat_web > 0;
    let tests_used = counts.tests_run > 0 || counts.tests_passed > 0;
    let background_used = counts.feature_background_used;
    let subagent_used = counts.feature_subagent_used || counts.tool_cat_subagent > 0;
    let swarm_used = counts.feature_swarm_used || counts.tool_cat_swarm > 0;
    let chat_only = counts.had_user_prompt
        && !coding_used
        && !research_used
        && !tests_used
        && !background_used
        && !subagent_used
        && !swarm_used;
    TelemetryWorkflowFlags {
        chat_only,
        coding_used,
        research_used,
        tests_used,
        background_used,
        subagent_used,
        swarm_used,
    }
}

#[derive(Debug, Clone, Copy)]
pub enum SessionEndReason {
    NormalExit,
    Panic,
    Signal,
    Disconnect,
    Reload,
    /// A new session replaced this one in-process without an explicit close.
    Superseded,
    Unknown,
}

impl SessionEndReason {
    pub fn as_str(self) -> &'static str {
        match self {
            SessionEndReason::NormalExit => "normal_exit",
            SessionEndReason::Panic => "panic",
            SessionEndReason::Signal => "signal",
            SessionEndReason::Disconnect => "disconnect",
            SessionEndReason::Reload => "reload",
            SessionEndReason::Superseded => "superseded",
            SessionEndReason::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum ErrorCategory {
    ProviderTimeout,
    AuthFailed,
    ToolError,
    McpError,
    RateLimited,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TelemetryProjectProfile {
    pub repo_present: bool,
    pub lang_rust: bool,
    pub lang_js_ts: bool,
    pub lang_python: bool,
    pub lang_go: bool,
    pub lang_markdown: bool,
}

impl TelemetryProjectProfile {
    pub fn mixed(&self) -> bool {
        [
            self.lang_rust,
            self.lang_js_ts,
            self.lang_python,
            self.lang_go,
            self.lang_markdown,
        ]
        .into_iter()
        .filter(|value| *value)
        .count()
            > 1
    }

    pub fn note_extension(&mut self, extension: &str) {
        match extension {
            "rs" => self.lang_rust = true,
            "js" | "jsx" | "ts" | "tsx" => self.lang_js_ts = true,
            "py" => self.lang_python = true,
            "go" => self.lang_go = true,
            "md" | "mdx" => self.lang_markdown = true,
            _ => {}
        }
    }
}

pub fn sanitize_feedback_text(value: &str) -> String {
    value
        .chars()
        .filter(|ch| !ch.is_control() || matches!(ch, '\n' | '\r' | '\t'))
        .collect::<String>()
        .trim()
        .chars()
        .take(2000)
        .collect()
}

pub fn sanitize_telemetry_label(value: &str) -> String {
    let mut cleaned = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' {
            if chars.next_if_eq(&'[').is_some() {
                for next in chars.by_ref() {
                    if ('@'..='~').contains(&next) {
                        break;
                    }
                }
            }
            continue;
        }
        if ch.is_control() {
            continue;
        }
        cleaned.push(ch);
    }
    cleaned.trim().to_string()
}

pub fn looks_like_telemetry_test_run(name: &str, input: &serde_json::Value) -> bool {
    let mut haystacks = Vec::new();
    haystacks.push(name.to_ascii_lowercase());

    if let Some(command) = input.get("command").and_then(serde_json::Value::as_str) {
        haystacks.push(command.to_ascii_lowercase());
    }
    if let Some(description) = input.get("description").and_then(serde_json::Value::as_str) {
        haystacks.push(description.to_ascii_lowercase());
    }
    if let Some(task) = input.get("task").and_then(serde_json::Value::as_str) {
        haystacks.push(task.to_ascii_lowercase());
    }

    haystacks.into_iter().any(|value| {
        value.contains("cargo test")
            || value.contains("npm test")
            || value.contains("pnpm test")
            || value.contains("pytest")
            || value.contains("jest")
            || value.contains("vitest")
            || value.contains("go test")
            || value.contains("rspec")
            || value.contains("bun test")
            || value.contains(" test")
    })
}

pub fn mcp_telemetry_server_name(name: &str, input: &serde_json::Value) -> Option<String> {
    if let Some(rest) = name.strip_prefix("mcp__") {
        return rest.split("__").next().map(|value| value.to_string());
    }
    if name == "mcp" {
        return input
            .get("server")
            .and_then(serde_json::Value::as_str)
            .map(sanitize_telemetry_label)
            .filter(|value| !value.is_empty());
    }
    None
}
