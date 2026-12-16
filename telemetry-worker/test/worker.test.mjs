// Purpose: Check dual writes, bulk routing, subscription links and geographic activity.
// Invariants: Synthetic requests verify stored values, main database rollups and edge-only country attribution.
// Outbound module/file tree:
// telemetry-worker/test/worker.test.mjs
// ├── external: node:assert/strict [test]
// ├── external: node:test [test]
// ├── telemetry-worker/src/worker.js
// └── telemetry-worker/test/worker-fixture.mjs
import test from "node:test";
import assert from "node:assert/strict";
import worker from "../src/worker.js";
import { EVENT_URL, makeBody, postRequest, makeDb, makeFirehose, makeCtx, columnIndex } from "./worker-fixture.mjs";

test("event is dual-written: firehose point + D1 insert", async () => {
  const db = makeDb();
  const firehose = makeFirehose();
  const ctx = makeCtx();

  const response = await worker.fetch(postRequest(makeBody()), { DB: db, FIREHOSE: firehose }, ctx);
  const json = await response.json();

  assert.equal(response.status, 200);
  assert.equal(json.ok, true);
  assert.equal(json.durable, true);
  assert.equal(json.firehose, true);

  assert.equal(firehose.points.length, 1);
  const point = firehose.points[0];
  // index1 = telemetry_id (sampling key)
  assert.deepEqual(point.indexes, ["11111111-2222-3333-4444-555555555555"]);
  // FIREHOSE_SCHEMA blob positions (append-only contract):
  assert.equal(point.blobs[0], "onboarding_step"); // blob1 = event
  assert.equal(point.blobs[7], "auth_failed"); // blob8 = step
  assert.equal(point.blobs[8], "testprov"); // blob9 = auth_provider
  assert.equal(point.blobs[10], "callback_timeout"); // blob11 = auth_failure_reason
  assert.equal(point.blobs.length, 20);
  assert.equal(point.doubles.length, 20);

  assert.ok(db.executed.some(({ sql }) => /INSERT OR IGNORE INTO events/.test(sql)));
});

test("prompt_submitted is accepted and marks meaningful daily activity", async () => {
  const db = makeDb();
  const response = await worker.fetch(
    postRequest(makeBody({
      event: "prompt_submitted",
      event_id: "prompt-1",
      session_id: "session-1",
      turn_index: 1,
      build_channel: "release",
    })),
    { DB: db },
    makeCtx(),
  );

  assert.equal(response.status, 200);
  const eventInsert = db.executed.find(({ sql }) => /INSERT OR IGNORE INTO events/.test(sql));
  assert.ok(eventInsert, "prompt event should be persisted");
  const rollup = db.executed.find(({ sql }) => /INSERT INTO daily_active_users/.test(sql));
  assert.ok(rollup, "prompt event should update daily activity");
  assert.equal(rollup.values[2], 1, "prompt activity should be meaningful");
  assert.equal(rollup.values[4], 1, "release prompt activity should be meaningful release activity");
});

test("bulk families go to DB_BULK while rollups and other events stay in DB", async () => {
  const db = makeDb();
  const bulk = makeDb();
  const env = { DB: db, DB_BULK: bulk };
  const response = await worker.fetch(
    postRequest(makeBody({
      event: "prompt_submitted", event_id: "prompt-bulk-1", session_id: "s", turn_index: 1,
      build_channel: "release",
    })),
    env,
    makeCtx(),
  );
  assert.equal(response.status, 200);
  assert.ok(bulk.executed.some(({ sql }) => /INSERT OR IGNORE INTO events/.test(sql)), "raw row in bulk");
  assert.ok(!db.executed.some(({ sql }) => /INSERT OR IGNORE INTO events/.test(sql)), "no raw row in main");
  assert.ok(db.executed.some(({ sql }) => /INSERT INTO daily_active_users/.test(sql)), "rollup in main");
  assert.ok(!bulk.executed.some(({ sql }) => /daily_active_users/.test(sql)), "no rollup in bulk");

  await worker.fetch(postRequest(makeBody({ event: "onboarding_step", event_id: "ob-1" })), env, makeCtx());
  assert.ok(db.executed.some(({ sql, values }) => /INTO events/.test(sql) && values.includes("onboarding_step")));
});

test("telemetry_opt_out is accepted and persists only coarse metadata", async () => {
  const db = makeDb();
  const response = await worker.fetch(
    postRequest(makeBody({
      event: "telemetry_opt_out",
      event_id: "opt-out-1",
      step: "telemetry_settings",
    })),
    { DB: db },
    makeCtx(),
  );

  assert.equal(response.status, 200);
  const insert = db.executed.find(({ sql }) => /INSERT OR IGNORE INTO events/.test(sql));
  assert.ok(insert, "opt-out event should be persisted");
  assert.ok(columnIndex(insert.sql, "step") >= 0);
  assert.equal(insert.values[columnIndex(insert.sql, "step")], "telemetry_settings");
  assert.equal(columnIndex(insert.sql, "session_id"), -1);
});

test("missing firehose binding degrades gracefully", async () => {
  const db = makeDb();
  const ctx = makeCtx();

  const response = await worker.fetch(postRequest(makeBody()), { DB: db }, ctx);
  const json = await response.json();

  assert.equal(response.status, 200);
  assert.equal(json.ok, true);
  assert.equal(json.durable, true);
  assert.equal(json.firehose, false);
});

test("unknown event type is rejected", async () => {
  const db = makeDb();
  const ctx = makeCtx();
  const response = await worker.fetch(
    postRequest(makeBody({ event: "mystery" })),
    { DB: db },
    ctx,
  );
  assert.equal(response.status, 400);
});

// ---------------------------------------------------------------------------
// Token subscription plan events
// ---------------------------------------------------------------------------

function makeSubscriptionBody(overrides = {}) {
  return makeBody({
    event: "subscription_activated",
    step: undefined,
    auth_provider: undefined,
    auth_method: undefined,
    auth_failure_reason: undefined,
    account_id: "acct_123",
    tier: "plus",
    ...overrides,
  });
}

test("subscription events require account_id", async () => {
  const db = makeDb();
  for (const event of [
    "subscription_login",
    "subscription_activated",
    "subscription_budget_exhausted",
    "subscription_router_error",
    "account_linked",
  ]) {
    const response = await worker.fetch(
      postRequest(makeSubscriptionBody({ event, account_id: undefined })),
      { DB: db },
      makeCtx(),
    );
    assert.equal(response.status, 400, `${event} without account_id rejected`);
  }
});

test("subscription_activated stores account_id and tier", async () => {
  const db = makeDb();
  const response = await worker.fetch(
    postRequest(makeSubscriptionBody()),
    { DB: db },
    makeCtx(),
  );
  assert.equal(response.status, 200);
  const insert = db.executed.find(({ sql }) => /INSERT OR IGNORE INTO events/.test(sql));
  assert.ok(insert.sql.includes("account_id"));
  assert.ok(insert.sql.includes("tier"));
  assert.ok(insert.values.includes("acct_123"));
  assert.ok(insert.values.includes("plus"));
});

test("subscription model is stored in the generic model_start column", async () => {
  const db = makeDb();
  const response = await worker.fetch(
    postRequest(makeSubscriptionBody({ event: "subscription_router_error", model: "gpt-5.5" })),
    { DB: db },
    makeCtx(),
  );
  assert.equal(response.status, 200);
  const insert = db.executed.find(({ sql }) => /INSERT OR IGNORE INTO events/.test(sql));
  assert.ok(insert.sql.includes("model_start"));
  assert.ok(insert.values.includes("gpt-5.5"));
});

test("account_linked joins telemetry_id and account_id", async () => {
  const db = makeDb();
  const response = await worker.fetch(
    postRequest(makeSubscriptionBody({ event: "account_linked", tier: undefined })),
    { DB: db },
    makeCtx(),
  );
  assert.equal(response.status, 200);
  const insert = db.executed.find(({ sql }) => /INSERT OR IGNORE INTO events/.test(sql));
  assert.ok(insert.values.includes("11111111-2222-3333-4444-555555555555"));
  assert.ok(insert.values.includes("acct_123"));
});

// ---------------------------------------------------------------------------
// Coarse geography (country only, resolved at Cloudflare's edge).
// ---------------------------------------------------------------------------

function postRequestFromCountry(body, country, url = EVENT_URL) {
  const request = postRequest(body, url);
  Object.defineProperty(request, "cf", { value: { country }, configurable: true });
  return request;
}

test("country is taken from request.cf and rolled up per day", async () => {
  const db = makeDb();
  const geo = makeFirehose();
  const response = await worker.fetch(
    postRequestFromCountry(makeBody({ event: "install" }), "de"),
    { DB: db, FIREHOSE_GEO: geo },
    makeCtx(),
  );
  assert.equal(response.status, 200);

  // Geo firehose point: blob2 = country, normalized to uppercase.
  assert.equal(geo.points.length, 1);
  assert.equal(geo.points[0].blobs[0], "install");
  assert.equal(geo.points[0].blobs[1], "DE");

  const rollup = db.executed.find(({ sql }) => /INSERT INTO country_daily/.test(sql));
  assert.ok(rollup, "country_daily rollup should be written");
  assert.equal(rollup.values[1], "DE");
  assert.equal(rollup.values[2], "install");
  assert.equal(rollup.values[3], 0);
});

test("lifecycle events stamp last_country on the DAU rollup", async () => {
  const db = makeDb();
  const response = await worker.fetch(
    postRequestFromCountry(makeBody({ event: "session_end", event_id: "se-geo" }), "JP"),
    { DB: db },
    makeCtx(),
  );
  assert.equal(response.status, 200);

  const dau = db.executed.find(({ sql }) => /INSERT INTO daily_active_users/.test(sql));
  assert.ok(dau, "daily_active_users rollup should be written");
  assert.ok(columnIndex(dau.sql, "last_country") >= 0, "last_country column should be present");
  // last_country is the final bound placeholder (raw_active is a literal 1, so
  // column positions and bind positions are intentionally not aligned).
  assert.equal(dau.values[dau.values.length - 1], "JP");
});

test("CI-built artifacts count as releases without becoming runtime CI", async () => {
  const db = makeDb();
  const response = await worker.fetch(
    postRequest(makeBody({
      event: "session_end",
      event_id: "se-ci-built-release",
      build_channel: "ci_release",
      is_ci: false,
      turns: 1,
    })),
    { DB: db },
    makeCtx(),
  );
  assert.equal(response.status, 200);

  const dau = db.executed.find(({ sql }) => /INSERT INTO daily_active_users/.test(sql));
  assert.ok(dau, "daily_active_users rollup should be written");
  assert.equal(dau.values[3], 1, "CI-built binary remains release activity");
  assert.equal(dau.values[4], 1, "meaningful CI-built work remains release activity");
  assert.equal(dau.values[9], 0, "build provenance must not imply runtime CI");
  assert.equal(dau.values[10], 0, "last runtime CI flag remains false");
  assert.equal(dau.values[11], "ci_release");
});

test("client-supplied country is ignored and bogus codes are dropped", async () => {
  const db = makeDb();
  const geo = makeFirehose();
  // "XX" (unknown) and "T1" (Tor) are not real countries; a spoofed body field
  // must never win over the edge value.
  const response = await worker.fetch(
    postRequestFromCountry(makeBody({ event: "install", country: "US" }), "XX"),
    { DB: db, FIREHOSE_GEO: geo },
    makeCtx(),
  );
  assert.equal(response.status, 200);
  assert.equal(geo.points.length, 0);
  assert.ok(!db.executed.some(({ sql }) => /INSERT INTO country_daily/.test(sql)));
});

test("missing geo binding and missing cf never break the event insert", async () => {
  const db = makeDb();
  const response = await worker.fetch(postRequest(makeBody()), { DB: db }, makeCtx());
  const json = await response.json();
  assert.equal(response.status, 200);
  assert.equal(json.durable, true);
});
