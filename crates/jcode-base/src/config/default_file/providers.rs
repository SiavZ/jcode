// Purpose: Document feature flags, web search, tools, compaction, ACP and provider choices.
// Invariants: Keep example accounts and provider overrides commented and preserve the shipped tool exposure defaults.
// Outbound module/file tree:
// crates/jcode-base/src/config/default_file/providers.rs
// └── none
// Inbound consuming file tree:
// crates/jcode-base/src/config/default_file/providers.rs
// └── crates/jcode-base/src/config/default_file.rs
pub(super) const TEMPLATE: &str = r##"[features]
# Check for and install updates during startup. Set to false for the persistent
# equivalent of passing --no-update on every invocation.
check_updates = true
# Memory: retrieval + extraction sidecar features
memory = true
# Swarm: multi-session coordination features
swarm = true
# Mermaid: render Mermaid code blocks and tell the model that diagrams are supported
mermaid = true
# Auto-poke: automatically nudge the model to continue when it stops with
# incomplete todos. /poke on and /poke off still override this per session.
auto_poke = true
# Optional automatic todo quality reviews (confidence, ownership, long-session,
# and aggregate weak-point checks). Disabled by default.
# Requires auto-poke. Does not control the display-only completion report.
todo_gate_digest = false
# Show which disabled end-of-turn gates would have fired in completion reports.
# Display only. Does not enable gates or follow-up turns.
todo_gate_diagnostics = false
# Inject timestamps into user messages and tool results sent to the model
message_timestamps = true
# Persist memory injections into session history instead of sending them as request-only ephemeral context
persist_memory_injections = false
# Show an in-chat warning when a request misses the KV cache for a harness-caused
# (avoidable) reason: system prompt, tool set, or message prefix changed. These
# should essentially never happen and indicate a prefix-cache bug.
kv_cache_miss_notices = true
# Update channel: "stable" (releases only) or "main" (latest commits on push)
# Set to "main" for bleeding edge updates every time code is pushed
update_channel = "stable"

[websearch]
# Use the model provider's own server-side search (Anthropic web_search on the
# first-party API, OpenAI Responses web_search) whenever the active
# provider/model supports it. Searches then run on the provider's side, so they
# work on servers where DuckDuckGo/Bing scraping is blocked and need no extra
# key. Providers without native search use the local engines below.
# Anthropic API keys are billed about $10 per 1,000 searches.
prefer_native = true
# Local websearch engine: "duckduckgo", "bing", "kagi", "searxng", "custom", or "native"
# ("native" forces prefer_native on and otherwise runs fallback_engines).
engine = "duckduckgo"
# Local engines to try on errors or empty results. Default falls back to keyless Bing HTML.
fallback_engines = ["bing"]
# Bring your own Bing Search API key for primary Bing searches. Prefer using an env var.
# Fallback Bing searches intentionally use keyless HTML search.
# bing_api_key_env = "JCODE_BING_API_KEY"
# bing_api_key = ""
# Bing market/region, for example "en-US" or "zh-CN".
bing_market = "en-US"
# Kagi Search API v1: set engine = "kagi" and prefer_native = false above.
# Export the API key in this variable. Kagi searches incur API charges.
# kagi_api_key_env = "KAGI_API_KEY"
# Set fallback_engines = [] above to keep queries from reaching other backends.
# Setup and API behavior: docs/kagi-web-search.md
# SearXNG instance for the "searxng" engine. On some hosts (commonly Linux),
# DuckDuckGo and Bing block scraped requests via TLS fingerprinting / IP
# reputation and return an anti-bot page with no results. Pointing at a SearXNG
# instance (self-hosted or trusted public) with the JSON format enabled avoids
# this. Configure here or via the JCODE_SEARXNG_URL environment variable, then
# set engine = "searxng" or add it to fallback_engines.
# searxng_url = "https://searx.example.org"
# Native search options (prefer_native):
# Max provider searches per request (Anthropic only). Caps spend. 0 = no cap.
# native_max_uses = 5
# Restrict results to these domains (Anthropic and OpenAI), or block domains
# (Anthropic only). Set one list, not both.
# native_allowed_domains = ["docs.rs", "developer.mozilla.org"]
# native_blocked_domains = ["example.com"]
# Anthropic tool version. "web_search_20260209" and newer are sent with
# allowed_callers = ["direct"].
# native_anthropic_tool_version = "web_search_20250305"

# Custom HTTP JSON search: set engine = "custom" and prefer_native = false above.
# Set fallback_engines = [] above if private queries must not reach Bing on failure.
# See docs/custom-web-search.md for GET/POST, authentication and JSON pointers.
# [websearch.custom]
# endpoint = "https://search.example.org/api"
# method = "GET"
# query_param = "q"
# count_param = "count" # optional; omit to send no count parameter
# params = { format = "json" }
# headers = { Accept = "application/json" }
# header_env = { Authorization = "SEARCH_AUTH" } # complete value, e.g. Bearer ...
# results_pointer = "/results"
# title_pointer = "/title"
# url_pointer = "/url"
# snippet_pointer = "/snippet"

[tools]
# Opt into Jev browser handoff. Default off, direct browser actions still work.
# Env override: JCODE_BROWSER_HANDOFF=1 to enable.
browser_handoff = false
# Automatically hand long-running tool calls to the background after this many
# milliseconds. Default: 3000 (3 seconds). Set 0 to disable automatic handoff.
# Applies to streaming, nonstreaming, and SDK calls. bg wait stays foreground.
# This does not kill tools or change their own execution timeouts.
auto_background_timeout_ms = 3000
# Controls which built-in tools are sent to the model.
# Profiles: "full" (default), "minimal"/"lite", or "none".
# "acp" is a legacy name for "full".
# minimal keeps core coding tools only: bash, read, write, edit, multiedit,
# apply_patch, patch, agentgrep, glob, grep, and ls.
profile = "full"
# Explicit allow-list. When non-empty, only these tools are exposed.
# enabled = ["bash", "read", "write", "apply_patch", "agentgrep", "ls"]
# All built-in tools, including gmail, are exposed by the full profile.
# Use enabled = ["*"] to explicitly select the unrestricted full toolset.
# Hide selected tools after applying the profile/allow-list.
# disabled = ["browser", "gmail", "swarm"]
# Disable all built-in tools unless enabled is set.
disable_base_tools = false
# MCP tool exposure. "auto" never changes the cached tool list when MCP
# servers connect, reconnect, or register late, so the provider prompt cache
# survives: Claude and OpenAI (gpt-5.4+) load MCP tools natively as deferred
# definitions; other providers use mcp action=search/call and learn
# new tools' schemas from the transcript. "deferred" behaves like "auto".
# "on-demand" always uses mcp action=search/call without advertising
# per-server definitions, even when native deferred loading is supported.
# "eager" sends every server tool definition in the tool list; adding a
# server mid-session then invalidates the whole prompt cache.
# Env overrides: JCODE_MCP_TOOLS. mcp_tools_token_threshold is ignored and
# kept only so existing configs still parse.
mcp_tools = "auto"
mcp_tools_token_threshold = 8000
# Codemode is enabled by default. Adds a `codemode` tool that runs
# model-written JavaScript in an embedded QuickJS sandbox. Scripts call any
# other tool (including MCP tools) via `await tools.<name>(args)`, chain and
# parallelize calls, and keep intermediate results out of the conversation.
# Env override: JCODE_CODEMODE=0 to disable.
codemode = true

[compaction]
# Reactive uses fixed thresholds. Proactive predicts future growth.
mode = "reactive"
# Reactive starts at either threshold, whichever is reached first.
# Zero disables the absolute token threshold.
reactive_threshold = 0.80
reactive_threshold_tokens = 400000
# Proactive/semantic checks become eligible at either floor, whichever is
# reached first. This permits prediction, not unconditional compaction.
proactive_floor = 0.40
proactive_floor_tokens = 150000
# Set proactive_floor_tokens = 0 to use only the percentage floor.
# Per-provider threshold overrides (unset fields inherit from [compaction]):
# [compaction.providers.gemini]
# reactive_threshold_tokens = 300000

[acp]
# Agent Client Protocol adapter compatibility profile: standard, extended, or full.
# standard emits only spec-compatible ACP messages.
# extended/full additionally emit ignorable _jcode/* extension notifications.
profile = "standard"
# Tool profile requested when `jcode acp` starts the daemon itself.
# Existing daemons keep their current server-wide tool config.
# ACP clients get the same tools as the TUI. Use "minimal" to cut them down.
tool_profile = "full"

[provider]
# Default model (optional, uses provider default if not set)
# Set via /model picker with Ctrl+B to save as default
# default_model = "claude-opus-5-5"
# Default provider (optional: claude|anthropic-api|openai|openai-api|copilot|openrouter|...)
# When set, this provider is preferred on startup if available.
#   claude        = Claude via OAuth/subscription (token in ~/.jcode/auth.json)
#   anthropic-api = Claude via direct Anthropic API key (ANTHROPIC_API_KEY env
#                   or ~/.config/jcode/anthropic.env). API-key mode does NOT fall
#                   back to OAuth; configure the key first.
# `claude` and `anthropic-api` are distinct providers with distinct credentials.
# See docs/AUTH_CREDENTIAL_SOURCES.md for where each credential lives.
# default_provider = "copilot"
# OpenAI defaults to persistent where supported, otherwise low when available.
# Override with none|minimal|low|medium|high|xhigh|max|persistent.
# openai_reasoning_effort = "low"
# Anthropic reasoning effort for Claude reasoning models (none|low|medium|high|xhigh|max)
# xhigh needs Opus 4.7/4.8 or Fable 5; max needs an output_config effort model (Opus/Sonnet 4.6+).
# Defaults to low when unset.
anthropic_reasoning_effort = "low"
# OpenAI transport mode (auto|websocket|https)
# openai_transport = "auto"
# OpenAI service tier override (priority|ultrafast|flex|off)
# Ultrafast is opt-in, costs more, and requires a supported model/account.
# See docs/OPENAI_ULTRAFAST.md for API and Codex restrictions.
# Defaults to `priority` to match Codex /fast behavior for OpenAI OAuth
# (higher speed, higher usage). Set to "off" (or "standard") to disable.
openai_service_tier = "priority"
# Preserve provider-native reasoning/thinking for future-turn context when supported.
# Applies to OpenRouter, Anthropic, and OpenAI native reasoning replay. Display is separate.
preserve_reasoning_context = true
# Cross-provider failover when the same prompt would be resent elsewhere.
# countdown = 3-second countdown before retrying on another provider; press Esc to cancel (default)
# manual = show a notice and let you switch yourself
# cross_provider_failover = "manual"
# Switch immediately only for definitive usage exhaustion (default: true).
# False preserves the countdown. Manual mode always disables automatic switching.
exhausted_usage_immediate_failover = true
# Retry short recoverable Anthropic throttles on the same account (default: true).
# False yields immediately to the account router when other pool members exist.
anthropic_retry_recoverable_rate_limits = true
# Try another account on the same provider before switching providers (default: true)
# same_provider_account_failover = false
# Opt in to spending earned OpenAI banked resets at an exhausted weekly limit.
# Retries the waiting request automatically. Never buys credits. Default: false.
# openai_auto_banked_reset = true
# Opt in separately to earned Anthropic Fable weekly resets. Never buys credits.
# anthropic_auto_fable_reset = true
# After failover, go back to the preferred account at the start of a turn once
# its usage limit has reset (default: true)
# account_failover_return_home = false
# Preserve earned resets while another approved pool route is ready (default: true).
# Set false to redeem before account/provider failover instead.
# auto_reset_only_when_no_routes = true
# Optional: try routes below this priority first, then an earned reset, then remaining routes.
# auto_reset_before_priority = 4
cross_provider_failover = "countdown"
# Copilot premium mode: "normal" (default), "one" (first msg only), "zero" (all free)
# Set to "zero" if you have premium Copilot and want free requests
# copilot_premium = "zero"
# Enterprise hostname for Copilot login, token exchange, models, and inference.
# copilot_enterprise_url = "example.ghe.com"
# ChatGPT [web] models run in a private browser. Off by default: jcode never
# starts that browser until you enable it (or run /accounts openai web on).
# chatgpt_web_enabled = false
# Browser for ChatGPT [web] models. Defaults to Google Chrome/Chromium. Pick a
# browser you do not browse with: on macOS a second instance of your own
# browser shares its app and windows.
# chatgpt_web_browser = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
# Only list these providers in the /model picker (issue #460). Entries match
# provider labels ("openai", "anthropic", "copilot", "openrouter", ...), route
# api methods ("claude-oauth", "openai-compatible:myprofile"), or bare
# openai-compatible profile ids ("myprofile"). The active model's routes always
# stay visible. Unset or empty = show everything.
# model_picker_providers = ["myprofile", "openrouter"]
# Max seconds to wait for streaming data before timing out a request with no
# data received. Raise this for slow reasoning models (e.g. DeepSeek) that think
# silently for minutes before emitting tokens. Default: 180.
# Applies to every streaming provider path (OpenAI native, Anthropic, Copilot,
# OpenRouter/OpenAI-compatible). The TUI's client-side stall guard also extends
# to match this value. Also overridable per-launch via JCODE_STREAM_IDLE_TIMEOUT_SECS.
# This is the base budget: high reasoning efforts scale it up automatically
# (high 2x, xhigh 3x, max/swarm 4x) since they think silently for much longer.
# stream_idle_timeout_secs = 600
# Maximum attempts for transient 429/5xx/network failures, including the first
# request. Retries honor Retry-After and use capped exponential backoff.
# Env overrides: JCODE_MAX_RETRIES, JCODE_RETRY_BACKOFF_CAP_SECS.
# max_retries = 8
# retry_backoff_cap_secs = 30
# Request-body compression. Every turn re-uploads the whole conversation; on a
# slow uplink compression cuts that upload 2-4x and lowers time-to-first-token.
# "auto" measures your upload speed passively and compresses only when it is
# predicted to be faster. "always" compresses every eligible request over 32 KB.
# "off" never compresses. Only endpoints verified to accept it are affected:
# gzip for Anthropic and ChatGPT (HTTPS), zstd for the OpenAI API, and
# WebSocket permessage-deflate for ChatGPT/OpenAI Responses sockets.
# Env override: JCODE_REQUEST_COMPRESSION.
# request_compression = "auto"

# Claude Code mode: run Claude through the official `claude` CLI (your Claude
# subscription, used by Claude Code itself) instead of jcode's native Anthropic
# transport. Opt in per session with `--provider claude-code` or models like
# `claude-code:claude-opus-4-8`. Native Claude stays unchanged.
# With no instances listed, one implicit "default" instance uses the CLI's
# default login (~/.claude). Each extra instance is a separate login isolated by
# its own CLAUDE_CONFIG_DIR (`home`); log in with
# `jcode login --provider claude-code --account <id>`.
# Env override for the binary: JCODE_CLAUDE_CODE_BIN.
# [provider.claude_code]
# binary = "claude"
# permission_mode = "bypassPermissions"   # bypassPermissions | default | acceptEdits | plan | auto | dontAsk
# setting_sources = ["user", "project", "local"]
# expose_jcode_tools = true
# default_instance = "default"
#
# [[provider.claude_code.instances]]
# id = "default"
# display_name = "Claude (Max)"
#
# [[provider.claude_code.instances]]
# id = "personal"
# display_name = "Claude Personal"
# home = "~/.claude_personal"

"##;
