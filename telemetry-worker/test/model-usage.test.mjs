// Purpose: Compare v2 response pricing with legacy dashboards and verify coverage and receipt accounting.
// Invariants: SQLite executes the checked-in queries and missing required rates cannot contribute partial dollar values.
// Outbound module/file tree:
// telemetry-worker/test/model-usage.test.mjs
// ├── external: node:assert/strict [test]
// ├── external: node:test [test]
// └── telemetry-worker/test/token-value-fixture.mjs
import test from "node:test";
import assert from "node:assert/strict";
import {
  MODEL_SQL, makeDb, insertPrice, insertSession, runDashboard, modelRows, summary, runDaily,
} from "./token-value-fixture.mjs";

function insertUsage(db, row) {
  db.prepare(`INSERT INTO daily_model_usage_v2
    (usage_date, source, provider, model, build_channel, is_ci, responses,
     input_tokens, output_tokens, cache_read_input_tokens,
     cache_creation_input_tokens, total_tokens)
    VALUES (date('now'), ?, 'test', ?, ?, ?, 1, ?, ?, ?, ?, ?)`)
    .run(row.source ?? "agent", row.model, row.channel ?? "stable", row.isCi ?? 0,
      row.input ?? 0, row.output ?? 0, row.cacheRead ?? 0, row.cacheWrite ?? 0,
      (row.input ?? 0) + (row.output ?? 0) + (row.cacheRead ?? 0) + (row.cacheWrite ?? 0));
}

test("authoritative SQL never subtracts cache from already disjoint response input", () => {
  const db = makeDb();
  const rates = { input: 5, output: 30, cacheRead: 0.5, cacheWrite: 6.25 };
  insertPrice(db, { model: "subset-legacy", ...rates, inputIncludesCacheRead: 1 });
  insertPrice(db, { model: "disjoint-legacy", ...rates });
  for (const model of ["subset-legacy", "disjoint-legacy"]) {
    insertUsage(db, { model, input: 100_000, output: 10_000, cacheRead: 900_000 });
  }
  // Neither old mixed-semantics rollups nor legacy/raw events feed this query.
  db.exec(`INSERT INTO daily_model_usage
    (usage_date, source, provider, model, input_tokens)
    VALUES (date('now'), 'agent', 'test', 'subset-legacy', 99000000)`);
  insertSession(db, { model: "subset-legacy", input: 99_000_000 });
  db.exec(`INSERT INTO events (event, created_at, input_tokens)
    VALUES ('usage_report', datetime('now'), 99000000)`);
  const [row] = db.prepare(MODEL_SQL).all();
  assert.equal(row.responses, 2);
  assert.equal(row.tokens, 2_020_000);
  assert.equal(row.list_usd, 2.5);
  assert.equal(row.unpriced_tokens, 0);
});

test("response SQL separates sources, combines build channels and excludes CI", () => {
  const db = makeDb();
  insertPrice(db, { model: "m", input: 5 });
  for (const source of ["agent", "compaction", "sidecar"]) {
    insertUsage(db, { model: "m", source, input: 1_000_000 });
  }
  insertUsage(db, { model: "m", channel: "canary", input: 1_000_000 });
  insertUsage(db, { model: "m", isCi: 1, input: 9_000_000 });
  const rows = db.prepare(MODEL_SQL).all();
  assert.equal(rows.length, 3);
  assert.equal(rows.find(r => r.source === "agent").list_usd, 10);
  assert.equal(rows.find(r => r.source === "agent").responses, 2);
  assert.equal(rows.find(r => r.source === "compaction").list_usd, 5);
  assert.equal(rows.find(r => r.source === "sidecar").list_usd, 5);
});

test("legacy inclusive reads and writes agree with disjoint v2 usage", () => {
  const db = makeDb();
  insertPrice(db, { model: "m", input: 5, output: 30, cacheRead: 0.5,
    cacheWrite: 6.25, inputIncludesCacheRead: 1 });
  insertSession(db, { model: "m", provider: "OpenAI", input: 1_000_000, output: 10_000,
    cacheRead: 900_000, cacheWrite: 50_000 });
  insertUsage(db, { model: "m", input: 50_000, output: 10_000,
    cacheRead: 900_000, cacheWrite: 50_000 });
  const [panel] = modelRows(runDashboard(db));
  const [daily] = runDaily(db);
  const [v2] = db.prepare(MODEL_SQL).all();
  assert.equal(panel.input_tokens, 50_000);
  assert.equal(panel.tokens, 1_010_000);
  assert.equal(panel.usd_value, 1.31);
  assert.equal(daily.tokens, v2.tokens);
  assert.equal(daily.usd, v2.list_usd);
  assert.equal(panel.tokens, daily.tokens);
  assert.equal(panel.usd_value, daily.usd);
});

for (const [bucket, counts] of [
  ["input", { input: 1_000_000 }],
  ["output", { output: 1_000_000 }],
  ["cacheRead", { cacheRead: 1_000_000 }],
  ["cacheWrite", { cacheWrite: 1_000_000 }],
]) {
  test(`missing used ${bucket} rate is unknown in all three real SQL files`, () => {
    const db = makeDb();
    insertPrice(db, { model: "partial", input: 5, output: 30,
      cacheRead: 0.5, cacheWrite: 6.25, [bucket]: null });
    insertSession(db, { model: "partial", ...counts });
    insertUsage(db, { model: "partial", ...counts });
    const panel = summary(runDashboard(db), "last_24h");
    const daily = runDaily(db)[0];
    const usage = db.prepare(MODEL_SQL).get();
    assert.equal(panel.usd_value, 0);
    assert.equal(daily.usd, 0);
    assert.equal(usage.list_usd, 0);
    for (const row of [panel, daily, usage]) assert.equal(row.unpriced_tokens, 1_000_000);
    assert.equal(panel.priced_token_pct, 0);
    assert.equal(daily.priced_pct, 0);
  });
}

test("unused missing rates do not invalidate known prices, and explicit free is covered", () => {
  const db = makeDb();
  insertPrice(db, { model: "input-only", input: 5 });
  insertPrice(db, { model: "free", input: 0, output: 0, cacheRead: 0,
    cacheWrite: 0, priceKind: "free" });
  for (const model of ["input-only", "free"]) {
    insertSession(db, { model, input: 1_000_000 });
    insertUsage(db, { model, input: 1_000_000 });
  }
  assert.equal(runDaily(db)[0].priced_pct, 100);
  assert.equal(summary(runDashboard(db), "last_24h").priced_token_pct, 100);
  assert.equal(db.prepare(MODEL_SQL).get().list_usd, 5);
  assert.equal(db.prepare(MODEL_SQL).get().unpriced_tokens, 0);
});

test("catalog labels without rates and unpriced labels with stale rates remain unknown", () => {
  const db = makeDb();
  insertPrice(db, { model: "empty-catalog" });
  insertPrice(db, { model: "stale", input: 5, priceKind: "unpriced" });
  for (const model of ["empty-catalog", "stale", "no-row"]) {
    insertSession(db, { model, input: 1_000_000 });
    insertUsage(db, { model, input: 1_000_000 });
  }
  assert.equal(runDaily(db)[0].unpriced_tokens, 3_000_000);
  assert.equal(summary(runDashboard(db), "last_24h").usd_value, 0);
  assert.equal(db.prepare(MODEL_SQL).get().unpriced_tokens, 3_000_000);
});

test("fully cached legacy usage does not require an unused fresh input rate", () => {
  const db = makeDb();
  insertPrice(db, { model: "m", cacheRead: 0.5, inputIncludesCacheRead: 1 });
  insertSession(db, { model: "m", provider: "OpenAI", input: 1_000_000, cacheRead: 1_000_000 });
  assert.equal(runDaily(db)[0].usd, 0.5);
  assert.equal(summary(runDashboard(db), "last_24h").usd_value, 0.5);
});

test("legacy cache subtraction clamps to zero, includes writes and ignores turn duplicates", () => {
  const db = makeDb();
  insertPrice(db, { model: "m", input: 5, cacheRead: 0.5,
    cacheWrite: 6.25, inputIncludesCacheRead: 1 });
  insertSession(db, { model: "m", provider: "OpenAI", input: 1, cacheRead: 1_000_000, cacheWrite: 1_000_000 });
  db.exec(`INSERT INTO events (event, created_at, model_end, input_tokens)
    VALUES ('turn_end', datetime('now'), 'm', 99000000)`);
  assert.equal(runDaily(db)[0].tokens, 2_000_000);
  assert.equal(summary(runDashboard(db), "last_24h").tokens, 2_000_000);
  assert.equal(runDaily(db)[0].usd, 6.75);
});

test("token run rates preserve fractions instead of truncating before projection", () => {
  const db = makeDb();
  insertSession(db, { model: "unknown", input: 1 });
  const rows = runDashboard(db);
  assert.equal(summary(rows, "run_rate_usd_per_day_7d").tokens, 1 / 7);
  assert.equal(summary(rows, "run_rate_usd_per_day_7d").unpriced_tokens, 1 / 7);
  assert.equal(summary(rows, "projected_usd_per_month_from_7d").tokens, 1 / 7 * 30);
});

test("ISO timestamps respect rolling 24h, 7d, 30d and 60d cutoffs", () => {
  const db = makeDb();
  insertPrice(db, { model: "m", input: 7 });
  for (const hours of [1, 25, 169, 721, 1441]) {
    db.prepare(`INSERT INTO events (event, created_at, model_end, input_tokens)
      VALUES ('session_end', strftime('%Y-%m-%dT%H:%M:%fZ', 'now', '-' || ? || ' hours'),
        'm', 1000000)`).run(hours);
  }
  const rows = runDashboard(db);
  assert.equal(summary(rows, "last_24h").usd_value, 7);
  assert.equal(summary(rows, "run_rate_usd_per_day_7d").usd_value, 2);
  assert.equal(summary(rows, "last_30d_total").usd_value, 21);
  assert.equal(runDaily(db).reduce((sum, row) => sum + row.usd, 0), 28);
});

test("a missing used rate excludes the whole row rather than publishing partial dollars", () => {
  const db = makeDb();
  insertPrice(db, { model: "partial", input: 5 });
  insertSession(db, { model: "partial", input: 1_000_000, output: 1_000_000 });
  insertUsage(db, { model: "partial", input: 1_000_000, output: 1_000_000 });
  assert.equal(runDaily(db)[0].usd, 0);
  assert.equal(summary(runDashboard(db), "last_24h").usd_value, 0);
  assert.equal(db.prepare(MODEL_SQL).get().list_usd, 0);
  for (const row of [runDaily(db)[0], summary(runDashboard(db), "last_24h"),
    db.prepare(MODEL_SQL).get()]) assert.equal(row.unpriced_tokens, 2_000_000);
});

test("empty and zero-token usage never claim full price coverage", () => {
  const db = makeDb();
  assert.equal(summary(runDashboard(db), "last_24h").priced_token_pct, null);
  assert.equal(runDaily(db).length, 0);
  assert.equal(db.prepare(MODEL_SQL).all().length, 0);
  insertSession(db, { model: "unknown" });
  insertUsage(db, { model: "unknown" });
  assert.equal(runDaily(db)[0].priced_pct, null);
  assert.equal(summary(runDashboard(db), "last_24h").priced_token_pct, null);
  assert.equal(db.prepare(MODEL_SQL).get().tokens, 0);
});

test("the authoritative dashboard reads the real v2 ledger trigger exactly once", () => {
  const db = makeDb();
  insertPrice(db, { model: "m", input: 5, output: 30, cacheRead: 0.5,
    cacheWrite: 6.25, inputIncludesCacheRead: 1 });
  const insert = db.prepare(`INSERT OR IGNORE INTO usage_report_ledger
    (receipt_key, usage_contract_version, usage_date, source, provider,
     model, build_channel, is_ci, responses, input_tokens, output_tokens,
     cache_read_input_tokens, cache_creation_input_tokens, total_tokens)
    VALUES (?, ?, date('now'), 'agent', 'test', 'm', 'stable', 0, 1,
      100000, 10000, 900000, 50000, 1060000)`);
  insert.run("response-v2", 2);
  insert.run("response-v2", 2);
  insert.run("response-v1", 1);
  const row = db.prepare(MODEL_SQL).get();
  assert.equal(row.responses, 1);
  assert.equal(row.tokens, 1_060_000);
  assert.equal(row.list_usd, 1.56);
});
