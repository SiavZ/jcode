// Purpose: Document wake ownership, workers, terminal launch, hooks, background services and safety settings.
// Invariants: Retain the server and agent section boundaries and keep optional hook and relay examples inactive.
// Outbound module/file tree:
// crates/jcode-base/src/config/default_file/runtime.rs
// └── none
// Inbound consuming file tree:
// crates/jcode-base/src/config/default_file/runtime.rs
// └── crates/jcode-base/src/config/default_file.rs
pub(super) const TEMPLATE: &str = r##"[server]
# Who executes autonomous wake requests from background completion/stall,
# swarm await completion, and communication delivery.
# "internal" starts or interrupts turns in the daemon (default).
# "external" emits typed wake_requested events for an operator to handle and
# never starts a turn or injects into a running turn.
# Env override: JCODE_WAKE_MODE
wake_mode = "internal"

[agents]
# Swarm root settings and defaults for helper agents (workers, subagents, sidecars).
# All keys are optional; the values below are the built-in defaults.
#
# Default model for spawned swarm/subagent sessions.
# Leave unset (or "inherit"/"coordinator") so workers inherit the model of the
# session that spawned them. Set a concrete model to change the worker default.
# Env override: JCODE_SWARM_MODEL
# swarm_model = "inherit"
#
# Agent-selected worker models are disabled by default, even if an allowlist exists.
# Enable explicitly and list exact model/route strings to permit selection.
# A bare model does not authorize a provider-prefixed route (or vice versa).
swarm_model_selection = false
swarm_model_allowlist = []
# Example opt-in:
# swarm_model_selection = true
# swarm_model_allowlist = ["openai:gpt-5.5", "claude:claude-sonnet-4-6"]
#
# Reasoning effort for spawned swarm workers ("low", "medium", "high", ...).
# Unset inherits the parent effort. A CLI default stays unset. Without a parent, workers use "low".
# Env override: JCODE_SWARM_EFFORT
# swarm_effort = "low"
#
# Root model reasoning while /effort swarm is selected. Independent of worker
# swarm_effort. Supported levels: none|minimal|low|medium|high|xhigh|max.
# Unset/invalid = low. Providers map unsupported levels to their supported range.
# Env override: JCODE_SWARM_ROOT_EFFORT
swarm_root_effort = "low"
#
# How swarm-created agents are spawned:
#   "inline"   - in-process (no window), shown as a live gallery viewport in the coordinator (default)
#   "visible"  - open a headed terminal window (alias: "headed")
#   "headless" - create the worker in-process with no terminal window
#   "auto"     - try visible first, fall back to headless if no window can open
# The swarm tool's per-call `spawn_mode` overrides this when set.
# Env override: JCODE_SWARM_SPAWN_MODE
swarm_spawn_mode = "inline"
#
# Max live swarm worker agents in one swarm (RAM-safety budget for spawning).
# Completed/stopped workers free their slots. 0 disables this guard and leaves
# only the absolute per-swarm hard cap of 1000.
# Env override: JCODE_SWARM_MAX_CONCURRENT_AGENTS
swarm_max_concurrent_agents = 32
#
# Stalled-worker watchdog. A running worker with no streamed tokens, tool
# events, or task heartbeats for this many seconds (and no tool currently
# executing) is flagged as stalled in swarm status and its coordinator is
# notified once. 0 disables it. Set swarm_stall_nudge = true to also send the
# worker a short nudge message.
# Env overrides: JCODE_SWARM_STALL_AFTER_SECS, JCODE_SWARM_STALL_NUDGE
swarm_stall_after_secs = 600
# swarm_stall_nudge = false
#
# Recall uses Jev typed Decisions directly, without embeddings or a sidecar LLM.
# Provider values: auto, jcode, openrouter, typesafe, laya, aimlapi.
# auto prefers Jcode, then OpenRouter, TypeSafe, AI/ML API credentials.
# laya uses a local/self-hosted laya-serve (/v1/systemone, default http://127.0.0.1:8080,
# override via JCODE_LAYA_BASE_URL or LAYA_BASE_URL, optional LAYA_API_KEY in laya.env).
# Env override: JCODE_MEMORY_JEV_PROVIDER
# memory_jev_provider = "auto"
# Optional per-purpose Jev Decisions model overrides. Unset preserves the
# selected provider's existing model. Environment overrides take precedence.
# Env overrides: JCODE_MEMORY_JEV_MODEL, JCODE_BROWSER_JEV_MODEL, JCODE_VOICE_JEV_MODEL
# memory_jev_model = "typesafe/jev-1.14"
# browser_jev_model = "typesafe/jev-1.14"
# voice_jev_model = "typesafe/jev-1.14"
# Minimum relevance probability (0.8..=1.0). Invalid values fail closed.
# memory_jev_threshold = 0.8
# BYOK: OPENROUTER_API_KEY, TYPESAFE_API_KEY, or AIMLAPI_API_KEY.
# Jcode requires an eligible subscription and gateway memory_jev capability.
# With a Jcode login and an older gateway, explicitly select a BYOK provider.
# No fallback after entitlement, auth, billing, or network failure; no silent BYOK spend.
# Memories remain local; the query and candidate memories go to the selected provider.
# No keys? Local memory list/search/remember/forget still work.
#
# Optional text-generating extraction is separate from recall. Disable it to
# learn only through the main agent's explicit memory writes.
# (OpenAI defaults to gpt-5.6-luna with reasoning effort "none").
# Env overrides: JCODE_MEMORY_SIDECAR_ENABLED, JCODE_MEMORY_MODEL
# memory_sidecar_enabled = true
# memory_model = "gpt-5.6-luna"
# Legacy memory_rerank_* and memory_embedding_* settings are accepted for
# backwards compatibility, but have no effect on Jev recall.

[terminal]
# Without a hook, clients inside tmux automatically use a right-side pane.
# Set JCODE_TERMINAL to force a supported terminal emulator instead.
# External command that takes over headed session spawns (swarm agents,
# resume-in-new-terminal, self-dev windows, restart restores).
#
# When set, jcode runs `<spawn_hook> <jcode-binary> <args...>` instead of
# opening a terminal emulator itself. The hook receives JCODE_SPAWN_* env vars
# describing the spawn so multiplexers/wrappers can decide where it appears:
#   JCODE_SPAWN_KIND        - "swarm-agent", "resume", "selfdev", "restart", ...
#   JCODE_SPAWN_SESSION_ID  - session the window will run
#   JCODE_SPAWN_TITLE       - suggested window/tab title
#   JCODE_SPAWN_CWD         - session working directory (also the hook's cwd)
#   JCODE_SPAWN_PROGRAM     - jcode binary path
#   JCODE_SPAWN_COMMAND     - full shell-escaped command line
#   JCODE_SPAWN_SWARM_ID / JCODE_SPAWN_COORDINATOR_SESSION_ID (swarm spawns)
# If the hook fails to start, jcode falls back to built-in terminal detection.
# Env override: JCODE_SPAWN_HOOK (set empty to disable a config hook).
#
# Examples:
#   spawn_hook = "tmux new-window"                # tmux window per agent
#   spawn_hook = "kitty @ launch --type=tab --"   # kitty tab per agent
#   spawn_hook = "~/bin/jcode-spawn-router"       # custom placement script
# spawn_hook = ""
#
# External command used to focus/raise an existing session window, replacing
# the built-in wmctrl/xdotool title search. Receives JCODE_FOCUS_SESSION_ID
# and JCODE_FOCUS_TITLE env vars. Pair with spawn_hook so the program that
# placed the window also brings it to the front.
# Env override: JCODE_FOCUS_HOOK (set empty to disable a config hook).
#
# Example:
#   focus_hook = "~/bin/jcode-focus-router"
# focus_hook = ""
#
# macOS only: terminal that the Cmd+; launch hotkey and in-app session spawns
# open jcode into. One of: ghostty, iterm2, wezterm, warp, alacritty, vscode,
# terminal (Apple Terminal). Preferred over the legacy
# ~/.jcode/preferred_terminal.json file. After changing this, re-run
# `jcode setup-hotkey` so the generated launcher script (Cmd+;) picks it up.
# preferred = "ghostty"

[notifications]
# Desktop notifications for interactive sessions (macOS Notification Center /
# Linux notify-send). Separate from [safety], which covers ambient-mode
# ntfy/email/channel notifications.
#
# Notify when an agent turn finishes. Fires only for long turns and, by
# default, only while the terminal window is unfocused. The notification is a
# compact summary: session name, duration, todo progress, and a snippet of the
# final assistant message.
# turn_complete = true
# Minimum turn duration (seconds) before notifying (default: 120)
# turn_complete_min_secs = 120
# Lower threshold (seconds) when the session has todos, since todos indicate
# task-style work worth reporting sooner (default: 30)
# turn_complete_todo_min_secs = 30
# Only notify while the terminal window is unfocused (default: true)
# turn_complete_only_when_unfocused = true
# macOS Notification Center sound played on completion (e.g. "Glass", "Ping",
# "Hero"). Empty string disables the sound. Ignored on non-macOS. (default: "Glass")
# turn_complete_sound = "Glass"

[hooks]
# Synchronous tool-input transformers. Each receives the tool input JSON on
# stdin and may print replacement JSON on stdout. Failures and empty output
# retain the original input. Transformers run before pre_tool policy gates.
# pre_tool_transform = ["~/.jcode/plugins/rtk-transform"]
# pre_tool_transform_timeout_ms = 500
# Lifecycle hooks: external commands jcode runs at well-defined points so other
# programs can observe or gate agent behavior. Commands are parsed shell-style
# (quotes work) but executed directly, with JCODE_HOOK_* env vars describing
# the event:
#   JCODE_HOOK_EVENT       - "turn_start", "turn_end", "session_start",
#                            "session_end", "pre_tool", "post_tool"
#   JCODE_HOOK_SESSION_ID  - the session the event belongs to
#   JCODE_HOOK_CWD         - session working directory (also the hook's cwd)
#   JCODE_HOOK_PAYLOAD     - JSON mirror of all fields
# Hook processes get JCODE_HOOKS_DISABLED=1 so nested jcode calls don't recurse.
#
# All hooks except pre_tool are observers: detached, fire-and-forget, failures
# only logged. Env overrides: JCODE_HOOK_TURN_START, JCODE_HOOK_TURN_END,
# JCODE_HOOK_SESSION_START, JCODE_HOOK_SESSION_END, JCODE_HOOK_PRE_TOOL,
# JCODE_HOOK_POST_TOOL (set empty to disable a config hook).
#
# Runs when an agent turn begins, before the model starts generating and before
# the first pre_tool. Lets integrations detect the agent is working during the
# think/stream window before any tool call. Extra fields: JCODE_HOOK_MODEL,
# JCODE_HOOK_SOURCE ("chat"/"resume"/"ambient").
# turn_start = "~/bin/jcode-turn-start"
#
# Runs when an agent turn completes. Extra fields: JCODE_HOOK_STATUS
# ("ok"/"error"), JCODE_HOOK_DURATION_MS, JCODE_HOOK_MODEL,
# JCODE_HOOK_LAST_ASSISTANT_TEXT (first 4000 chars), JCODE_HOOK_ERROR.
# turn_end = "~/bin/jcode-turn-notify"
#
# Runs when a session becomes active. Extra: JCODE_HOOK_SOURCE
# ("create"/"attach"/"resume").
# session_start = ""
#
# Runs when a session closes normally. Extra: JCODE_HOOK_SOURCE ("close").
# session_end = ""
#
# Gate hook before every tool call. Receives JCODE_HOOK_TOOL_NAME and the tool
# input JSON on stdin (truncated copy in JCODE_HOOK_TOOL_INPUT). Exit 0 allows
# the call; exit 2 blocks it and stderr is shown to the model as the error;
# any other outcome (other exits, timeout, missing binary) fails open.
# pre_tool = "~/bin/jcode-tool-policy"
#
# Max milliseconds to wait for pre_tool before failing open (default: 5000).
# pre_tool_timeout_ms = 5000
#
# Runs after each tool call. Extra fields: JCODE_HOOK_TOOL_NAME,
# JCODE_HOOK_TOOL_CALL_ID, JCODE_HOOK_TOOL_INPUT (tool input JSON, 16 KB cap),
# JCODE_HOOK_TOUCHED_PATHS (newline-separated absolute paths),
# JCODE_HOOK_STATUS, JCODE_HOOK_DURATION_MS, JCODE_HOOK_OUTPUT_BYTES,
# JCODE_HOOK_ERROR.
# post_tool = ""
#
# Synchronous hook after each successful tool call. Same fields as post_tool,
# full tool input JSON on stdin. Anything it prints to stdout is appended to
# the tool result the model sees, so linters can report findings inline.
# post_tool_feedback = "~/bin/jcode-vale"
# post_tool_feedback_timeout_ms = 10000
# Worker observers run in the coordinator context, with SubagentStart/Stop JSON on stdin.
# swarm_member_start = "~/bin/jcode-worker-start"
# swarm_member_end = "~/bin/jcode-worker-end"

[ambient]
# Ambient mode: background agent that maintains your codebase
# Enable ambient mode (default: false)
enabled = false
# Provider override (default: auto-select based on available credentials)
# provider = "claude"
# Model override (default: provider's strongest)
# model = "claude-sonnet-4-20250514"
# Allow API key usage (default: false, only OAuth to avoid surprise costs)
allow_api_keys = false
# Daily token budget when using API keys (optional)
# api_daily_budget = 100000
# Minimum interval between cycles in minutes
min_interval_minutes = 5
# Maximum interval between cycles in minutes
max_interval_minutes = 120
# Pause ambient when user has active session
pause_on_active_session = true
# Enable proactive work (new features, refactoring) vs garden-only (lint, format, deps)
proactive_work = true
# Branch prefix for proactive work
work_branch_prefix = "ambient/"
# Show ambient cycle in a terminal window (default: true)
# visible = true

[gateway]
# Enable WebSocket gateway for iOS/web clients
enabled = false
# TCP port for gateway listener
port = 7643
# Bind address (0.0.0.0 for LAN/Tailscale reachability)
bind_addr = "0.0.0.0"

[session]
# Release reloadable session memory after 30 minutes idle. Active work is never
# interrupted. Type in the terminal to wake. Set to 0 to disable hibernation.
# Environment override: JCODE_HIBERNATION_IDLE_SECS
hibernation_idle_secs = 1800
# What an idle terminal client releases when it hibernates:
#   "caches"     - render caches only. Instant, lossless wake. (default)
#   "transcript" - also drop the transcript and reload it from the server on
#                  wake. Loses local-only notices and the exact scroll spot.
#   "exit"       - exit the client, leaving a tiny waiter that resumes the
#                  session on the next key press. Largest savings, ~1s wake.
# Environment override: JCODE_HIBERNATION_MODE
hibernation_mode = "caches"

[power]
# Prevent automatic system sleep while any jcode session is actively working.
# Linux also blocks lid-switch suspend. On Windows and macOS see block_lid_close.
# The display may sleep.
# The guard is held only for as long as work is in flight. (default: true)
# Set JCODE_DISABLE_POWER_INHIBIT=1 to force-disable regardless of this setting.
prevent_sleep_while_streaming = true
# Also keep working when the lid closes on macOS and Windows while a session is
# working. Windows temporarily sets the power plan's lid close action to "Do
# nothing". macOS runs `sudo -n pmset -a disablesleep 1` and needs a passwordless
# sudoers rule for /usr/bin/pmset (skipped otherwise). Original settings are
# saved to ~/.jcode/lid_override.json and restored afterwards, even after a crash.
block_lid_close = true

[companion]
# `jcode companion` is a per-login helper that handles desktop effects for the
# shared server. Toggles apply when the companion starts. Restart it
# (`systemctl --user restart jcode-companion`, or kill it and relaunch Jcode)
# after changing them.
# Start it in the background when a Jcode client launches and none is running.
autostart = true
# Copilot-key push-to-talk (Linux). Also needs [dictation] global_devices.
voice = true
# Live waveform and transcript in the focused Jcode CLI while recording.
voice_waveform = true
# Desktop notifications for voice state. When off, recording still needs the
# waveform to be shown in a Jcode CLI as its visible indicator.
voice_notifications = true
# Hold the laptop Fn key to talk to the running always-on Jarvis session
# (`jcode --jarvis-always-on`) from any window, without changing focus. Needs
# Fn to reach Linux as KEY_FN on a [dictation] global_devices keyboard (on some
# laptops via a udev hwdb remap). Fn shortcuts never record.
jarvis_fn_key = false
# Key for that: "fn" or "rightshift" (when Fn never reaches Linux). A bare
# tap sends what Jarvis just heard; Right Shift with another key types normally.
jarvis_key = "fn"
# With jarvis_fn_key: when no always-on Jarvis is running, an Fn hold opens one
# in a new terminal and sends what you said once it is ready.
jarvis_fn_launch = true
# Extra flags for that Jarvis, after --jarvis-always-on, e.g. ["--jarvis-screen"].
jarvis_fn_launch_args = []
# Open URLs and files for the server. Off: clients use their own opener.
open = true
# Open new terminal windows for the server. Off: clients launch locally.
spawn_terminal = true
# Lid-close override while agents work (macOS/Windows, see [power]).
lid = true
# Hourly browser bridge auto-update.
browser_updates = true

[menubar]
# macOS only: show the jcode session count in the menu bar. Set to false to
# stop the menu bar helper (a running helper exits within a second).
# JCODE_NO_MENUBAR=1 also disables it.
enabled = true

[safety]
# Notification settings for ambient mode events

# ntfy.sh push notifications (free, phone app: https://ntfy.sh)
# ntfy_topic = "jcode-ambient-your-secret-topic"
# ntfy_server = "https://ntfy.sh"

# Desktop notifications via notify-send (default: true)
desktop_notifications = true

# Email notifications via SMTP
# email_enabled = false
# email_to = "you@example.com"
# email_from = "jcode@example.com"
# email_smtp_host = "smtp.gmail.com"
# email_smtp_port = 587
# Password via env: JCODE_SMTP_PASSWORD (preferred) or config below
# email_password = ""

# IMAP for email replies (reply to ambient emails to send directives)
# email_reply_enabled = false
# email_imap_host = "imap.gmail.com"
# email_imap_port = 993

# Telegram notifications via Bot API (free, https://telegram.org)
# telegram_enabled = false
# telegram_bot_token = ""  # From @BotFather (prefer JCODE_TELEGRAM_BOT_TOKEN env var)
# telegram_chat_id = ""    # Your user/chat ID
# telegram_reply_enabled = false  # Reply to bot messages to send directives

# Discord notifications via Bot API (https://discord.com/developers)
# discord_enabled = false
# discord_bot_token = ""     # From Discord Developer Portal (prefer JCODE_DISCORD_BOT_TOKEN env var)
# discord_channel_id = ""    # Channel ID to post in
# discord_bot_user_id = ""   # Bot's user ID (for filtering own messages)
# discord_reply_enabled = false  # Messages in channel become agent directives

# Jade cloud relay (outbound-only long polling, disabled by default).
# Prefer environment variables for secrets:
# JCODE_JADE_RELAY_API_BASE, JCODE_JADE_RELAY_TOKEN, JCODE_JADE_RELAY_TOKEN_ID,
# JCODE_JADE_RELAY_USER_ID, JCODE_JADE_RELAY_SESSION_ID.
# jade_relay_enabled = false
# jade_relay_reply_enabled = false   # Deliver cloud prompts to one configured live session.
# jade_relay_launch_enabled = false  # Allow cloud device commands to open headed local sessions.
# jade_relay_launch_working_dir = "" # Optional default cwd for launched sessions.

	"##;
