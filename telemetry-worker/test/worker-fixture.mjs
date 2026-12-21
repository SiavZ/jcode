// Purpose: Provide synthetic event requests and recording D1, Analytics Engine and execution context fixtures.
// Invariants: Each binding records its own calls and injected database plans control size, changes and failures.
// Outbound module/file tree:
// telemetry-worker/test/worker-fixture.mjs
// └── none
// Inbound consuming file tree:
// telemetry-worker/test/worker-fixture.mjs
// ├── telemetry-worker/test/event-details.test.mjs
// ├── telemetry-worker/test/retention.test.mjs
// ├── telemetry-worker/test/transcript.test.mjs
// ├── telemetry-worker/test/web.test.mjs
// └── telemetry-worker/test/worker.test.mjs
export const EVENT_URL = "https://telemetry.example/v1/event";

export function makeBody(overrides = {}) {
  return {
    id: "11111111-2222-3333-4444-555555555555",
    event: "onboarding_step",
    version: "0.0.0-test",
    os: "linux",
    arch: "x86_64",
    step: "auth_failed",
    auth_provider: "testprov",
    auth_method: "oauth",
    auth_failure_reason: "callback_timeout",
    ...overrides,
  };
}

export function postRequest(body, url = EVENT_URL) {
  return new Request(url, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
}

// Minimal D1 mock. `plan` lets tests fail specific statements or set the
// reported database size.
export function makeDb(plan = {}) {
  const executed = [];
  const sizeAfter = plan.sizeAfter ?? 1000;
  return {
    executed,
    prepare(sql) {
      return {
        bind(...values) {
          return {
            async run() {
              executed.push({ sql, values });
              if (plan.beforeRun) plan.beforeRun(sql, values);
              if (plan.failInserts && /^INSERT/i.test(sql.trim())) {
                throw new Error(plan.failureMessage || "generic transient error");
              }
              return { meta: { changes: /^DELETE/i.test(sql.trim()) ? (plan.deleteChanges ?? 0)
                : /^UPDATE/i.test(sql.trim()) ? (plan.updateChanges ?? 1) : 1, size_after: sizeAfter } };
            },
            async all() {
              executed.push({ sql, values });
              return { results: [] };
            },
          };
        },
        async run() {
          executed.push({ sql, values: [] });
          return { meta: { changes: 0, size_after: sizeAfter } };
        },
        async all() {
          executed.push({ sql, values: [] });
          // PRAGMA table_info: report every column the worker may reference.
          if (/table_info\(web_details\)/.test(sql)) {
            return {
              results: [
                "event_id", "path", "referrer", "visitor_id", "utm_source",
                "utm_medium", "utm_campaign", "cta", "metric_name",
                "metric_value", "rating", "error_kind", "pageview_id",
                "conversion_id", "placement", "install_method",
              ].map((name) => ({ name })),
            };
          }
          if (/table_info\(install_details\)/.test(sql)) {
            return {
              results: [
                "event_id", "conversion_id", "stage", "outcome", "source",
                "placement", "install_method", "failure_stage",
              ].map((name) => ({ name })),
            };
          }
          if (/table_info\(discovery_details\)/.test(sql)) {
            return {
              results: [
                "event_id", "request_id", "phase", "category", "selected_tool",
                "outcome", "failure_reason", "http_status", "latency_ms",
                "response_bytes", "result_count", "query_present",
                "reason_present", "custom_endpoint", "benchmark_run",
              ].map((name) => ({ name })),
            };
          }
          if (/table_info\(todo_session_details\)/.test(sql)) {
            return {
              results: [
                "event_id", "correlation_id", "session_end_reason",
                "todos_created", "todos_completed", "todos_abandoned", "todo_updates",
                "groups_completed", "groups_total", "max_todo_list_size",
                "confidence_min", "confidence_mean", "confidence_count",
                "completion_confidence_min", "completion_confidence_mean",
                "completion_confidence_count", "understands_user_intent_min",
                "understands_user_intent_mean", "understands_user_intent_count",
                "closed_feedback_loop_min", "closed_feedback_loop_mean",
                "closed_feedback_loop_count", "end_to_end_ownership_min",
                "end_to_end_ownership_mean", "end_to_end_ownership_count",
              ].map((name) => ({ name })),
            };
          }
          if (/table_info\(session_details\)/.test(sql)) {
            return {
              results: [
                "event_id", "max_concurrent_sessions", "multi_sessioned",
                "tool_cat_read_search", "tool_cat_write", "tool_cat_other",
                "tool_cat_todo", "feature_todo_used",
                "todo_gate_ownership_count", "todo_gate_hill_count",
                "todo_gate_completion_count", "todo_gate_spike_count",
              ].map((name) => ({ name })),
            };
          }
          if (/table_info\(turn_details\)/.test(sql)) {
            return {
              results: [
                "event_id", "turn_index", "turn_success",
                "input_tokens", "output_tokens", "total_tokens",
                "tool_cat_read_search", "tool_cat_write", "tool_cat_other",
                "tool_cat_todo", "feature_todo_used",
                "todo_gate_ownership_count", "todo_gate_hill_count",
                "todo_gate_completion_count", "todo_gate_spike_count",
              ].map((name) => ({ name })),
            };
          }
          if (/table_info/.test(sql)) {
            return {
              results: [
                "telemetry_id", "event", "version", "os", "arch", "step",
                "auth_provider", "auth_method", "auth_failure_reason",
                "milestone_elapsed_ms", "event_id", "session_id",
                "schema_version", "build_channel", "is_git_checkout", "is_ci",
                "ran_from_cargo", "account_id", "tier", "model_start",
                "from_version",
              ].map((name) => ({ name })),
            };
          }
          return { results: [] };
        },
      };
    },
  };
}

export function makeFirehose() {
  const points = [];
  return {
    points,
    writeDataPoint(point) {
      points.push(point);
    },
  };
}

export function makeCtx() {
  const waited = [];
  return {
    waited,
    waitUntil(promise) {
      waited.push(promise);
    },
  };
}

// Position of `column` in an `INSERT ... (col1, col2, ...) VALUES` statement,
// matching the bound values array. Returns -1 when the column is absent.
export function columnIndex(sql, column) {
  const match = sql.match(/\(([^)]+)\)\s*VALUES/i);
  if (!match) return -1;
  return match[1].split(",").map((name) => name.trim()).indexOf(column);
}
