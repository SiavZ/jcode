// Purpose: Store each action ID with separate macOS and other-platform chords and their provenance.
// Invariants: Use the compiled platform for default_binding_or and distinguish unknown actions from explicitly disabled bindings.
// Outbound module/file tree:
// crates/jcode-config-types/src/keybindings/registry.rs
// └── none
// Inbound consuming file tree:
// crates/jcode-config-types/src/keybindings/registry.rs
// ├── crates/jcode-config-types/src/keybindings.rs
// └── crates/jcode-config-types/src/terminal.rs
/// Which platform family a default keybinding targets.
///
/// macOS terminals encode several modifier combinations differently from
/// Windows/Linux, so the two families get independent default lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeybindingPlatform {
    /// Apple platforms (macOS).
    MacOs,
    /// Windows, Linux, and other non-macOS platforms.
    Other,
}

impl KeybindingPlatform {
    /// The platform this binary was compiled for.
    pub const fn current() -> Self {
        if cfg!(target_os = "macos") {
            KeybindingPlatform::MacOs
        } else {
            KeybindingPlatform::Other
        }
    }

    /// The "opposite" platform family. Useful for asymmetry diagnostics.
    pub const fn counterpart(self) -> Self {
        match self {
            KeybindingPlatform::MacOs => KeybindingPlatform::Other,
            KeybindingPlatform::Other => KeybindingPlatform::MacOs,
        }
    }

    /// Human-readable label.
    pub const fn label(self) -> &'static str {
        match self {
            KeybindingPlatform::MacOs => "macOS",
            KeybindingPlatform::Other => "Windows/Linux",
        }
    }
}

/// How a default keybinding came to be chosen.
///
/// This is the distinction the validation layer cares about: an
/// auto-translation is *not* the same as an explicit decision that a binding is
/// the right default for a platform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeybindingProvenance {
    /// Explicitly chosen by a human developer for this platform.
    Dev,
    /// Chosen by an AI agent.
    Ai,
    /// Derived programmatically (e.g. auto-translated from the other platform's
    /// binding) rather than explicitly decided for this platform.
    Automatic,
}

impl KeybindingProvenance {
    /// Short label for diagnostics/UI.
    pub const fn label(self) -> &'static str {
        match self {
            KeybindingProvenance::Dev => "dev-chosen",
            KeybindingProvenance::Ai => "ai-chosen",
            KeybindingProvenance::Automatic => "automatic",
        }
    }

    /// Whether a human or AI explicitly decided on this binding for the
    /// platform (as opposed to it being auto-derived).
    pub const fn is_explicit(self) -> bool {
        matches!(self, KeybindingProvenance::Dev | KeybindingProvenance::Ai)
    }
}

/// A platform-specific default value plus how it was chosen.
#[derive(Debug, Clone, Copy)]
pub struct PlatformDefault {
    /// The default binding string (e.g. `"alt+h"`). Empty / `"none"` means the
    /// action has no default on this platform.
    pub binding: &'static str,
    /// How this default was chosen.
    pub provenance: KeybindingProvenance,
}

impl PlatformDefault {
    /// A default explicitly chosen by a developer.
    pub const fn dev(binding: &'static str) -> Self {
        Self {
            binding,
            provenance: KeybindingProvenance::Dev,
        }
    }

    /// A default chosen by an AI agent.
    pub const fn ai(binding: &'static str) -> Self {
        Self {
            binding,
            provenance: KeybindingProvenance::Ai,
        }
    }

    /// A default derived programmatically (e.g. auto-translated).
    pub const fn auto(binding: &'static str) -> Self {
        Self {
            binding,
            provenance: KeybindingProvenance::Automatic,
        }
    }

    /// An explicitly "no default on this platform" marker. Used to acknowledge
    /// that the asymmetry is intentional and silence the asymmetry warning.
    pub const fn unbound(provenance: KeybindingProvenance) -> Self {
        Self {
            binding: "",
            provenance,
        }
    }

    /// Whether this default actually binds anything.
    pub fn is_bound(&self) -> bool {
        is_bound_value(self.binding)
    }
}

/// One keybinding action and its defaults across platforms.
#[derive(Debug, Clone, Copy)]
pub struct KeybindingDefault {
    /// Stable identifier. Matches the corresponding `KeybindingsConfig` field.
    pub id: &'static str,
    /// Human-readable description of what the action does.
    pub description: &'static str,
    /// Default for macOS.
    pub macos: PlatformDefault,
    /// Default for Windows/Linux.
    pub other: PlatformDefault,
}

impl KeybindingDefault {
    /// The platform-specific default for `platform`.
    pub const fn platform(&self, platform: KeybindingPlatform) -> &PlatformDefault {
        match platform {
            KeybindingPlatform::MacOs => &self.macos,
            KeybindingPlatform::Other => &self.other,
        }
    }

    /// The default binding string for `platform`.
    pub const fn binding_for(&self, platform: KeybindingPlatform) -> &'static str {
        self.platform(platform).binding
    }
}

/// Returns `true` when `value` actually binds a key (non-empty and not an
/// explicit disable token).
pub fn is_bound_value(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return false;
    }
    !matches!(
        trimmed.to_ascii_lowercase().as_str(),
        "none" | "off" | "disabled"
    )
}

/// The single source of truth for default keybindings, per platform.
///
/// Baseline note: these bindings were historically a single shared list that a
/// developer chose to apply to every platform, so both columns start as
/// [`KeybindingProvenance::Dev`]. When you add a binding for only one platform,
/// set the counterpart to [`PlatformDefault::auto`] (auto-translated) or
/// [`PlatformDefault::unbound`]; the [`super::validate_keybinding_defaults`] check
/// layer will then warn you to confirm or fix it.
pub const KEYBINDING_DEFAULTS: &[KeybindingDefault] = &[
    KeybindingDefault {
        id: "scroll_up",
        description: "Scroll the transcript up one step",
        // Shift+J/K scroll incrementally; the un-shifted Ctrl+J/K move by prompt.
        macos: PlatformDefault::dev("ctrl+shift+k"),
        other: PlatformDefault::dev("ctrl+shift+k"),
    },
    KeybindingDefault {
        id: "scroll_down",
        description: "Scroll the transcript down one step",
        macos: PlatformDefault::dev("ctrl+shift+j"),
        other: PlatformDefault::dev("ctrl+shift+j"),
    },
    KeybindingDefault {
        id: "scroll_page_up",
        description: "Scroll the transcript up one page",
        macos: PlatformDefault::dev("alt+u"),
        other: PlatformDefault::dev("alt+u"),
    },
    KeybindingDefault {
        id: "scroll_page_down",
        description: "Scroll the transcript down one page",
        macos: PlatformDefault::dev("alt+d"),
        other: PlatformDefault::dev("alt+d"),
    },
    KeybindingDefault {
        id: "model_switch_next",
        description: "Switch to the next model",
        macos: PlatformDefault::dev("ctrl+tab"),
        other: PlatformDefault::dev("ctrl+tab"),
    },
    KeybindingDefault {
        id: "model_switch_prev",
        description: "Switch to the previous model",
        macos: PlatformDefault::dev("ctrl+shift+tab"),
        other: PlatformDefault::dev("ctrl+shift+tab"),
    },
    KeybindingDefault {
        id: "fallback_switch",
        description: "Accept the post-error fallback offer (switch model/auth-method and resend)",
        macos: PlatformDefault::dev("ctrl+y"),
        other: PlatformDefault::dev("ctrl+y"),
    },
    KeybindingDefault {
        id: "effort_increase",
        description: "Increase reasoning effort",
        // macOS uses Cmd+Right so Option+Right stays free for word navigation.
        macos: PlatformDefault::dev("cmd+right"),
        other: PlatformDefault::dev("alt+right"),
    },
    KeybindingDefault {
        id: "effort_decrease",
        description: "Decrease reasoning effort",
        // macOS uses Cmd+Left so Option+Left stays free for word navigation.
        macos: PlatformDefault::dev("cmd+left"),
        other: PlatformDefault::dev("alt+left"),
    },
    KeybindingDefault {
        id: "speed_increase",
        description: "Increase speed tier (Standard -> Fast -> Ultrafast)",
        macos: PlatformDefault::dev("alt+up"),
        other: PlatformDefault::dev("alt+up"),
    },
    KeybindingDefault {
        id: "speed_decrease",
        description: "Decrease speed tier (Ultrafast -> Fast -> Standard)",
        macos: PlatformDefault::dev("alt+down"),
        other: PlatformDefault::dev("alt+down"),
    },
    KeybindingDefault {
        id: "centered_toggle",
        description: "Toggle centered mode",
        macos: PlatformDefault::dev("alt+c"),
        other: PlatformDefault::dev("alt+c"),
    },
    KeybindingDefault {
        id: "scroll_prompt_up",
        description: "Jump to the previous user prompt",
        // Ctrl+K moves by prompt; Ctrl+[ stays as an equivalent fallback. The
        // built-in prompt_jump handler also accepts Cmd/Option+K best-effort.
        macos: PlatformDefault::dev("ctrl+k"),
        other: PlatformDefault::dev("ctrl+k"),
    },
    KeybindingDefault {
        id: "scroll_prompt_down",
        description: "Jump to the next user prompt",
        macos: PlatformDefault::dev("ctrl+j"),
        other: PlatformDefault::dev("ctrl+j"),
    },
    KeybindingDefault {
        id: "scroll_bookmark",
        description: "Toggle the scroll bookmark",
        macos: PlatformDefault::dev("ctrl+g"),
        other: PlatformDefault::dev("ctrl+g"),
    },
    KeybindingDefault {
        id: "scroll_to_bottom",
        description: "Jump to the bottom of the chat and resume auto-follow",
        // Ctrl+End arrives as the xterm sequence CSI 1;5F in iTerm2, Kitty,
        // Ghostty and Terminal.app, which crossterm decodes as End+Ctrl.
        // Alt+Q is the alias for keyboards without End (laptops) and for
        // terminals that eat Ctrl+End. Alt+Shift+<letter> is reserved for the
        // copy badges, and every other free Alt+letter is taken.
        macos: PlatformDefault::dev("ctrl+end, alt+q"),
        other: PlatformDefault::dev("ctrl+end, alt+q"),
    },
    KeybindingDefault {
        id: "auto_poke_toggle",
        description: "Toggle auto-poke",
        macos: PlatformDefault::dev("ctrl+p"),
        other: PlatformDefault::dev("ctrl+p"),
    },
    KeybindingDefault {
        id: "scroll_up_fallback",
        description: "Optional fallback scroll-up binding",
        // Left unbound on every platform by default: on macOS Cmd+K is reserved
        // for prompt navigation.
        macos: PlatformDefault::unbound(KeybindingProvenance::Dev),
        other: PlatformDefault::unbound(KeybindingProvenance::Dev),
    },
    KeybindingDefault {
        id: "scroll_down_fallback",
        description: "Optional fallback scroll-down binding",
        macos: PlatformDefault::unbound(KeybindingProvenance::Dev),
        other: PlatformDefault::unbound(KeybindingProvenance::Dev),
    },
    KeybindingDefault {
        id: "workspace_left",
        description: "Move to the workspace on the left",
        macos: PlatformDefault::dev("alt+h"),
        other: PlatformDefault::dev("alt+h"),
    },
    KeybindingDefault {
        id: "workspace_down",
        description: "Move to the workspace below",
        macos: PlatformDefault::dev("alt+j"),
        other: PlatformDefault::dev("alt+j"),
    },
    KeybindingDefault {
        id: "workspace_up",
        description: "Move to the workspace above",
        macos: PlatformDefault::dev("alt+k"),
        other: PlatformDefault::dev("alt+k"),
    },
    KeybindingDefault {
        id: "workspace_right",
        description: "Move to the workspace on the right",
        macos: PlatformDefault::dev("alt+l"),
        other: PlatformDefault::dev("alt+l"),
    },
    KeybindingDefault {
        id: "new_terminal",
        description: "Spawn a fresh jcode session in a new terminal window",
        // Companion to the system-wide launch hotkey (Cmd+; / Alt+;): the
        // shifted variant spawns a new session from inside jcode, reusing the
        // current session's working directory. Note: many macOS terminals
        // intercept Cmd combos, so this only fires when the terminal forwards
        // the key to the TUI.
        macos: PlatformDefault::dev("cmd+shift+;"),
        other: PlatformDefault::dev("alt+shift+;"),
    },
    KeybindingDefault {
        id: "open_resume",
        description: "Open the /resume session picker",
        // Cmd+B is free in jcode on macOS. On Windows/Linux, Ctrl+R is already
        // taken by session recovery, so use Alt+R there.
        macos: PlatformDefault::dev("cmd+b"),
        other: PlatformDefault::dev("alt+r"),
    },
    KeybindingDefault {
        id: "voice_input",
        description: "Start or stop built-in voice input (Nari transcription)",
        // Ctrl+Space is unused in jcode. Alt/Cmd+Space already route the next
        // prompt to a new session.
        macos: PlatformDefault::dev("ctrl+space"),
        other: PlatformDefault::dev("ctrl+space"),
    },
];

/// Look up a keybinding action by id.
pub fn keybinding_default(id: &str) -> Option<&'static KeybindingDefault> {
    KEYBINDING_DEFAULTS.iter().find(|entry| entry.id == id)
}

/// The default binding string for `id` on `platform`, or `None` if `id` is not
/// a known action.
pub fn default_binding(id: &str, platform: KeybindingPlatform) -> Option<&'static str> {
    keybinding_default(id).map(|entry| entry.binding_for(platform))
}

/// The default binding string for `id` on the current platform, falling back to
/// `fallback` for unknown ids (which should never happen for real fields).
pub fn default_binding_or(id: &str, fallback: &'static str) -> String {
    default_binding(id, KeybindingPlatform::current())
        .unwrap_or(fallback)
        .to_string()
}
