// Purpose: Describe configured and built-in chords in dispatch order.
// Invariants: Give configured bindings priority and describe alternate Enter according to queue mode.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/hotkey_feedback/registry.rs
// ├── crates/jcode-tui-core/src/keybind.rs
// ├── crates/jcode-tui/src/tui/keybind.rs
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/hotkey_feedback/registry.rs
// ├── crates/jcode-tui/src/tui/app/hotkey_feedback.rs
// └── crates/jcode-tui/src/tui/app/hotkey_feedback/tests.rs
use super::*;

/// A chord jcode responds to, with a human description of what it does.
#[derive(Debug, Clone)]
pub(in crate::tui::app) struct KnownHotkey {
    pub binding: KeyBinding,
    /// Stable persistence id for familiarity tracking.
    pub action: &'static str,
    /// Imperative phrase, e.g. "toggle scroll bookmark".
    pub description: &'static str,
    /// Quiet chords never surface rare-use feedback (interrupt, paste, ...).
    pub quiet: bool,
}

impl KnownHotkey {
    pub(super) fn new(
        binding: KeyBinding,
        action: &'static str,
        description: &'static str,
    ) -> Self {
        Self {
            binding,
            action,
            description,
            quiet: false,
        }
    }

    pub(super) fn quiet(
        binding: KeyBinding,
        action: &'static str,
        description: &'static str,
    ) -> Self {
        Self {
            binding,
            action,
            description,
            quiet: true,
        }
    }

    pub fn label(&self) -> String {
        format_binding(&self.binding)
    }
}

pub(super) fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyBinding {
    KeyBinding { code, modifiers }
}

pub(super) fn ctrl(c: char) -> KeyBinding {
    key(KeyCode::Char(c), KeyModifiers::CONTROL)
}

pub(super) fn alt(c: char) -> KeyBinding {
    key(KeyCode::Char(c), KeyModifiers::ALT)
}

/// Everything needed to enumerate the configured bindings, decoupled from
/// `App` so the registry is constructible in tests.
pub(in crate::tui::app) struct RegistryInputs<'a> {
    pub model_switch: &'a ModelSwitchKeys,
    pub effort: &'a EffortSwitchKeys,
    pub speed: &'a SpeedSwitchKeys,
    pub scroll: &'a ScrollKeys,
    pub centered: &'a CenteredToggleKeys,
    pub toggles: &'a ToggleKeys,
    pub workspace: &'a WorkspaceNavigationKeys,
    pub dictation: &'a OptionalBinding,
    pub new_terminal: &'a OptionalBinding,
    pub open_resume: &'a OptionalBinding,
    pub voice_input: &'a OptionalBinding,
    pub fallback_switch: &'a OptionalBinding,
    /// Workspace navigation only dispatches in remote/client mode.
    pub remote: bool,
    /// Alternate enter queues when `queue_mode` is off and interleaves when
    /// it is on, so its description depends on this.
    pub queue_mode: bool,
}

/// Mirrors `input::send_action`: with `queue_mode` off, Enter interleaves and
/// alternate enter queues; with it on, the roles swap.
pub(super) fn alternate_enter_description(queue_mode: bool) -> &'static str {
    if queue_mode {
        "send now, bypassing queue mode (/ and ! commands still queue)"
    } else {
        "queue this message or / ! command until the turn ends"
    }
}

/// Enumerate the known hotkeys in rough dispatch order (configured bindings
/// first, then built-ins), so `lookup` reports what would actually run.
pub(in crate::tui::app) fn build_registry(inputs: &RegistryInputs<'_>) -> Vec<KnownHotkey> {
    let mut out: Vec<KnownHotkey> = Vec::with_capacity(64);

    let mut push = |binding: Option<KeyBinding>, action: &'static str, desc: &'static str| {
        if let Some(binding) = binding {
            out.push(KnownHotkey::new(binding, action, desc));
        }
    };

    // Configured pane/mode toggles (pre-control shortcuts).
    push(
        inputs.toggles.auto_poke.binding().cloned(),
        "auto_poke_toggle",
        "toggle auto-poke",
    );
    push(
        inputs.toggles.copy_selection.binding().cloned(),
        "copy_selection_toggle",
        "toggle copy/selection mode",
    );
    push(
        inputs.toggles.side_panel.binding().cloned(),
        "side_panel_toggle",
        "cycle the side panel (split, fullscreen, hidden)",
    );
    push(
        inputs.toggles.diagram_pane.binding().cloned(),
        "diagram_pane_toggle",
        "move the diagram pane (side/top)",
    );
    push(
        inputs.toggles.diagram_pane_visibility.binding().cloned(),
        "diagram_pane_visibility_toggle",
        "show/hide the diagram pane",
    );
    push(
        inputs.toggles.typing_scroll_lock.binding().cloned(),
        "typing_scroll_lock_toggle",
        "toggle typing scroll lock",
    );
    push(
        inputs.toggles.diff_mode_cycle.binding().cloned(),
        "diff_mode_cycle",
        "cycle the diff display mode",
    );
    push(
        inputs.toggles.commit_log.binding().cloned(),
        "commit_log",
        "show the project commit log",
    );
    push(
        inputs.toggles.info_widget.binding().cloned(),
        "info_widget_toggle",
        "toggle the info widget",
    );
    push(
        inputs.toggles.todo_card.binding().cloned(),
        "todo_card_toggle",
        "show/dismiss the inline todo card",
    );
    push(
        inputs.toggles.swarm_panel_focus.binding().cloned(),
        "swarm_panel_focus",
        "focus the swarm panel",
    );
    push(
        inputs.dictation.binding.clone(),
        "dictation",
        "start or stop dictation",
    );
    push(
        inputs.new_terminal.binding.clone(),
        "new_terminal",
        "open a fresh session in a new terminal",
    );
    push(
        inputs.open_resume.binding.clone(),
        "open_resume",
        "open the session picker",
    );
    push(
        inputs.voice_input.binding.clone(),
        "voice_input",
        "start or stop voice input",
    );
    // Context-armed accept key (fallback offer / update merge). Quiet: it only
    // acts when an offer is on screen, which already explains itself.
    // Pushed directly (not via `push`), so re-create the closure afterwards to
    // keep the borrow checker happy about the interleaved direct `out` access.
    if let Some(binding) = inputs.fallback_switch.binding.clone() {
        out.push(KnownHotkey::quiet(
            binding,
            "fallback_switch",
            "accept the on-screen fallback/merge offer",
        ));
    }
    let mut push = |binding: Option<KeyBinding>, action: &'static str, desc: &'static str| {
        if let Some(binding) = binding {
            out.push(KnownHotkey::new(binding, action, desc));
        }
    };
    push(
        Some(inputs.model_switch.next.clone()),
        "model_switch_next",
        "switch to the next model",
    );
    push(
        inputs.model_switch.prev.clone(),
        "model_switch_prev",
        "switch to the previous model",
    );
    push(
        Some(inputs.effort.increase.clone()),
        "effort_increase",
        "raise reasoning effort",
    );
    push(
        Some(inputs.effort.decrease.clone()),
        "effort_decrease",
        "lower reasoning effort",
    );
    push(
        inputs.speed.increase.clone(),
        "speed_increase",
        "raise speed tier (Standard -> Fast -> Ultrafast)",
    );
    push(
        inputs.speed.decrease.clone(),
        "speed_decrease",
        "lower speed tier",
    );
    push(
        inputs.centered.toggle.clone(),
        "centered_toggle",
        "toggle centered layout",
    );

    if inputs.remote {
        for binding in &inputs.workspace.left {
            push(
                Some(binding.clone()),
                "workspace_left",
                "focus the workspace to the left",
            );
        }
        for binding in &inputs.workspace.down {
            push(
                Some(binding.clone()),
                "workspace_down",
                "focus the workspace below",
            );
        }
        for binding in &inputs.workspace.up {
            push(
                Some(binding.clone()),
                "workspace_up",
                "focus the workspace above",
            );
        }
        for binding in &inputs.workspace.right {
            push(
                Some(binding.clone()),
                "workspace_right",
                "focus the workspace to the right",
            );
        }
    }

    // Configured scroll / prompt navigation.
    push(
        Some(inputs.scroll.up.clone()),
        "scroll_up",
        "scroll the chat up",
    );
    push(
        Some(inputs.scroll.down.clone()),
        "scroll_down",
        "scroll the chat down",
    );
    push(
        inputs.scroll.up_fallback.clone(),
        "scroll_up",
        "scroll the chat up",
    );
    push(
        inputs.scroll.down_fallback.clone(),
        "scroll_down",
        "scroll the chat down",
    );
    push(
        Some(inputs.scroll.page_up.clone()),
        "scroll_page_up",
        "scroll the chat up a page",
    );
    push(
        Some(inputs.scroll.page_down.clone()),
        "scroll_page_down",
        "scroll the chat down a page",
    );
    push(
        Some(inputs.scroll.prompt_up.clone()),
        "prompt_jump_up",
        "jump to the previous prompt",
    );
    push(
        Some(inputs.scroll.prompt_down.clone()),
        "prompt_jump_down",
        "jump to the next prompt",
    );
    push(
        Some(inputs.scroll.bookmark.clone()),
        "scroll_bookmark",
        "toggle the scroll bookmark",
    );
    for binding in &inputs.scroll.to_bottom {
        push(
            Some(binding.clone()),
            "scroll_to_bottom",
            "jump to the bottom of the chat",
        );
    }
    out.push(KnownHotkey::new(
        ctrl('l'),
        "clear_screen",
        "clear the screen; history stays in scrollback",
    ));
    out.push(KnownHotkey::new(
        key(KeyCode::Char('l'), KeyModifiers::SUPER),
        "clear_screen",
        "clear the screen; history stays in scrollback",
    ));

    // Built-in readline-style editing chords.
    out.push(KnownHotkey::new(
        ctrl('a'),
        "input_home",
        "jump to the start of the input",
    ));
    out.push(KnownHotkey::new(
        ctrl('e'),
        "input_end",
        "jump to the end of the input",
    ));
    out.push(KnownHotkey::new(
        ctrl('b'),
        "word_back",
        "move back one word",
    ));
    out.push(KnownHotkey::new(
        ctrl('f'),
        "word_forward",
        "move forward one word",
    ));
    out.push(KnownHotkey::new(
        ctrl('u'),
        "kill_to_start",
        "delete to the start of the input",
    ));
    out.push(KnownHotkey::new(
        ctrl('w'),
        "delete_word_back",
        "delete the previous word",
    ));
    out.push(KnownHotkey::new(ctrl('z'), "input_undo", "undo input edit"));
    out.push(KnownHotkey::new(
        ctrl('x'),
        "cut_input_line",
        "cut the input line to the clipboard",
    ));
    out.push(KnownHotkey::new(
        ctrl('s'),
        "input_stash",
        "stash or restore the input draft",
    ));
    out.push(KnownHotkey::new(
        ctrl('t'),
        "queue_mode_toggle",
        "toggle queue mode",
    ));
    out.push(KnownHotkey::quiet(
        ctrl('v'),
        "paste",
        "paste from the clipboard",
    ));
    out.push(KnownHotkey::quiet(
        ctrl('c'),
        "interrupt",
        "interrupt (or quit when idle)",
    ));
    out.push(KnownHotkey::quiet(
        ctrl('d'),
        "interrupt",
        "interrupt (or quit when idle)",
    ));
    out.push(KnownHotkey::new(
        ctrl('r'),
        "history_search",
        "search this session's prompt history",
    ));
    let alternate_enter_desc = alternate_enter_description(inputs.queue_mode);
    out.push(KnownHotkey::new(
        key(KeyCode::Enter, KeyModifiers::CONTROL),
        "alternate_enter",
        alternate_enter_desc,
    ));
    out.push(KnownHotkey::new(
        key(KeyCode::Enter, KeyModifiers::SUPER),
        "alternate_enter",
        alternate_enter_desc,
    ));
    out.push(KnownHotkey::quiet(
        key(KeyCode::Enter, KeyModifiers::SHIFT),
        "newline",
        "insert a newline",
    ));
    out.push(KnownHotkey::quiet(
        key(KeyCode::Enter, KeyModifiers::ALT),
        "newline",
        "insert a newline",
    ));
    out.push(KnownHotkey::new(
        key(KeyCode::Up, KeyModifiers::CONTROL),
        "prompt_recall",
        "recall queued prompt / prompt history",
    ));
    out.push(KnownHotkey::quiet(
        key(KeyCode::Down, KeyModifiers::CONTROL),
        "prompt_recall",
        "walk prompt history forward",
    ));
    out.push(KnownHotkey::new(
        // Registered as Shift+Tab: `matches` normalizes BackTab to the same
        // chord, and the label formats as "Shift+Tab" instead of "Key".
        key(KeyCode::Tab, KeyModifiers::SHIFT),
        "model_favorite_cycle",
        "cycle favorite models",
    ));
    out.push(KnownHotkey::new(
        key(KeyCode::Char(' '), KeyModifiers::ALT),
        "route_new_session",
        "route the next prompt to a new session",
    ));
    out.push(KnownHotkey::new(
        key(KeyCode::Char(' '), KeyModifiers::SUPER),
        "route_new_session",
        "route the next prompt to a new session",
    ));
    for c in ['1', '2', '3', '4'] {
        out.push(KnownHotkey::new(
            ctrl(c),
            "side_panel_ratio",
            "resize the side panel",
        ));
    }
    for c in ['5', '6', '7', '8', '9'] {
        out.push(KnownHotkey::new(
            ctrl(c),
            "prompt_rank_jump",
            "jump to a recent prompt",
        ));
    }
    out.push(KnownHotkey::new(
        alt('b'),
        "word_back",
        "move back one word",
    ));
    out.push(KnownHotkey::new(
        alt('f'),
        "word_forward",
        "move forward one word",
    ));
    out.push(KnownHotkey::new(
        alt('d'),
        "delete_word_forward",
        "delete the next word",
    ));
    out.push(KnownHotkey::new(
        key(KeyCode::Backspace, KeyModifiers::ALT),
        "delete_word_back",
        "delete the previous word",
    ));

    out
}
