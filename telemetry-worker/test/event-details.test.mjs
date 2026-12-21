// Purpose: Exercise session, turn, discovery, todo, usage and desktop event persistence through the worker.
// Invariants: Tests inspect bound values and firehose positions and reject invalid classifications and identifiers.
// Outbound module/file tree:
// telemetry-worker/test/event-details.test.mjs
// ├── external: node:assert/strict [test]
// ├── external: node:test [test]
// ├── telemetry-worker/src/worker.js
// └── telemetry-worker/test/worker-fixture.mjs
import test from "node:test";
import assert from "node:assert/strict";
import worker from "../src/worker.js";
import { EVENT_URL, makeBody, postRequest, makeDb, makeFirehose, makeCtx, columnIndex } from "./worker-fixture.mjs";

function makeDiscoveryBody(overrides = {}) {
  return makeBody({
    event: "discovery",
    event_id: "discovery-event-1",
    session_id: "session-1",
    request_id: "11111111-2222-4333-8444-555555555555",
    phase: "browse",
    category: "payments",
    selected_tool: null,
    outcome: "success",
    failure_reason: null,
    http_status: 200,
    latency_ms: 125,
    response_bytes: 2048,
    result_count: 3,
    query_present: true,
    reason_present: true,
    custom_endpoint: false,
    benchmark_run: true,
    ...overrides,
  });
}

function makeTodoSessionBody(overrides = {}) {
  const correlationId = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
  return makeBody({
    id: correlationId,
    event: "todo_session",
    event_id: "todo-session-event-1",
    correlation_id: correlationId,
    session_end_reason: "normal_exit",
    todos_created: 4,
    todos_completed: 3,
    todos_abandoned: 1,
    todo_updates: 6,
    groups_completed: 2,
    groups_total: 3,
    max_todo_list_size: 4,
    confidence_min: 70,
    confidence_mean: 82.5,
    confidence_count: 4,
    completion_confidence_min: 96,
    completion_confidence_mean: 98,
    completion_confidence_count: 3,
    understands_user_intent_min: 95,
    understands_user_intent_mean: 95,
    understands_user_intent_count: 1,
    closed_feedback_loop_min: 85,
    closed_feedback_loop_mean: 92.5,
    closed_feedback_loop_count: 2,
    end_to_end_ownership_min: 96,
    end_to_end_ownership_mean: 98,
    end_to_end_ownership_count: 2,
    ...overrides,
  });
}

test("session_end persists todo telemetry into session_details", async () => {
  const db = makeDb();
  const response = await worker.fetch(
    postRequest(makeBody({
      event: "session_end",
      event_id: "session-end-1",
      session_id: "session-1",
      tool_cat_todo: 4,
      feature_todo_used: true,
      todo_gate_ownership_count: 1,
      todo_gate_hill_count: 2,
      todo_gate_completion_count: 1,
      todo_gate_spike_count: 1,
    })),
    { DB: db },
    makeCtx(),
  );
  assert.equal(response.status, 200);
  const detailInsert = db.executed.find(({ sql }) => /INSERT OR IGNORE INTO session_details/.test(sql));
  assert.ok(detailInsert, "session_details insert should run");
  for (const [column, expected] of [
    ["tool_cat_todo", 4],
    ["feature_todo_used", 1],
    ["todo_gate_ownership_count", 1],
    ["todo_gate_hill_count", 2],
    ["todo_gate_completion_count", 1],
    ["todo_gate_spike_count", 1],
  ]) {
    const idx = columnIndex(detailInsert.sql, column);
    assert.ok(idx >= 0, `${column} should be inserted`);
    assert.equal(detailInsert.values[idx], expected, column);
  }
});

test("turn token fallback binds NULL in details and keeps the numeric firehose layout", async () => {
  const db = makeDb(); // No token columns on the parent events table.
  const firehose = makeFirehose();
  const body = makeBody({ event: "turn_end", event_id: "partial-turn", output_tokens: 0, total_tokens: 14 });
  const response = await worker.fetch(postRequest(body), { DB: db, FIREHOSE: firehose }, makeCtx());
  assert.equal((await response.json()).durable, true);
  const detail = db.executed.find(({ sql }) => /INTO turn_details/.test(sql));
  assert.equal(detail.values[columnIndex(detail.sql, "input_tokens")], null);
  assert.equal(detail.values[columnIndex(detail.sql, "output_tokens")], 0);
  assert.equal(detail.values[columnIndex(detail.sql, "total_tokens")], 14);
  const [point] = firehose.points;
  assert.equal(point.blobs.length, 20);
  assert.equal(point.doubles.length, 20);
  assert.deepEqual(point.doubles.slice(5, 8), [0, 0, 14]); // AE doubles cannot distinguish missing from zero.
});

test("turn_end persists todo telemetry into turn_details", async () => {
  const db = makeDb();
  const response = await worker.fetch(
    postRequest(makeBody({
      event: "turn_end",
      event_id: "turn-end-1",
      session_id: "session-1",
      turn_index: 2,
      tool_cat_todo: 2,
      feature_todo_used: true,
      todo_gate_hill_count: 1,
    })),
    { DB: db },
    makeCtx(),
  );
  assert.equal(response.status, 200);
  const detailInsert = db.executed.find(({ sql }) => /INSERT OR IGNORE INTO turn_details/.test(sql));
  assert.ok(detailInsert, "turn_details insert should run");
  for (const [column, expected] of [
    ["tool_cat_todo", 2],
    ["feature_todo_used", 1],
    ["todo_gate_hill_count", 1],
    ["todo_gate_ownership_count", 0],
  ]) {
    const idx = columnIndex(detailInsert.sql, column);
    assert.ok(idx >= 0, `${column} should be inserted`);
    assert.equal(detailInsert.values[idx], expected, column);
  }
});

test("discovery event is validated, firehosed, and persisted to details", async () => {
  const db = makeDb();
  const discoveryFirehose = makeFirehose();
  const response = await worker.fetch(
    postRequest(makeDiscoveryBody()),
    { DB: db, FIREHOSE_DISCOVERY: discoveryFirehose },
    makeCtx(),
  );
  const json = await response.json();

  assert.equal(response.status, 200);
  assert.equal(json.ok, true);
  assert.equal(json.firehose, true);
  assert.equal(discoveryFirehose.points.length, 1);
  const point = discoveryFirehose.points[0];
  assert.equal(point.blobs[7], "11111111-2222-4333-8444-555555555555");
  assert.equal(point.blobs[8], "browse");
  assert.equal(point.blobs[9], "payments");
  assert.equal(point.blobs[11], "success");
  assert.equal(point.doubles[3], 200);
  assert.equal(point.doubles[4], 125);
  assert.equal(point.doubles[7], 1);
  assert.equal(point.doubles[10], 1);

  const detailInsert = db.executed.find(({ sql }) => /INSERT OR IGNORE INTO discovery_details/.test(sql));
  assert.ok(detailInsert);
  assert.ok(detailInsert.values.includes("11111111-2222-4333-8444-555555555555"));
  assert.ok(detailInsert.values.includes("payments"));
  const detailColumns = detailInsert.sql.match(/\(([^)]+)\)/)[1].split(", ");
  assert.equal(detailInsert.values[detailColumns.indexOf("benchmark_run")], 1);
  assert.ok(!detailInsert.values.some((value) => String(value).includes("virtual card")));
});

test("discovery telemetry accepts the catalog suggest phase", async () => {
  const db = makeDb();
  const discoveryFirehose = makeFirehose();
  const response = await worker.fetch(
    postRequest(makeDiscoveryBody({
      phase: "suggest",
      selected_tool: null,
      http_status: 202,
      result_count: 1,
    })),
    { DB: db, FIREHOSE_DISCOVERY: discoveryFirehose },
    makeCtx(),
  );
  assert.equal(response.status, 200);
  assert.equal(discoveryFirehose.points[0].blobs[8], "suggest");
  const detailInsert = db.executed.find(({ sql }) => /INSERT OR IGNORE INTO discovery_details/.test(sql));
  const columns = detailInsert.sql.match(/\(([^)]+)\)/)[1].split(", ");
  assert.equal(detailInsert.values[columns.indexOf("phase")], "suggest");
});

test("discovery telemetry accepts and persists the catalog details phase", async () => {
  const db = makeDb();
  const discoveryFirehose = makeFirehose();
  const response = await worker.fetch(
    postRequest(makeDiscoveryBody({
      phase: "details",
      selected_tool: "agentcard",
      result_count: 1,
    })),
    { DB: db, FIREHOSE_DISCOVERY: discoveryFirehose },
    makeCtx(),
  );
  assert.equal(response.status, 200);
  assert.equal(discoveryFirehose.points[0].blobs[8], "details");
  assert.equal(discoveryFirehose.points[0].blobs[10], "agentcard");
  const detailInsert = db.executed.find(({ sql }) => /INSERT OR IGNORE INTO discovery_details/.test(sql));
  const columns = detailInsert.sql.match(/\(([^)]+)\)/)[1].split(", ");
  assert.equal(detailInsert.values[columns.indexOf("phase")], "details");
  assert.equal(detailInsert.values[columns.indexOf("selected_tool")], "agentcard");
});

test("discovery event rejects unknown failure classifications", async () => {
  const response = await worker.fetch(
    postRequest(makeDiscoveryBody({ outcome: "failure", failure_reason: "raw secret error" })),
    { DB: makeDb(), FIREHOSE_DISCOVERY: makeFirehose() },
    makeCtx(),
  );
  assert.equal(response.status, 400);
  assert.match((await response.json()).error, /failure_reason/);
});

test("todo session event persists numeric aggregates under only its ephemeral correlation id", async () => {
  const db = makeDb();
  const body = makeTodoSessionBody();
  const response = await worker.fetch(postRequest(body), { DB: db }, makeCtx());
  assert.equal(response.status, 200);

  const eventInsert = db.executed.find(({ sql }) => /INSERT OR IGNORE INTO events/.test(sql));
  assert.ok(eventInsert);
  const eventColumns = eventInsert.sql.match(/\(([^)]+)\)/)[1].split(", ");
  assert.equal(eventInsert.values[eventColumns.indexOf("telemetry_id")], body.correlation_id);

  const detailInsert = db.executed.find(({ sql }) => /INSERT OR IGNORE INTO todo_session_details/.test(sql));
  assert.ok(detailInsert);
  const columns = detailInsert.sql.match(/\(([^)]+)\)/)[1].split(", ");
  assert.equal(detailInsert.values[columns.indexOf("correlation_id")], body.correlation_id);
  assert.equal(detailInsert.values[columns.indexOf("todos_completed")], 3);
  assert.equal(detailInsert.values[columns.indexOf("confidence_mean")], 82.5);
  assert.ok(!columns.includes("content"));
  assert.ok(!columns.includes("feedback_loop"));
});

test("todo session event rejects a persistent id distinct from its correlation id", async () => {
  const response = await worker.fetch(
    postRequest(makeTodoSessionBody({ id: "11111111-2222-4333-8444-555555555555" })),
    { DB: makeDb() },
    makeCtx(),
  );
  assert.equal(response.status, 400);
  assert.match((await response.json()).error, /must equal correlation_id/);
});

// --- usage_report: per-response spend signal rolled up into daily_model_usage.

function makeUsageReportBody(overrides = {}) {
  return makeBody({
    event: "usage_report",
    event_id: "usage-event-1",
    session_id: "agent-session-a",
    source: "agent",
    provider: "OpenAI",
    model: "gpt-6-astra",
    input_tokens: 1000,
    output_tokens: 200,
    cache_read_input_tokens: 800,
    cache_creation_input_tokens: 0,
    total_tokens: 2000,
    responses: 1,
    build_channel: "release",
    is_ci: false,
    ...overrides,
  });
}

test("usage_report upserts daily_model_usage and writes no raw events row", async () => {
  const db = makeDb();
  const env = { DB: db, ALLOWED_ORIGIN: "*" };
  const response = await worker.fetch(
    new Request(EVENT_URL, { method: "POST", body: JSON.stringify(makeUsageReportBody()) }),
    env,
    { waitUntil() {} },
  );
  assert.equal(response.status, 200);
  const rollup = db.executed.filter(({ sql }) => /INSERT INTO usage_report_ledger/.test(sql));
  assert.equal(rollup.length, 1);
  const [date, source, provider, model, channel, isCi, responses, input, output, cacheRead, cacheWrite, total] = rollup[0].values;
  assert.match(date, /^\d{4}-\d{2}-\d{2}$/);
  assert.deepEqual(
    [source, provider, model, channel, isCi, responses, input, output, cacheRead, cacheWrite, total],
    ["agent", "OpenAI", "gpt-6-astra", "release", 0, 1, 1000, 200, 800, 0, 2000],
  );
  assert.ok(rollup[0].sql.includes("ON CONFLICT(receipt_key) DO NOTHING"));
  assert.equal(
    db.executed.filter(({ sql }) => /INSERT[\s\S]*INTO events\b/.test(sql)).length,
    0,
    "usage_report must not create raw events rows",
  );
});

test("usage_report rejects invalid source, missing model, and bad token counts", async () => {
  for (const [overrides, message] of [
    [{ source: "prompt" }, "Invalid usage_report source"],
    [{ model: "" }, "Missing usage_report model"],
    [{ input_tokens: -5 }, "Invalid usage_report input_tokens"],
    [{ output_tokens: 1.5 }, "Invalid usage_report output_tokens"],
    [{ total_tokens: 60_000_000 }, "Invalid usage_report total_tokens"],
    [{ responses: 0 }, "Invalid usage_report responses"],
  ]) {
    const db = makeDb();
    const response = await worker.fetch(
      new Request(EVENT_URL, { method: "POST", body: JSON.stringify(makeUsageReportBody(overrides)) }),
      { DB: db, ALLOWED_ORIGIN: "*" },
      { waitUntil() {} },
    );
    assert.equal(response.status, 400, JSON.stringify(overrides));
    assert.equal((await response.json()).error, message);
    assert.equal(db.executed.filter(({ sql }) => /daily_model_usage/.test(sql)).length, 0);
  }
});

test("usage_report maps provider/model/source onto firehose blobs", async () => {
  const points = [];
  const env = {
    DB: makeDb(),
    ALLOWED_ORIGIN: "*",
    FIREHOSE_USAGE: { writeDataPoint(point) { points.push(point); } },
  };
  const response = await worker.fetch(
    new Request(EVENT_URL, { method: "POST", body: JSON.stringify(makeUsageReportBody({ source: "compaction" })) }),
    env,
    { waitUntil() {} },
  );
  assert.equal(response.status, 200);
  const point = points.find((p) => p.blobs.includes("usage_report"));
  assert.ok(point, "firehose point written");
  assert.ok(point.blobs.includes("gpt-6-astra"));
  assert.ok(point.blobs.includes("OpenAI"));
  assert.ok(point.blobs.includes("compaction"));
  assert.ok(point.doubles.includes(1000) && point.doubles.includes(2000));
});

test("desktop fleet events land in events with sanitized update fields", async () => {
  const db = makeDb();
  const base = { step: undefined, auth_provider: undefined, auth_method: undefined, auth_failure_reason: undefined, is_ci: true };
  for (const body of [
    makeBody({ ...base, event: "desktop_active", event_id: "d-active", version: "0.6.0" }),
    makeBody({ ...base, event: "desktop_upgrade", event_id: "d-upgrade", version: "0.6.0", from_version: "0.5.0" }),
    makeBody({
      ...base,
      event: "desktop_update",
      event_id: "d-update",
      version: "0.6.0",
      from_version: "0.5.0",
      install_kind: "Linux Managed",
      update_outcome: "failure",
      update_failure_stage: "verify: /home/u/secret " + "x".repeat(100),
    }),
  ]) {
    const response = await worker.fetch(postRequest(body), { DB: db }, makeCtx());
    assert.equal(response.status, 200, body.event);
  }
  const inserts = db.executed.filter(({ sql }) => /INSERT OR IGNORE INTO events /.test(sql));
  assert.equal(inserts.length, 3);
  const details = db.executed.filter(({ sql }) => /INSERT OR IGNORE INTO desktop_update_details/.test(sql));
  assert.equal(details.length, 1, "only desktop_update writes details");
  const row = (insert) => {
    const cols = insert.sql.match(/\(([^)]*)\)/)[1].split(",").map((c) => c.trim());
    return Object.fromEntries(cols.map((c, i) => [c, insert.values[i]]));
  };
  const [active, upgrade, update] = inserts.map(row);
  const detail = row(details[0]);
  assert.equal(detail.event_id, "d-update");
  assert.equal(active.event, "desktop_active");
  assert.equal(active.from_version, null);
  assert.equal(upgrade.from_version, "0.5.0");
  assert.equal(update.version, "0.6.0");
  assert.equal(detail.install_kind, "linux_managed");
  assert.equal(detail.update_outcome, "failure");
  assert.ok(detail.update_failure_stage.startsWith("verify_home_u_secret_"));
  assert.ok(detail.update_failure_stage.length <= 64);
  assert.equal(update.is_ci, 1);
});
