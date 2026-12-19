// Purpose: Apply operator, keybinding, dictation, tool and display settings before worker and service overrides.
// Invariants: Respect explicit choices before frontend defaults and pass the same mutable configuration through each group in order.
// Outbound module/file tree:
// crates/jcode-base/src/config/env_overrides.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/config/env_overrides/agents.rs
// ├── crates/jcode-base/src/config/env_overrides/services.rs
// ├── crates/jcode-base/src/config/environment.rs
// ├── crates/jcode-base/src/config/tools.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-env/src/lib.rs
// └── external: toml [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/config/env_overrides.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/config_latex_tests.rs
// ├── crates/jcode-base/src/config_preference_tests.rs
// ├── crates/jcode-base/src/config_tests.rs
// ├── crates/jcode-base/src/config_tests/display.rs
// ├── crates/jcode-base/src/config_tests/hooks_and_tools.rs
// ├── crates/jcode-base/src/config_tests/persistence.rs
// ├── crates/jcode-base/src/config_tests/reload.rs
// └── crates/jcode-base/src/config_tests_additional_tests.rs
use super::environment::{parse_env_bool, parse_env_list};
use super::*;

mod agents;
mod services;

impl Config {
    /// Apply environment variable overrides
    #[expect(
        clippy::collapsible_if,
        reason = "Environment override parsing is intentionally explicit and grouped by config area"
    )]
    pub(crate) fn apply_env_overrides(&mut self) {
        if let Ok(endpoint) = jcode_env::var("JCODE_JARVIS_SPEECH_ENDPOINT") {
            // Preserve an explicitly empty value so endpoint validation fails
            // rather than silently changing the selected voice to eSpeak.
            self.jarvis.speech.endpoint = Some(endpoint);
        }
        if let Ok(value) = jcode_env::var("JCODE_BROWSER_HANDOFF") {
            self.tools.browser_handoff = value == "1" || value.eq_ignore_ascii_case("true");
        }
        // Server/operator behavior
        if let Ok(v) = jcode_env::var("JCODE_WAKE_MODE")
            && let Some(parsed) = WakeMode::parse(&v)
        {
            self.server.wake_mode = parsed;
        }

        // Keybindings
        if let Ok(v) = jcode_env::var("JCODE_SCROLL_UP_KEY") {
            self.keybindings.scroll_up = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_SCROLL_DOWN_KEY") {
            self.keybindings.scroll_down = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_SCROLL_PAGE_UP_KEY") {
            self.keybindings.scroll_page_up = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_SCROLL_PAGE_DOWN_KEY") {
            self.keybindings.scroll_page_down = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_MODEL_SWITCH_KEY") {
            self.keybindings.model_switch_next = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_MODEL_SWITCH_PREV_KEY") {
            self.keybindings.model_switch_prev = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_EFFORT_INCREASE_KEY") {
            self.keybindings.effort_increase = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_EFFORT_DECREASE_KEY") {
            self.keybindings.effort_decrease = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_SPEED_INCREASE_KEY") {
            self.keybindings.speed_increase = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_SPEED_DECREASE_KEY") {
            self.keybindings.speed_decrease = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_CENTERED_TOGGLE_KEY") {
            self.keybindings.centered_toggle = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_SCROLL_PROMPT_UP_KEY") {
            self.keybindings.scroll_prompt_up = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_SCROLL_PROMPT_DOWN_KEY") {
            self.keybindings.scroll_prompt_down = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_SCROLL_BOOKMARK_KEY") {
            self.keybindings.scroll_bookmark = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_SCROLL_TO_BOTTOM_KEY") {
            self.keybindings.scroll_to_bottom = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_SCROLL_UP_FALLBACK_KEY") {
            self.keybindings.scroll_up_fallback = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_SCROLL_DOWN_FALLBACK_KEY") {
            self.keybindings.scroll_down_fallback = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_WORKSPACE_LEFT_KEY") {
            self.keybindings.workspace_left = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_WORKSPACE_DOWN_KEY") {
            self.keybindings.workspace_down = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_WORKSPACE_UP_KEY") {
            self.keybindings.workspace_up = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_WORKSPACE_RIGHT_KEY") {
            self.keybindings.workspace_right = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_SIDE_PANEL_TOGGLE_KEY") {
            self.keybindings.side_panel_toggle = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_COPY_SELECTION_TOGGLE_KEY") {
            self.keybindings.copy_selection_toggle = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_DIAGRAM_PANE_TOGGLE_KEY") {
            self.keybindings.diagram_pane_toggle = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_DIAGRAM_PANE_VISIBILITY_TOGGLE_KEY") {
            self.keybindings.diagram_pane_visibility_toggle = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_TYPING_SCROLL_LOCK_TOGGLE_KEY") {
            self.keybindings.typing_scroll_lock_toggle = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_DIFF_MODE_CYCLE_KEY") {
            self.keybindings.diff_mode_cycle = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_COMMIT_LOG_KEY") {
            self.keybindings.commit_log = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_INFO_WIDGET_TOGGLE_KEY") {
            self.keybindings.info_widget_toggle = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_NEW_TERMINAL_KEY") {
            self.keybindings.new_terminal = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_VOICE_INPUT_KEY") {
            self.keybindings.voice_input = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_DICTATION_RECORDER") {
            self.dictation.recorder = v;
        }

        // Dictation
        if let Ok(v) = jcode_env::var("JCODE_DICTATION_COMMAND") {
            self.dictation.command = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_DICTATION_MODE")
            && let Ok(mode) = toml::from_str::<crate::protocol::TranscriptMode>(&format!(
                "\"{}\"",
                v.trim().to_ascii_lowercase()
            ))
        {
            self.dictation.mode = mode;
        }
        if let Ok(v) = jcode_env::var("JCODE_DICTATION_KEY") {
            self.dictation.key = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_DICTATION_TIMEOUT_SECS")
            && let Ok(parsed) = v.trim().parse::<u64>()
        {
            self.dictation.timeout_secs = parsed;
        }

        // Tools
        if let Ok(v) = jcode_env::var("JCODE_TOOL_PROFILE") {
            self.tools.profile = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_TOOLS") {
            self.tools.enabled = parse_env_list(&v);
        }
        if let Ok(v) = jcode_env::var("JCODE_DISABLED_TOOLS") {
            self.tools.disabled = parse_env_list(&v);
        }
        if let Ok(v) = jcode_env::var("JCODE_DISABLE_BASE_TOOLS")
            && let Some(parsed) = parse_env_bool(&v)
        {
            self.tools.disable_base_tools = parsed;
        }
        if let Ok(v) = jcode_env::var("JCODE_MCP_TOOLS")
            && let Some(mode) = crate::config::McpToolsMode::parse(&v)
        {
            self.tools.mcp_tools = mode;
        }
        if let Ok(v) = jcode_env::var("JCODE_MCP_TOOLS_TOKEN_THRESHOLD")
            && let Ok(parsed) = v.trim().parse::<usize>()
        {
            self.tools.mcp_tools_token_threshold = parsed;
        }
        if let Ok(v) = jcode_env::var("JCODE_CODEMODE")
            && let Some(parsed) = parse_env_bool(&v)
        {
            self.tools.codemode = parsed;
        }

        // ACP adapter
        if let Ok(v) = jcode_env::var("JCODE_ACP_PROFILE") {
            let trimmed = v.trim().to_ascii_lowercase();
            if matches!(trimmed.as_str(), "standard" | "extended" | "full") {
                self.acp.profile = trimmed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_ACP_TOOL_PROFILE") {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                self.acp.tool_profile = trimmed.to_string();
            }
        }

        // Display
        if let Ok(v) = jcode_env::var("JCODE_DIFF_MODE") {
            match v.to_lowercase().as_str() {
                "off" | "none" | "0" | "false" => self.display.diff_mode = DiffDisplayMode::Off,
                "inline" | "on" | "1" | "true" => self.display.diff_mode = DiffDisplayMode::Inline,
                "full-inline" | "full_inline" | "fullinline" | "inline-full" | "inline_full"
                | "inlinefull" | "full" => {
                    self.display.diff_mode = DiffDisplayMode::FullInline;
                }
                "file" => self.display.diff_mode = DiffDisplayMode::File,
                _ => {}
            }
        } else if let Ok(v) = jcode_env::var("JCODE_SHOW_DIFFS")
            && let Some(parsed) = parse_env_bool(&v)
        {
            self.display.diff_mode = if parsed {
                DiffDisplayMode::Inline
            } else {
                DiffDisplayMode::Off
            };
        }
        if let Ok(v) = jcode_env::var("JCODE_PIN_IMAGES")
            && let Some(parsed) = parse_env_bool(&v)
        {
            self.display.pin_images = parsed;
        }
        if let Ok(v) = jcode_env::var("JCODE_PIN_TODOS")
            && let Some(parsed) = parse_env_bool(&v)
        {
            self.display.pin_todos = parsed;
        }
        if let Ok(v) = jcode_env::var("JCODE_DISPLAY_CENTERED") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.display.centered = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_QUEUE_MODE") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.display.queue_mode = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_AUTO_SERVER_RELOAD") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.display.auto_server_reload = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_MOUSE_CAPTURE") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.display.mouse_capture = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_DEBUG_SOCKET") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.display.debug_socket = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_NO_EMOJI")
            && let Some(parsed) = parse_env_bool(&v)
        {
            self.display.emoji = !parsed;
        }
        if let Ok(v) = jcode_env::var("JCODE_SHOW_THINKING") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.display.show_thinking = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_REASONING_DISPLAY") {
            if let Some(mode) = crate::config::ReasoningDisplayMode::parse(&v) {
                self.display.set_reasoning_display(mode);
            }
        }
        // A front-end default, applied only when the user has not made an
        // explicit choice. The desktop uses this so its transcript shows live
        // thinking out of the box without silently overriding config.
        if !self.display.has_explicit_reasoning_display()
            && let Ok(v) = jcode_env::var("JCODE_DEFAULT_REASONING_DISPLAY")
            && let Some(mode) = crate::config::ReasoningDisplayMode::parse(&v)
        {
            self.display.set_reasoning_display(mode);
        }
        if let Ok(v) = jcode_env::var("JCODE_MARKDOWN_SPACING") {
            match v.trim().to_lowercase().as_str() {
                "compact" => self.display.markdown_spacing = MarkdownSpacingMode::Compact,
                "document" | "doc" => {
                    self.display.markdown_spacing = MarkdownSpacingMode::Document;
                }
                _ => {}
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_IDLE_ANIMATION") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.display.idle_animation = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_PROMPT_ENTRY_ANIMATION") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.display.prompt_entry_animation = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_DISABLED_ANIMATIONS") {
            self.display.disabled_animations = parse_env_list(&v);
        }
        if let Ok(v) = jcode_env::var("JCODE_ACTIVE_SESSIONS_MANAGER") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.display.active_sessions_manager = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_EXTERNAL_SESSIONS") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.display.external_sessions = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_RESUME_PROJECT_SCOPE") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.display.resume_project_scope = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_RESUME_TIME") {
            if let Some(parsed) = super::ResumeTimeMode::parse(&v) {
                self.display.resume_time = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_RESUME_OPEN_ELSEWHERE") {
            if let Some(parsed) = super::ResumeOpenElsewhere::parse(&v) {
                self.display.resume_open_elsewhere = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_PERFORMANCE") {
            let trimmed = v.trim().to_lowercase();
            if matches!(trimmed.as_str(), "auto" | "full" | "reduced" | "minimal") {
                self.display.performance = trimmed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_ANIMATION_FPS") {
            if let Ok(fps) = v.trim().parse::<u32>() {
                self.display.animation_fps = fps.clamp(1, 120);
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_REDRAW_FPS") {
            if let Ok(fps) = v.trim().parse::<u32>() {
                self.display.redraw_fps = fps.clamp(1, 120);
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_COPY_BADGE_ALT_LABEL") {
            self.display.copy_badge_alt_label = v;
        }
        if let Ok(v) = jcode_env::var("JCODE_COMPACT_NOTIFICATIONS") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.display.compact_notifications = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_SHOW_AGENTGREP_OUTPUT") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.display.show_agentgrep_output = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_SHOW_BASH_OUTPUT") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.display.show_bash_output = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_TOOL_CALL_DETAILS") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.display.tool_call_details = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_LATEX_RENDERING")
            && let Some(mode) = LatexRenderingMode::parse(&v)
        {
            self.display.latex_rendering = mode;
        }
        if let Ok(v) = jcode_env::var("JCODE_CHAT_NATIVE_SCROLLBAR") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.display.native_scrollbars.chat = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_SIDE_PANEL_NATIVE_SCROLLBAR") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.display.native_scrollbars.side_panel = parsed;
            }
        }

        self.apply_agent_overrides();
        self.apply_service_overrides();
    }
}
