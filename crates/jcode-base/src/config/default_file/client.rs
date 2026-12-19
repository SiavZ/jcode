// Purpose: Document cloud access, keybindings, speech, dictation and display settings for first launch.
// Invariants: Keep effort placeholders intact until platform substitution and leave optional color examples commented.
// Outbound module/file tree:
// crates/jcode-base/src/config/default_file/client.rs
// └── none
// Inbound consuming file tree:
// crates/jcode-base/src/config/default_file/client.rs
// └── crates/jcode-base/src/config/default_file.rs
pub(super) const TEMPLATE: &str = r##"# jcode configuration file
# Location: ~/.jcode/config.toml
#
# Environment variables override these settings.
# Run `/config` in jcode to see current settings.

[cloud]
# Scoped local resource access after handoff, in seconds (default: 24 hours).
# Set to 0 to disable. Disconnecting or switching sessions still revokes access.
local_access_seconds = 86400

[keybindings]
# Scroll keys (vim-style by default)
# Supports: ctrl, alt, shift modifiers + any key
# Examples: "ctrl+k", "alt+j", "ctrl+shift+up", "pageup"
scroll_up = "ctrl+k"
scroll_down = "ctrl+j"
scroll_page_up = "alt+u"
scroll_page_down = "alt+d"

# Model switching
model_switch_next = "ctrl+tab"
model_switch_prev = "ctrl+shift+tab"

# Reasoning effort switching (OpenAI models)
# Defaults: cmd+right / cmd+left on macOS, alt+right / alt+left elsewhere.
# Alt/Option+Left/Right move by word in the input box.
effort_increase = "@EFFORT_INCREASE@"
effort_decrease = "@EFFORT_DECREASE@"

# Speed tier switching: Standard -> Fast -> Ultrafast (OpenAI), Fast on/off elsewhere.
# Ctrl/Cmd+Up/Down still recall prompt history.
speed_increase = "alt+up"
speed_decrease = "alt+down"

# Centered mode toggle key
centered_toggle = "alt+c"

# Jump between user prompts
# Ctrl+1..4 resizes the pinned side panel to 25/50/75/100%.
# Ctrl+5..9 jumps by recency rank (5 = 5th most recent).
scroll_prompt_up = "ctrl+["
scroll_prompt_down = "ctrl+]"

# Scroll bookmark toggle (stash position, jump to bottom, press again to return)
scroll_bookmark = "ctrl+g"

# Jump to the bottom of the chat and resume auto-follow (also: click the
# "Jump to bottom" pill shown while scrolled up). Comma-separate aliases.
scroll_to_bottom = "ctrl+end, alt+q"

# Auto-poke toggle. Set "" to disable.
auto_poke_toggle = "ctrl+p"

# Optional fallback scroll bindings (useful on macOS terminals that forward Command)
# Leave unset by default; on macOS Cmd+K / Cmd+J move up / down by prompt instead.
scroll_up_fallback = ""
scroll_down_fallback = ""

# Workspace navigation (Niri-style)
# Comma-separate multiple bindings to add aliases.
workspace_left = "alt+h"
workspace_down = "alt+j"
workspace_up = "alt+k"
workspace_right = "alt+l"

# Pane / mode toggles
side_panel_toggle = "alt+m"
copy_selection_toggle = "alt+y"
diagram_pane_toggle = "alt+t"
diagram_pane_visibility_toggle = "alt+shift+m"
typing_scroll_lock_toggle = "alt+s"
# Cycle the diff display mode (unbound by default; /diff does the same).
diff_mode_cycle = ""
# Show the git commit log of the project you are in.
commit_log = "alt+g"
info_widget_toggle = "alt+i"
# Focus the inline swarm panel (list of agents this session manages). Press
# again to cycle agents. While focused: alt+↑/↓ select, alt+o pops the agent
# out to a new terminal, esc exits. Plain typing still goes to the chat input.
# Active only with agents.swarm_spawn_mode = "inline".
swarm_panel_focus = "alt+n"

# Spawn a fresh jcode session in a new terminal window, reusing the current
# session's working directory. Companion to the system-wide launch hotkeys.
# `jcode setup-hotkey` installs these three global launch hotkeys on macOS,
# Linux niri/Hyprland/sway/i3, and Windows. The Cmd modifier maps to Super on
# Linux and Alt on Windows. Windows also adds the physical Copilot key:
#   Cmd+;        new jcode in your home directory
#   Cmd+'        new jcode in your last project directory
#   Cmd+Shift+'  new jcode self-dev session (last jcode repo)
# Default: Cmd+Shift+; on macOS, Alt+Shift+; elsewhere. Set "" to disable.
# Note: some macOS terminals intercept Cmd combos; if so, pick another binding.
# new_terminal = "cmd+shift+;"

# Open the /resume session picker.
# Default: Cmd+B on macOS, Alt+R on Windows/Linux. Set "" to disable.
# open_resume = "cmd+b"

# Built-in voice input: press to record, press again to send the transcript.
# Esc cancels. Needs a Nari API key (NARI_API_KEY or ~/.config/jcode/nari.env).
# Default: Ctrl+Space. Set "" to disable.
# voice_input = "ctrl+space"

# /resume picker Enter behavior. Options: "current-terminal" or "new-terminal".
# By default Enter resumes in this terminal; Ctrl+Enter performs the alternate action.
session_picker_enter = "current-terminal"

[jarvis.speech]
# Optional external OpenAI-compatible speech endpoint used by `jcode --jarvis`.
# POST {model, voice, input, response_format: "wav"}; returns audio/wav.
# Model and voice installation belong to the service, never the Jcode repo.
# Overrides: JCODE_JARVIS_SPEECH_ENDPOINT. Omit endpoint to use local eSpeak.
# endpoint = "http://127.0.0.1:8765/v1/audio/speech"
# model = "piper-jarvis"
# voice = "jarvis"
# api_key_env = "MY_SPEECH_API_KEY"

# Experimental `jcode --jarvis-always-on` uses local voice detection, Nari,
# and a single-shot Jev request gate. Settings alone never open the microphone.
# [jarvis.listening]
# max_agent_turns_per_hour = 0 # 0 disables the agent-turn cap
# action_probability = 0.5  # 0.5..1; Fn tap sends recent speech without the gate
# trigger_sound = "/usr/share/sounds/freedesktop/stereo/message-new-instant.oga"  # "" = silent
# warm_nari = false  # keep one idle Nari connection ready (no audio sent while idle)

[dictation]
# External speech-to-text command.
# The command should record/transcribe speech and print the final transcript to stdout.
# You can include any tool-specific flags here too, for example a grammar target.
# Examples:
# command = "~/.local/bin/my-whisper-script"
# command = "~/.local/bin/my-whisper-script --grammar-target code"
command = ""

# How to apply the transcript inside jcode: insert|append|replace|send
mode = "send"

# Optional in-app hotkey to trigger dictation. Set to "off" to disable.
# Example: "alt+;"
key = "off"

# Max seconds to wait for the dictation command to finish (0 = no timeout)
timeout_secs = 90

# Extra names or terms to help built-in voice transcription recognize them.
# Jcode's own product names are always included.
# vocabulary = ["Kubernetes", "Alice Zhang"]

# Microphone recorder for built-in voice input (keybindings.voice_input).
# Empty auto-detects pw-record, parecord, arecord, rec (SoX), or ffmpeg.
# A custom command must print raw mono 16 kHz signed 16-bit little-endian PCM.
# recorder = "arecord -q -t raw -f S16_LE -r 16000 -c 1 -"

# Copilot-key push-to-talk in `jcode companion` (Linux). List keyboard evdev
# nodes to watch, e.g. ["/dev/input/by-id/usb-Foo-event-kbd"]. Holding the key
# while a Jcode terminal is focused sends the transcript to that session, even
# without Jcode Desktop. Empty falls back to the keyboards picked in Jcode
# Desktop ([desktop.voice] global_devices), and disables it if there are none.
# global_devices = []

# Show live voice input inside the input box: a waveform row above the prompt
# and the transcript streaming in as ghost text. false uses the status line.
# composer_preview = true

[display]
# Diff display mode: "off", "inline" (default), "full-inline", or "file"
diff_mode = "inline"

# Center all content by default (default: false)
centered = false

# Pin read images to a side pane (default: true)
pin_images = true

# Pin the full session todo list to the top of the chat transcript while it
# scrolls, like the sticky previous-prompt preview (default: false)
# pin_todos = true

# Where the info box (model, context, limits, KV cache, git) lives:
# "dock" (default) keeps it in a fixed column on the right of the chat that
# never moves while you scroll or a reply streams; the chat wraps beside it.
# "float" fits it into gaps between chat lines instead (it moves with the text).
# info_widget_layout = "dock"

# Queue mode: wait until assistant is done before sending next message
queue_mode = false

# Automatically reload the remote server when a newer server binary is detected (default: true)
auto_server_reload = true

# Capture mouse events (enables scroll wheel; disables terminal text selection)
mouse_capture = true

# Enable debug socket for external control/testing (default: false)
debug_socket = false

# Render emoji in terminal-facing TUI and CLI output (default: true).
# Set false here or set JCODE_NO_EMOJI=1 for ASCII fallbacks.
emoji = true

# Usage percentage wording: "left" (default) or "used".
usage_display = "left"

# Show thinking/reasoning content (default: true)
show_thinking = true

# How to display reasoning/thinking content: "off", "full", or "current".
#   off     - never show reasoning
#   full    - keep every reasoning trace in the transcript
#   current - show only the current turn's thinking (anchored in place while
#             reading, cleared on the next prompt and omitted on reload)
# When unset, falls back to show_thinking (true => full, false => off).
reasoning_display = "full"

# Markdown spacing style: "compact" (chat/TUI) or "document" (docs-like)
# markdown_spacing = "compact"

# Append destinations after Markdown link labels, e.g. label (https://example.com).
# Link labels remain visible and styled when disabled (default: false).
# show_link_urls = false

# LaTeX rendering: "none" (show source), "unicode" (terminal text), or "image" (typeset PNG, default).
# Image mode uses `latex` + `dvipng`, or `pdflatex` + `pdftocairo` as a fallback.
# When neither toolchain is available, formulas fall back to Unicode.
latex_rendering = "image"

# Show idle animation before first prompt (default: false)
idle_animation = false

# Briefly animate a user prompt line when it enters the viewport (default: true)
prompt_entry_animation = true

# Render swarm/file-activity notifications in a compact single-line form
# instead of the full multi-line card with diff preview (default: false)
# compact_notifications = false

# Show the full agentgrep tool output inline in the transcript instead of just
# the one-line summary (default: false). Useful when you want to read search
# results directly in the chat.
# show_agentgrep_output = false

# Show up to the last three non-empty lines of bash output beneath the tool
# summary (default: false).
# show_bash_output = false

# Show the dimmed technical detail (command, file path, args) next to the
# model-provided intent on tool rows (default: false). When false, tool rows
# with an intent show just the intent; rows without an intent still show the
# technical detail.
# tool_call_details = false

# Occasionally surface a "learn this keybinding" nudge (in a distinct color)
# when you keep doing something the slow way (e.g. /resume) instead of using
# its configured shortcut. Set false to disable all such hints (default: true).
# keybinding_hints = true

# Active sessions manager: pressing Left arrow on an empty input opens a
# picker scoped to live (open) sessions, showing which are still working on a
# response and which are ready for input (default: false). The /active
# command is always available regardless of this setting.
# active_sessions_manager = false

# Include transcripts from other agent CLIs (Claude Code, Codex, Pi, OpenCode,
# Cursor) in the session picker so they can be resumed or imported
# (default: true). Set false to list only jcode's own sessions.
# external_sessions = true

# Open /resume filtered to sessions from the current project (same directory,
# subdirectories, and sibling git worktrees) when that project has sessions
# (default: false). Resume is global by default. Press `s` to cycle filters.
# resume_project_scope = false

# Highlight just-closed sessions and put them first in Resume for this many
# seconds (default: 30). Set 0 to disable. Uses the final client socket closing,
# not the last message time. Reattaching clears it. Explicit detach/switch and
# server reload are excluded. Applies to local native sessions, including a
# disconnected SDK client, since the server cannot observe OS windows directly.
# resume_recent_close_seconds = 30

# What Resume does when the picked session is already open in another local
# jcode window (default: "off"). Linux only.
#   "off":     attach a second client, leave the other window alone
#   "move":    bring the existing window to the current workspace and focus it
#              (niri). Falls back to "replace" when the window cannot be moved.
#   "replace": resume as usual and close the other window's client
# resume_open_elsewhere = "off"

# Which time Resume shows as "x ago" and sorts by (default: "message").
#   "message":  newest message of any role (prompts, replies, tool results)
#   "activity": newest of the last message and the last open/resume
#   "opened":   last time the session was opened, resumed, or attached
#   "created":  when the session was created
# resume_time = "message"

# Disable specific animation variants by name.
# Examples: ["donut"] or ["donut", "orbit_rings"]
# Legacy aliases such as "three_rings" and "gyroscope" are still accepted.
# disabled_animations = []

# Performance tier: auto/full/reduced/minimal (default: auto)
# auto = detect system load, memory, terminal type, SSH, and apply extra caps for WSL/Windows Terminal
# full = all animations enabled
# reduced = skip idle animations, keep spinners
# minimal = disable all animations, slower redraw rate
# performance = "auto"

# Animation FPS (idle animation): 1-120 (default: 60)
# Runtime policy may cap this lower on slower environments such as WSL/Windows Terminal.
# animation_fps = 60

# Active redraw FPS (processing, streaming, spinners): 1-120 (default: 60)
# Runtime policy may cap this lower on slower environments such as WSL/Windows Terminal.
# redraw_fps = 60

# Label shown for the Alt/Option modifier in copy badges.
# Empty = auto ("⌥" on macOS, "Alt" elsewhere). Examples: "Option", "Alt", "⌥".
# copy_badge_alt_label = ""

# Color theme: "auto" (query the terminal background), "dark", or "light".
# Auto follows light/dark changes during the session (refreshes every 5 seconds).
# theme = "auto"

# Per-role color overrides. Every color the TUI renders is configurable: the
# named roles below are substituted directly, and the ad hoc shades individual
# widgets use follow whichever role they belong to.
#
# Easiest path: run `/colors generate #8ab4f8` to derive a whole harmonious
# palette from one color you like, then `/colors harmony` to score it and see
# exactly what to fix. `/colors` lists every role, and `/colors export` prints
# this section for you.
#
# The values below are the complete built-in default palette. Uncomment the
# section and edit any line to change that role.
#
# [display.colors]
# user = "#8ab4f8"
# ai = "#81c784"
# tool = "#787878"
# file_link = "#b4c8ff"
# dim = "#505050"
# accent = "#ba8bff"
# system = "#ffaadc"
# queued = "#ffc107"
# asap = "#6ed2ff"
# pending = "#8c8c8c"
# user_text = "#f5f5ff"
# user_bg = "#232832"
# ai_text = "#dcdcd7"
# header_icon = "#78d2e6"
# header_name = "#bed2eb"
# header_session = "#ffffff"
# success = "#64c864"
# warning = "#ffc864"
# error = "#ff6464"
# info = "#8cb4ff"
# border = "#64646e"
# selection_bg = "#3c3c50"

"##;
