// Purpose: Load dashboard queries and build in-memory pricing and usage databases from the checked-in migrations.
// Invariants: Each database starts with a minimal event table and uses bound synthetic prices and session counts.
// Outbound module/file tree:
// telemetry-worker/test/token-value-fixture.mjs
// ├── external: node:fs [test]
// ├── external: node:path [test]
// ├── external: node:sqlite [test]
// ├── external: node:url [test]
// ├── telemetry-worker/migrations/0023_model_prices.sql
// ├── telemetry-worker/migrations/0027_daily_model_usage.sql
// ├── telemetry-worker/migrations/0031_usage_report_receipts.sql
// ├── telemetry-worker/model-usage.sql
// ├── telemetry-worker/token-value-daily.sql
// └── telemetry-worker/token-value.sql
// Inbound consuming file tree:
// telemetry-worker/test/token-value-fixture.mjs
// ├── telemetry-worker/test/model-usage.test.mjs
// └── telemetry-worker/test/token-value.test.mjs
// Execute all three checked-in dashboards against real in-memory SQLite.
// Prices are synthetic except where explicitly testing the native price sync.
// Legacy session counters can contain overlapping cache reads and writes. Contract-v2
// response rollups are already disjoint and must never be corrected twice.

import { DatabaseSync } from "node:sqlite";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, "..");

const DASHBOARD_SQL = readFileSync(join(root, "token-value.sql"), "utf8");
const DAILY_SQL = readFileSync(join(root, "token-value-daily.sql"), "utf8");
export const MODEL_SQL = readFileSync(join(root, "model-usage.sql"), "utf8");
const USAGE_MIGRATION = readFileSync(
  join(root, "migrations", "0027_daily_model_usage.sql"), "utf8",
);
const RECEIPTS_MIGRATION = readFileSync(
  join(root, "migrations", "0031_usage_report_receipts.sql"), "utf8",
);
const PRICES_MIGRATION = readFileSync(
  join(root, "migrations", "0023_model_prices.sql"),
  "utf8",
);

// Minimal `events` shape: only the columns token-value.sql touches.
const EVENTS_DDL = `
CREATE TABLE events (
    event TEXT,
    created_at TEXT,
    model_start TEXT,
    model_end TEXT,
    provider_start TEXT,
    provider_end TEXT,
    telemetry_id TEXT,
    is_ci INTEGER DEFAULT 0,
    provider_switches INTEGER DEFAULT 0,
    model_switches INTEGER DEFAULT 0,
    total_tokens INTEGER DEFAULT 0,
    input_tokens INTEGER DEFAULT 0,
    output_tokens INTEGER DEFAULT 0,
    cache_read_input_tokens INTEGER DEFAULT 0,
    cache_creation_input_tokens INTEGER DEFAULT 0
);`;

export function makeDb() {
  const db = new DatabaseSync(":memory:");
  db.exec(EVENTS_DDL);
  db.exec(PRICES_MIGRATION);
  db.exec(USAGE_MIGRATION);
  db.exec(RECEIPTS_MIGRATION);
  return db;
}

export function insertPrice(db, row) {
  db.prepare(
    `INSERT INTO model_prices (model, input_usd_per_mtok, output_usd_per_mtok,
       cache_read_usd_per_mtok, cache_write_usd_per_mtok,
       input_includes_cache_read, price_kind)
     VALUES (?, ?, ?, ?, ?, ?, ?)`,
  ).run(
    row.model,
    row.input ?? null,
    row.output ?? null,
    row.cacheRead ?? null,
    row.cacheWrite ?? null,
    row.inputIncludesCacheRead ?? 0,
    row.priceKind ?? "catalog",
  );
}

export function insertSession(db, row) {
  db.prepare(
    `INSERT INTO events (event, created_at, model_end, provider_end, is_ci,
       input_tokens, output_tokens, cache_read_input_tokens,
       cache_creation_input_tokens, telemetry_id, total_tokens)
     VALUES ('session_end', datetime('now'), ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
  ).run(
    row.model,
    row.provider ?? "Claude",
    row.isCi ?? 0,
    row.input ?? 0,
    row.output ?? 0,
    row.cacheRead ?? 0,
    row.cacheWrite ?? 0,
    row.user ?? "user-1",
    row.total ?? (row.input ?? 0) + (row.output ?? 0) + (row.cacheRead ?? 0) + (row.cacheWrite ?? 0),
  );
}

export function runDashboard(db) {
  return db.prepare(DASHBOARD_SQL).all();
}

export function modelRows(rows) {
  return rows.filter((r) => r.panel === "model_7d");
}

export function summary(rows, bucket) {
  return rows.find((r) => r.panel === "summary" && r.bucket === bucket);
}

export function runDaily(db) {
  return db.prepare(DAILY_SQL).all();
}
