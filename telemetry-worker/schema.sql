-- Purpose: Initialize telemetry storage, reporting views and atomic usage rollups on a new D1 database.
-- Invariants: Event IDs deduplicate raw inserts, trusted concurrency requires validated observations and receipt triggers clear transient fields after aggregation.
-- Outbound module/file tree:
-- telemetry-worker/schema.sql
-- └── external: Cloudflare D1 [runtime]
-- Inbound consuming file tree:
-- telemetry-worker/schema.sql
-- ├── telemetry-worker/test/concurrency.test.mjs
-- ├── telemetry-worker/test/oauth-account.test.mjs
-- ├── telemetry-worker/test/retention.test.mjs
-- └── telemetry-worker/test/usage-report.test.mjs
-- OAuth addresses stay separate from event analytics.
CREATE TABLE IF NOT EXISTS oauth_accounts (
    telemetry_id TEXT NOT NULL,
    provider TEXT NOT NULL CHECK (provider IN ('anthropic', 'openai', 'gemini', 'copilot', 'antigravity')),
    email TEXT NOT NULL CHECK (length(email) BETWEEN 3 AND 254),
    email_hash TEXT NOT NULL CHECK (length(email_hash) = 64 AND email_hash NOT GLOB '*[^0-9a-f]*'),
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    PRIMARY KEY (telemetry_id, provider, email_hash)
);
CREATE INDEX IF NOT EXISTS idx_oauth_accounts_created_at ON oauth_accounts(created_at);

CREATE TABLE IF NOT EXISTS events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    telemetry_id TEXT NOT NULL, event TEXT NOT NULL,
    version TEXT NOT NULL, os TEXT NOT NULL, arch TEXT NOT NULL,
    provider_start TEXT, provider_end TEXT, model_start TEXT, model_end TEXT,
    provider_switches INTEGER DEFAULT 0, model_switches INTEGER DEFAULT 0,
    duration_mins INTEGER, duration_secs INTEGER, turns INTEGER,
    had_user_prompt INTEGER DEFAULT 0, had_assistant_response INTEGER DEFAULT 0, assistant_responses INTEGER DEFAULT 0,
    first_assistant_response_ms INTEGER, first_tool_call_ms INTEGER, first_tool_success_ms INTEGER,
    tool_calls INTEGER DEFAULT 0, tool_failures INTEGER DEFAULT 0,
    executed_tool_calls INTEGER DEFAULT 0, executed_tool_successes INTEGER DEFAULT 0, executed_tool_failures INTEGER DEFAULT 0,
    tool_latency_total_ms INTEGER DEFAULT 0, tool_latency_max_ms INTEGER DEFAULT 0,
    file_write_calls INTEGER DEFAULT 0, tests_run INTEGER DEFAULT 0, tests_passed INTEGER DEFAULT 0,
    input_tokens INTEGER DEFAULT 0, output_tokens INTEGER DEFAULT 0,
    cache_read_input_tokens INTEGER DEFAULT 0, cache_creation_input_tokens INTEGER DEFAULT 0, total_tokens INTEGER DEFAULT 0,
    feature_memory_used INTEGER DEFAULT 0, feature_swarm_used INTEGER DEFAULT 0,
    feature_web_used INTEGER DEFAULT 0, feature_email_used INTEGER DEFAULT 0,
    feature_mcp_used INTEGER DEFAULT 0, feature_side_panel_used INTEGER DEFAULT 0,
    feature_goal_used INTEGER DEFAULT 0, feature_selfdev_used INTEGER DEFAULT 0,
    feature_background_used INTEGER DEFAULT 0, feature_subagent_used INTEGER DEFAULT 0, unique_mcp_servers INTEGER DEFAULT 0,
    session_success INTEGER DEFAULT 0, abandoned_before_response INTEGER DEFAULT 0, session_stop_reason TEXT,
    agent_role TEXT, parent_session_id TEXT,
    agent_active_ms_total INTEGER DEFAULT 0, agent_model_ms_total INTEGER DEFAULT 0,
    agent_tool_ms_total INTEGER DEFAULT 0, session_idle_ms_total INTEGER DEFAULT 0, agent_blocked_ms_total INTEGER DEFAULT 0,
    time_to_first_agent_action_ms INTEGER, time_to_first_useful_action_ms INTEGER,
    spawned_agent_count INTEGER DEFAULT 0, background_task_count INTEGER DEFAULT 0,
    background_task_completed_count INTEGER DEFAULT 0,
    subagent_task_count INTEGER DEFAULT 0, subagent_success_count INTEGER DEFAULT 0,
    swarm_task_count INTEGER DEFAULT 0, swarm_success_count INTEGER DEFAULT 0,
    user_cancelled_count INTEGER DEFAULT 0,
    transport_https INTEGER DEFAULT 0,
    transport_persistent_ws_fresh INTEGER DEFAULT 0, transport_persistent_ws_reuse INTEGER DEFAULT 0,
    transport_cli_subprocess INTEGER DEFAULT 0, transport_native_http2 INTEGER DEFAULT 0, transport_other INTEGER DEFAULT 0,
    resumed_session INTEGER DEFAULT 0, end_reason TEXT,
    auth_provider TEXT, auth_method TEXT, auth_failure_reason TEXT, from_version TEXT,
    event_id TEXT, session_id TEXT,
    schema_version INTEGER DEFAULT 1, build_channel TEXT,
    is_git_checkout INTEGER DEFAULT 0, is_ci INTEGER DEFAULT 0, ran_from_cargo INTEGER DEFAULT 0,
    step TEXT, milestone_elapsed_ms INTEGER,
    feedback_rating TEXT, feedback_reason TEXT, feedback_text TEXT,
    -- D1 caps tables at 100 columns. Turn timing and session cadence live in detail tables (0013).
    error_provider_timeout INTEGER DEFAULT 0, error_auth_failed INTEGER DEFAULT 0,
    error_tool_error INTEGER DEFAULT 0, error_mcp_error INTEGER DEFAULT 0, error_rate_limited INTEGER DEFAULT 0,
    account_id TEXT, tier TEXT, -- Browser dimensions live in web_details (0016).
    created_at TEXT DEFAULT (datetime('now'))
);
CREATE INDEX IF NOT EXISTS idx_events_telemetry_id ON events(telemetry_id);
CREATE INDEX IF NOT EXISTS idx_events_created_at ON events(created_at);
CREATE INDEX IF NOT EXISTS idx_events_event_created_telemetry ON events(event, created_at, telemetry_id);
CREATE INDEX IF NOT EXISTS idx_events_event_telemetry_created ON events(event, telemetry_id, created_at);
CREATE UNIQUE INDEX IF NOT EXISTS idx_events_event_id ON events(event_id);
-- Migration 0028 dropped unused indexes to avoid extra billed D1 writes.

-- Consented transcript metadata only. Bodies stay in private R2 storage.
CREATE TABLE IF NOT EXISTS transcript_uploads (
    upload_id TEXT PRIMARY KEY, telemetry_id TEXT NOT NULL,
    object_key TEXT NOT NULL UNIQUE,
    consent_version INTEGER NOT NULL, schema_version INTEGER NOT NULL,
    version TEXT NOT NULL, provider TEXT, model TEXT,
    end_reason TEXT NOT NULL, message_count INTEGER NOT NULL, byte_count INTEGER NOT NULL,
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX IF NOT EXISTS idx_transcript_uploads_telemetry_id ON transcript_uploads(telemetry_id);
CREATE INDEX IF NOT EXISTS idx_transcript_uploads_created_at ON transcript_uploads(created_at);

-- Website beacons and privacy-safe quality fields (0016, 0018).
CREATE TABLE IF NOT EXISTS web_details (
    event_id TEXT PRIMARY KEY, path TEXT, referrer TEXT, visitor_id TEXT,
    utm_source TEXT, utm_medium TEXT, utm_campaign TEXT, cta TEXT,
    metric_name TEXT, metric_value REAL, rating TEXT, error_kind TEXT,
    pageview_id TEXT, conversion_id TEXT, placement TEXT, install_method TEXT,
    FOREIGN KEY (event_id) REFERENCES events(event_id)
);
CREATE INDEX IF NOT EXISTS idx_web_details_visitor_id ON web_details(visitor_id);
CREATE INDEX IF NOT EXISTS idx_web_details_path ON web_details(path);
CREATE INDEX IF NOT EXISTS idx_web_details_cta ON web_details(cta);
CREATE INDEX IF NOT EXISTS idx_web_details_conversion_id ON web_details(conversion_id) WHERE conversion_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_web_details_pageview_id ON web_details(pageview_id) WHERE pageview_id IS NOT NULL;

-- Anonymous per-click conversion IDs expire after 90 days.
CREATE TABLE IF NOT EXISTS install_details (
    event_id TEXT PRIMARY KEY, conversion_id TEXT, stage TEXT, outcome TEXT,
    source TEXT, placement TEXT, install_method TEXT, failure_stage TEXT,
    FOREIGN KEY (event_id) REFERENCES events(event_id)
);
CREATE INDEX IF NOT EXISTS idx_install_details_conversion_id ON install_details(conversion_id)
    WHERE conversion_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_install_details_stage_outcome ON install_details(stage, outcome);

-- Discovery excludes free-text queries and reasons.
CREATE TABLE IF NOT EXISTS discovery_details (
    event_id TEXT PRIMARY KEY, request_id TEXT NOT NULL,
    phase TEXT NOT NULL, category TEXT, selected_tool TEXT,
    outcome TEXT NOT NULL, failure_reason TEXT,
    http_status INTEGER, latency_ms INTEGER NOT NULL DEFAULT 0, response_bytes INTEGER, result_count INTEGER,
    query_present INTEGER NOT NULL DEFAULT 0, reason_present INTEGER NOT NULL DEFAULT 0,
    custom_endpoint INTEGER NOT NULL DEFAULT 0, benchmark_run INTEGER NOT NULL DEFAULT 0,
    FOREIGN KEY (event_id) REFERENCES events(event_id)
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_discovery_request_id ON discovery_details(request_id);
CREATE INDEX IF NOT EXISTS idx_discovery_phase_outcome ON discovery_details(phase, outcome);
CREATE INDEX IF NOT EXISTS idx_discovery_category_outcome ON discovery_details(category, outcome);
CREATE INDEX IF NOT EXISTS idx_discovery_selected_tool ON discovery_details(selected_tool);
CREATE INDEX IF NOT EXISTS idx_discovery_failure_reason ON discovery_details(failure_reason);
CREATE INDEX IF NOT EXISTS idx_discovery_benchmark_run ON discovery_details(benchmark_run);

-- The parent telemetry_id is the ephemeral correlation_id, never an installation ID.
CREATE TABLE IF NOT EXISTS todo_session_details (
    event_id TEXT PRIMARY KEY, correlation_id TEXT NOT NULL UNIQUE, session_end_reason TEXT NOT NULL,
    todos_created INTEGER NOT NULL DEFAULT 0, todos_completed INTEGER NOT NULL DEFAULT 0,
    todos_abandoned INTEGER NOT NULL DEFAULT 0, todo_updates INTEGER NOT NULL DEFAULT 0,
    groups_completed INTEGER NOT NULL DEFAULT 0, groups_total INTEGER NOT NULL DEFAULT 0,
    max_todo_list_size INTEGER NOT NULL DEFAULT 0,
    confidence_min INTEGER, confidence_mean REAL, confidence_count INTEGER NOT NULL DEFAULT 0,
    completion_confidence_min INTEGER, completion_confidence_mean REAL, completion_confidence_count INTEGER NOT NULL DEFAULT 0,
    understands_user_intent_min INTEGER, understands_user_intent_mean REAL, understands_user_intent_count INTEGER NOT NULL DEFAULT 0,
    closed_feedback_loop_min INTEGER, closed_feedback_loop_mean REAL, closed_feedback_loop_count INTEGER NOT NULL DEFAULT 0,
    end_to_end_ownership_min INTEGER, end_to_end_ownership_mean REAL, end_to_end_ownership_count INTEGER NOT NULL DEFAULT 0,
    FOREIGN KEY (event_id) REFERENCES events(event_id)
);
CREATE INDEX IF NOT EXISTS idx_todo_session_completed ON todo_session_details(todos_completed);
CREATE INDEX IF NOT EXISTS idx_todo_session_groups_completed ON todo_session_details(groups_completed);

CREATE TABLE IF NOT EXISTS session_details (
    event_id TEXT PRIMARY KEY,
    session_start_hour_utc INTEGER, session_start_weekday_utc INTEGER,
    session_end_hour_utc INTEGER, session_end_weekday_utc INTEGER, previous_session_gap_secs INTEGER,
    sessions_started_24h INTEGER DEFAULT 0, sessions_started_7d INTEGER DEFAULT 0,
    active_sessions_at_start INTEGER DEFAULT 0, other_active_sessions_at_start INTEGER DEFAULT 0,
    max_concurrent_sessions INTEGER DEFAULT 0, multi_sessioned INTEGER DEFAULT 0,
    first_file_edit_ms INTEGER, first_test_pass_ms INTEGER,
    tool_cat_read_search INTEGER DEFAULT 0, tool_cat_write INTEGER DEFAULT 0, tool_cat_shell INTEGER DEFAULT 0,
    tool_cat_web INTEGER DEFAULT 0, tool_cat_memory INTEGER DEFAULT 0, tool_cat_subagent INTEGER DEFAULT 0,
    tool_cat_swarm INTEGER DEFAULT 0, tool_cat_email INTEGER DEFAULT 0, tool_cat_side_panel INTEGER DEFAULT 0,
    tool_cat_goal INTEGER DEFAULT 0, tool_cat_mcp INTEGER DEFAULT 0, tool_cat_other INTEGER DEFAULT 0,
    tool_cat_todo INTEGER DEFAULT 0, feature_todo_used INTEGER DEFAULT 0,
    todo_gate_ownership_count INTEGER DEFAULT 0, todo_gate_hill_count INTEGER DEFAULT 0,
    todo_gate_completion_count INTEGER DEFAULT 0, todo_gate_spike_count INTEGER DEFAULT 0,
    command_login_used INTEGER DEFAULT 0, command_model_used INTEGER DEFAULT 0, command_usage_used INTEGER DEFAULT 0,
    command_resume_used INTEGER DEFAULT 0, command_memory_used INTEGER DEFAULT 0, command_swarm_used INTEGER DEFAULT 0,
    command_goal_used INTEGER DEFAULT 0, command_selfdev_used INTEGER DEFAULT 0,
    command_feedback_used INTEGER DEFAULT 0, command_other_used INTEGER DEFAULT 0,
    workflow_chat_only INTEGER DEFAULT 0, workflow_coding_used INTEGER DEFAULT 0,
    workflow_research_used INTEGER DEFAULT 0, workflow_tests_used INTEGER DEFAULT 0,
    workflow_background_used INTEGER DEFAULT 0, workflow_subagent_used INTEGER DEFAULT 0, workflow_swarm_used INTEGER DEFAULT 0,
    project_repo_present INTEGER DEFAULT 0,
    project_lang_rust INTEGER DEFAULT 0, project_lang_js_ts INTEGER DEFAULT 0, project_lang_python INTEGER DEFAULT 0,
    project_lang_go INTEGER DEFAULT 0, project_lang_markdown INTEGER DEFAULT 0, project_lang_mixed INTEGER DEFAULT 0,
    days_since_install INTEGER, active_days_7d INTEGER DEFAULT 0, active_days_30d INTEGER DEFAULT 0,
    FOREIGN KEY (event_id) REFERENCES events(event_id)
);

CREATE TABLE IF NOT EXISTS turn_details (
    event_id TEXT PRIMARY KEY, turn_index INTEGER,
    turn_started_ms INTEGER, turn_active_duration_ms INTEGER,
    idle_before_turn_ms INTEGER, idle_after_turn_ms INTEGER,
    turn_success INTEGER DEFAULT 0, turn_abandoned INTEGER DEFAULT 0, turn_end_reason TEXT,
    input_tokens INTEGER DEFAULT 0, output_tokens INTEGER DEFAULT 0, total_tokens INTEGER DEFAULT 0,
    assistant_responses INTEGER DEFAULT 0, first_assistant_response_ms INTEGER,
    first_tool_call_ms INTEGER, first_tool_success_ms INTEGER,
    first_file_edit_ms INTEGER, first_test_pass_ms INTEGER,
    tool_calls INTEGER DEFAULT 0, tool_failures INTEGER DEFAULT 0,
    executed_tool_calls INTEGER DEFAULT 0, executed_tool_successes INTEGER DEFAULT 0, executed_tool_failures INTEGER DEFAULT 0,
    tool_latency_total_ms INTEGER DEFAULT 0, tool_latency_max_ms INTEGER DEFAULT 0,
    file_write_calls INTEGER DEFAULT 0, tests_run INTEGER DEFAULT 0, tests_passed INTEGER DEFAULT 0,
    feature_memory_used INTEGER DEFAULT 0, feature_swarm_used INTEGER DEFAULT 0,
    feature_web_used INTEGER DEFAULT 0, feature_email_used INTEGER DEFAULT 0,
    feature_mcp_used INTEGER DEFAULT 0, feature_side_panel_used INTEGER DEFAULT 0,
    feature_goal_used INTEGER DEFAULT 0, feature_selfdev_used INTEGER DEFAULT 0,
    feature_background_used INTEGER DEFAULT 0, feature_subagent_used INTEGER DEFAULT 0, unique_mcp_servers INTEGER DEFAULT 0,
    tool_cat_read_search INTEGER DEFAULT 0, tool_cat_write INTEGER DEFAULT 0, tool_cat_shell INTEGER DEFAULT 0,
    tool_cat_web INTEGER DEFAULT 0, tool_cat_memory INTEGER DEFAULT 0, tool_cat_subagent INTEGER DEFAULT 0,
    tool_cat_swarm INTEGER DEFAULT 0, tool_cat_email INTEGER DEFAULT 0, tool_cat_side_panel INTEGER DEFAULT 0,
    tool_cat_goal INTEGER DEFAULT 0, tool_cat_mcp INTEGER DEFAULT 0, tool_cat_other INTEGER DEFAULT 0,
    tool_cat_todo INTEGER DEFAULT 0, feature_todo_used INTEGER DEFAULT 0,
    todo_gate_ownership_count INTEGER DEFAULT 0, todo_gate_hill_count INTEGER DEFAULT 0,
    todo_gate_completion_count INTEGER DEFAULT 0, todo_gate_spike_count INTEGER DEFAULT 0,
    workflow_chat_only INTEGER DEFAULT 0, workflow_coding_used INTEGER DEFAULT 0,
    workflow_research_used INTEGER DEFAULT 0, workflow_tests_used INTEGER DEFAULT 0,
    workflow_background_used INTEGER DEFAULT 0, workflow_subagent_used INTEGER DEFAULT 0, workflow_swarm_used INTEGER DEFAULT 0,
    FOREIGN KEY (event_id) REFERENCES events(event_id)
);

CREATE TABLE IF NOT EXISTS daily_active_users (
    activity_date TEXT NOT NULL, telemetry_id TEXT NOT NULL,
    first_seen_at TEXT DEFAULT (datetime('now')), last_seen_at TEXT DEFAULT (datetime('now')),
    raw_active INTEGER DEFAULT 0, meaningful_active INTEGER DEFAULT 0,
    release_active INTEGER DEFAULT 0, meaningful_release_active INTEGER DEFAULT 0,
    session_start_count INTEGER DEFAULT 0, turn_end_count INTEGER DEFAULT 0,
    session_end_count INTEGER DEFAULT 0, session_crash_count INTEGER DEFAULT 0,
    ci_active INTEGER DEFAULT 0, last_is_ci INTEGER DEFAULT 0, last_build_channel TEXT, last_country TEXT,
    PRIMARY KEY (activity_date, telemetry_id)
);
CREATE INDEX IF NOT EXISTS idx_daily_active_telemetry_id ON daily_active_users(telemetry_id);
CREATE INDEX IF NOT EXISTS idx_daily_active_date ON daily_active_users(activity_date);
CREATE INDEX IF NOT EXISTS idx_daily_active_date_release
    ON daily_active_users(activity_date, release_active, meaningful_release_active);
CREATE INDEX IF NOT EXISTS idx_daily_active_date_ci
    ON daily_active_users(activity_date, last_is_ci, meaningful_release_active);
CREATE INDEX IF NOT EXISTS idx_daily_active_date_country ON daily_active_users(activity_date, last_country);

CREATE TABLE IF NOT EXISTS country_daily (
    activity_date TEXT NOT NULL, country TEXT NOT NULL, event TEXT NOT NULL,
    is_ci INTEGER NOT NULL DEFAULT 0, event_count INTEGER NOT NULL DEFAULT 0,
    first_seen_at TEXT DEFAULT (datetime('now')), last_seen_at TEXT DEFAULT (datetime('now')),
    PRIMARY KEY (activity_date, country, event, is_ci)
);
CREATE INDEX IF NOT EXISTS idx_country_daily_date ON country_daily(activity_date);
CREATE INDEX IF NOT EXISTS idx_country_daily_country ON country_daily(country);

-- USD per million tokens by raw label, including aliases. See 0023 for cache accounting.
CREATE TABLE IF NOT EXISTS model_prices (
    model TEXT PRIMARY KEY, source_model TEXT, source_provider TEXT,
    input_usd_per_mtok REAL, output_usd_per_mtok REAL,
    cache_read_usd_per_mtok REAL, cache_write_usd_per_mtok REAL,
    input_includes_cache_read INTEGER NOT NULL DEFAULT 0,
    price_kind TEXT NOT NULL DEFAULT 'catalog', updated_at TEXT DEFAULT (datetime('now'))
);
CREATE INDEX IF NOT EXISTS idx_model_prices_price_kind ON model_prices(price_kind);

-- Reliable runtime concurrency (migration 0026).
CREATE TABLE IF NOT EXISTS concurrency_details (
    event_id TEXT PRIMARY KEY,
    concurrency_tracking_version INTEGER,
    concurrency_tracking_scope TEXT,
    concurrency_tracking_available INTEGER,
    concurrency_session_id TEXT,
    phase TEXT,
    agent_role TEXT,
    runtime_is_ci INTEGER,
    active_sessions_at_start INTEGER,
    other_active_sessions_at_start INTEGER,
    max_concurrent_sessions INTEGER,
    root_sessions_at_start INTEGER,
    child_sessions_at_start INTEGER,
    max_concurrent_root_sessions INTEGER,
    max_concurrent_child_sessions INTEGER,
    multi_sessioned INTEGER,
    quality TEXT NOT NULL CHECK (quality IN (
        'trusted', 'missing_version', 'legacy_version', 'unsupported_version',
        'legacy_scope', 'missing_fields', 'invalid', 'unavailable'
    )),
    quality_reason TEXT NOT NULL,
    raw_json TEXT NOT NULL,
    FOREIGN KEY (event_id) REFERENCES events(event_id) ON DELETE CASCADE
);

-- Coverage includes unclassified history and missing detail writes. Do not
-- infer v2 from app version, schema_version, timestamps or plausible counts.
CREATE VIEW IF NOT EXISTS concurrency_event_quality AS
SELECT e.id AS event_row_id, e.event_id, e.telemetry_id, e.session_id,
       e.event, e.created_at, e.version, e.build_channel, e.is_ci,
       c.concurrency_tracking_version, c.concurrency_tracking_scope,
       c.concurrency_tracking_available, c.concurrency_session_id,
       c.phase, c.agent_role, c.runtime_is_ci,
       c.active_sessions_at_start, c.other_active_sessions_at_start,
       c.max_concurrent_sessions, c.multi_sessioned,
       c.root_sessions_at_start, c.child_sessions_at_start,
       c.max_concurrent_root_sessions, c.max_concurrent_child_sessions,
       CASE
         WHEN c.event_id IS NULL AND e.event != 'session_concurrency' THEN 'legacy_unclassified'
         WHEN c.event_id IS NULL THEN 'missing_detail'
         WHEN c.quality != 'trusted' THEN c.quality
         -- Defense in depth: a manually changed quality label must not turn
         -- missing, negative, rounded or inconsistent metrics into clean data.
         WHEN e.event = 'session_concurrency'
          AND c.concurrency_tracking_version = 2
          AND c.concurrency_tracking_scope = 'runtime_agent_sessions'
          AND c.concurrency_tracking_available = 1
          AND c.phase IN ('start', 'end') AND c.agent_role IN ('root', 'child')
          AND length(trim(c.concurrency_session_id)) > 0
          AND length(trim(e.session_id)) > 0
          AND c.runtime_is_ci IN (0, 1) AND e.is_ci = c.runtime_is_ci
          AND typeof(c.active_sessions_at_start) = 'integer'
          AND c.active_sessions_at_start BETWEEN 1 AND 9007199254740991
          AND typeof(c.other_active_sessions_at_start) = 'integer'
          AND c.other_active_sessions_at_start = c.active_sessions_at_start - 1
          AND typeof(c.max_concurrent_sessions) = 'integer'
          AND c.max_concurrent_sessions BETWEEN c.active_sessions_at_start AND 9007199254740991
          AND c.multi_sessioned = (c.max_concurrent_sessions > 1)
          AND typeof(c.root_sessions_at_start) = 'integer'
          AND c.root_sessions_at_start BETWEEN 0 AND c.active_sessions_at_start
          AND typeof(c.child_sessions_at_start) = 'integer'
          AND c.child_sessions_at_start = c.active_sessions_at_start - c.root_sessions_at_start
          AND (c.agent_role != 'root' OR c.root_sessions_at_start >= 1)
          AND (c.agent_role != 'child' OR c.child_sessions_at_start >= 1)
          AND typeof(c.max_concurrent_root_sessions) = 'integer'
          AND c.max_concurrent_root_sessions BETWEEN c.root_sessions_at_start AND c.max_concurrent_sessions
          AND typeof(c.max_concurrent_child_sessions) = 'integer'
          AND c.max_concurrent_child_sessions BETWEEN c.child_sessions_at_start AND c.max_concurrent_sessions
          AND c.max_concurrent_root_sessions >= c.max_concurrent_sessions - c.max_concurrent_child_sessions
          AND (c.phase != 'start' OR (
            c.max_concurrent_sessions = c.active_sessions_at_start
            AND c.max_concurrent_root_sessions = c.root_sessions_at_start
            AND c.max_concurrent_child_sessions = c.child_sessions_at_start
          )) THEN 'trusted'
         ELSE 'invalid_storage'
       END AS quality,
       c.quality_reason
FROM events e LEFT JOIN concurrency_details c ON c.event_id = e.event_id
WHERE e.event IN ('session_concurrency', 'session_start', 'session_end', 'session_crash');

-- Includes both starts and ends. Start peaks are lower-bound observations,
-- not completed-session peaks. Runtime CI is excluded, not CI-built releases.
CREATE VIEW IF NOT EXISTS trusted_concurrency_events AS
SELECT * FROM concurrency_event_quality
WHERE event = 'session_concurrency' AND quality = 'trusted'
  AND is_ci = 0 AND runtime_is_ci = 0;

-- Desktop self-update outcomes (0029).
CREATE TABLE IF NOT EXISTS desktop_update_details (
    event_id TEXT PRIMARY KEY, install_kind TEXT, update_outcome TEXT, update_failure_stage TEXT,
    FOREIGN KEY (event_id) REFERENCES events(event_id)
);
CREATE INDEX IF NOT EXISTS idx_desktop_update_details_kind_outcome ON desktop_update_details(install_kind, update_outcome);

-- Serving-model rollups omit installation IDs except in daily_user_model_usage_v2.
CREATE TABLE IF NOT EXISTS daily_model_usage (
    usage_date TEXT NOT NULL, source TEXT NOT NULL, provider TEXT NOT NULL, model TEXT NOT NULL,
    build_channel TEXT NOT NULL DEFAULT '', is_ci INTEGER NOT NULL DEFAULT 0,
    responses INTEGER NOT NULL DEFAULT 0, input_tokens INTEGER NOT NULL DEFAULT 0, output_tokens INTEGER NOT NULL DEFAULT 0,
    cache_read_input_tokens INTEGER NOT NULL DEFAULT 0, cache_creation_input_tokens INTEGER NOT NULL DEFAULT 0,
    total_tokens INTEGER NOT NULL DEFAULT 0, updated_at TEXT NOT NULL DEFAULT (datetime('now')),
    PRIMARY KEY (usage_date, source, provider, model, build_channel, is_ci)
);
CREATE INDEX IF NOT EXISTS idx_daily_model_usage_date ON daily_model_usage(usage_date);

CREATE TABLE IF NOT EXISTS daily_model_usage_v2 (
    usage_date TEXT NOT NULL, source TEXT NOT NULL, provider TEXT NOT NULL, model TEXT NOT NULL,
    build_channel TEXT NOT NULL DEFAULT '', is_ci INTEGER NOT NULL DEFAULT 0,
    responses INTEGER NOT NULL DEFAULT 0, input_tokens INTEGER NOT NULL DEFAULT 0, output_tokens INTEGER NOT NULL DEFAULT 0,
    cache_read_input_tokens INTEGER NOT NULL DEFAULT 0, cache_creation_input_tokens INTEGER NOT NULL DEFAULT 0,
    total_tokens INTEGER NOT NULL DEFAULT 0, updated_at TEXT NOT NULL DEFAULT (datetime('now')),
    PRIMARY KEY (usage_date, source, provider, model, build_channel, is_ci)
);
CREATE INDEX IF NOT EXISTS idx_daily_model_usage_v2_date ON daily_model_usage_v2(usage_date);

CREATE TABLE IF NOT EXISTS daily_user_model_usage_v2 (
    usage_date TEXT NOT NULL, telemetry_id TEXT NOT NULL, model TEXT NOT NULL,
    build_channel TEXT NOT NULL DEFAULT '', is_ci INTEGER NOT NULL DEFAULT 0,
    responses INTEGER NOT NULL DEFAULT 0, input_tokens INTEGER NOT NULL DEFAULT 0, output_tokens INTEGER NOT NULL DEFAULT 0,
    cache_read_input_tokens INTEGER NOT NULL DEFAULT 0, cache_creation_input_tokens INTEGER NOT NULL DEFAULT 0,
    total_tokens INTEGER NOT NULL DEFAULT 0, updated_at TEXT NOT NULL DEFAULT (datetime('now')),
    PRIMARY KEY (usage_date, telemetry_id, model, build_channel, is_ci)
);
CREATE INDEX IF NOT EXISTS idx_daily_user_model_usage_v2_date ON daily_user_model_usage_v2(usage_date);
CREATE INDEX IF NOT EXISTS idx_daily_user_model_usage_v2_user ON daily_user_model_usage_v2(telemetry_id, usage_date);

-- Receipts deduplicate retries for eight days. Timestamped reports expire after seven.
CREATE TABLE IF NOT EXISTS daily_model_attribution_v1 (
    usage_contract_version INTEGER NOT NULL, usage_date TEXT NOT NULL,
    source TEXT NOT NULL, provider TEXT NOT NULL, model TEXT NOT NULL,
    requested_model TEXT NOT NULL, resolved_model TEXT NOT NULL DEFAULT '',
    build_channel TEXT NOT NULL DEFAULT '', is_ci INTEGER NOT NULL DEFAULT 0,
    responses INTEGER NOT NULL DEFAULT 0, input_tokens INTEGER NOT NULL DEFAULT 0, output_tokens INTEGER NOT NULL DEFAULT 0,
    cache_read_input_tokens INTEGER NOT NULL DEFAULT 0, cache_creation_input_tokens INTEGER NOT NULL DEFAULT 0,
    total_tokens INTEGER NOT NULL DEFAULT 0, updated_at TEXT NOT NULL DEFAULT (datetime('now')),
    PRIMARY KEY (usage_contract_version, usage_date, source, provider, model,
      requested_model, resolved_model, build_channel, is_ci)
);
CREATE INDEX IF NOT EXISTS idx_daily_model_attribution_v1_date ON daily_model_attribution_v1(usage_date);

CREATE TABLE IF NOT EXISTS usage_report_ledger (
    receipt_key BLOB NOT NULL, created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    usage_contract_version INTEGER NOT NULL DEFAULT 1,
    -- Transient bounded metadata, cleared after the atomic attribution rollup.
    telemetry_id TEXT, requested_model TEXT, resolved_model TEXT,
    usage_date TEXT, source TEXT, provider TEXT, model TEXT,
    build_channel TEXT, is_ci INTEGER, responses INTEGER,
    input_tokens INTEGER, output_tokens INTEGER,
    cache_read_input_tokens INTEGER, cache_creation_input_tokens INTEGER, total_tokens INTEGER,
    PRIMARY KEY (receipt_key)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS idx_usage_report_ledger_created ON usage_report_ledger(created_at);
CREATE TRIGGER IF NOT EXISTS usage_report_rollup AFTER INSERT ON usage_report_ledger
WHEN NEW.usage_contract_version = 1
BEGIN
    INSERT INTO daily_model_usage (
      usage_date, source, provider, model, build_channel, is_ci, responses,
      input_tokens, output_tokens, cache_read_input_tokens, cache_creation_input_tokens, total_tokens
    ) VALUES (
      NEW.usage_date, NEW.source, NEW.provider, NEW.model, NEW.build_channel, NEW.is_ci, NEW.responses,
      NEW.input_tokens, NEW.output_tokens, NEW.cache_read_input_tokens, NEW.cache_creation_input_tokens, NEW.total_tokens
    ) ON CONFLICT(usage_date, source, provider, model, build_channel, is_ci) DO UPDATE SET
      responses = responses + excluded.responses,
      input_tokens = input_tokens + excluded.input_tokens,
      output_tokens = output_tokens + excluded.output_tokens,
      cache_read_input_tokens = cache_read_input_tokens + excluded.cache_read_input_tokens,
      cache_creation_input_tokens = cache_creation_input_tokens + excluded.cache_creation_input_tokens,
      total_tokens = total_tokens + excluded.total_tokens,
      updated_at = datetime('now');
    INSERT INTO daily_model_attribution_v1 (
      usage_contract_version, usage_date, source, provider, model, requested_model, resolved_model,
      build_channel, is_ci, responses, input_tokens, output_tokens, cache_read_input_tokens,
      cache_creation_input_tokens, total_tokens
    ) SELECT NEW.usage_contract_version, NEW.usage_date, NEW.source, NEW.provider, NEW.model,
      COALESCE(NEW.requested_model, NEW.model), COALESCE(NEW.resolved_model, ''),
      NEW.build_channel, NEW.is_ci, NEW.responses, NEW.input_tokens, NEW.output_tokens,
      NEW.cache_read_input_tokens, NEW.cache_creation_input_tokens, NEW.total_tokens
    WHERE NEW.requested_model IS NOT NULL OR NEW.resolved_model IS NOT NULL
    ON CONFLICT(usage_contract_version, usage_date, source, provider, model,
      requested_model, resolved_model, build_channel, is_ci) DO UPDATE SET
      responses = responses + excluded.responses,
      input_tokens = input_tokens + excluded.input_tokens,
      output_tokens = output_tokens + excluded.output_tokens,
      cache_read_input_tokens = cache_read_input_tokens + excluded.cache_read_input_tokens,
      cache_creation_input_tokens = cache_creation_input_tokens + excluded.cache_creation_input_tokens,
      total_tokens = total_tokens + excluded.total_tokens,
      updated_at = datetime('now');
    -- Drop transient payload after atomic rollups, retaining only receipt keys.
    UPDATE usage_report_ledger SET telemetry_id=NULL, requested_model=NULL, resolved_model=NULL,
      usage_date=NULL, source=NULL, provider=NULL, model=NULL,
      build_channel=NULL, is_ci=NULL, responses=NULL, input_tokens=NULL, output_tokens=NULL,
      cache_read_input_tokens=NULL, cache_creation_input_tokens=NULL, total_tokens=NULL
      WHERE receipt_key=NEW.receipt_key;
END;
CREATE TRIGGER IF NOT EXISTS usage_report_rollup_v2 AFTER INSERT ON usage_report_ledger
WHEN NEW.usage_contract_version = 2
BEGIN
    INSERT INTO daily_model_usage_v2 (
      usage_date, source, provider, model, build_channel, is_ci, responses,
      input_tokens, output_tokens, cache_read_input_tokens, cache_creation_input_tokens, total_tokens
    ) VALUES (
      NEW.usage_date, NEW.source, NEW.provider, NEW.model, NEW.build_channel, NEW.is_ci, NEW.responses,
      NEW.input_tokens, NEW.output_tokens, NEW.cache_read_input_tokens, NEW.cache_creation_input_tokens, NEW.total_tokens
    ) ON CONFLICT(usage_date, source, provider, model, build_channel, is_ci) DO UPDATE SET
      responses = responses + excluded.responses,
      input_tokens = input_tokens + excluded.input_tokens,
      output_tokens = output_tokens + excluded.output_tokens,
      cache_read_input_tokens = cache_read_input_tokens + excluded.cache_read_input_tokens,
      cache_creation_input_tokens = cache_creation_input_tokens + excluded.cache_creation_input_tokens,
      total_tokens = total_tokens + excluded.total_tokens,
      updated_at = datetime('now');
    INSERT INTO daily_user_model_usage_v2 (
      usage_date, telemetry_id, model, build_channel, is_ci, responses,
      input_tokens, output_tokens, cache_read_input_tokens, cache_creation_input_tokens, total_tokens
    ) SELECT NEW.usage_date, NEW.telemetry_id, NEW.model, NEW.build_channel, NEW.is_ci, NEW.responses,
      NEW.input_tokens, NEW.output_tokens, NEW.cache_read_input_tokens, NEW.cache_creation_input_tokens, NEW.total_tokens
    WHERE NEW.telemetry_id IS NOT NULL AND NEW.telemetry_id != ''
    ON CONFLICT(usage_date, telemetry_id, model, build_channel, is_ci) DO UPDATE SET
      responses = responses + excluded.responses,
      input_tokens = input_tokens + excluded.input_tokens,
      output_tokens = output_tokens + excluded.output_tokens,
      cache_read_input_tokens = cache_read_input_tokens + excluded.cache_read_input_tokens,
      cache_creation_input_tokens = cache_creation_input_tokens + excluded.cache_creation_input_tokens,
      total_tokens = total_tokens + excluded.total_tokens,
      updated_at = datetime('now');
    INSERT INTO daily_model_attribution_v1 (
      usage_contract_version, usage_date, source, provider, model, requested_model, resolved_model,
      build_channel, is_ci, responses, input_tokens, output_tokens, cache_read_input_tokens,
      cache_creation_input_tokens, total_tokens
    ) SELECT NEW.usage_contract_version, NEW.usage_date, NEW.source, NEW.provider, NEW.model,
      COALESCE(NEW.requested_model, NEW.model), COALESCE(NEW.resolved_model, ''),
      NEW.build_channel, NEW.is_ci, NEW.responses, NEW.input_tokens, NEW.output_tokens,
      NEW.cache_read_input_tokens, NEW.cache_creation_input_tokens, NEW.total_tokens
    WHERE NEW.requested_model IS NOT NULL OR NEW.resolved_model IS NOT NULL
    ON CONFLICT(usage_contract_version, usage_date, source, provider, model,
      requested_model, resolved_model, build_channel, is_ci) DO UPDATE SET
      responses = responses + excluded.responses,
      input_tokens = input_tokens + excluded.input_tokens,
      output_tokens = output_tokens + excluded.output_tokens,
      cache_read_input_tokens = cache_read_input_tokens + excluded.cache_read_input_tokens,
      cache_creation_input_tokens = cache_creation_input_tokens + excluded.cache_creation_input_tokens,
      total_tokens = total_tokens + excluded.total_tokens,
      updated_at = datetime('now');
    -- Drop transient payload after atomic rollups, retaining only receipt keys.
    UPDATE usage_report_ledger SET telemetry_id=NULL, requested_model=NULL, resolved_model=NULL,
      usage_date=NULL, source=NULL, provider=NULL, model=NULL,
      build_channel=NULL, is_ci=NULL, responses=NULL, input_tokens=NULL, output_tokens=NULL,
      cache_read_input_tokens=NULL, cache_creation_input_tokens=NULL, total_tokens=NULL
      WHERE receipt_key=NEW.receipt_key;
END;
