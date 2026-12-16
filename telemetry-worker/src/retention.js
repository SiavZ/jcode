// Purpose: Track storage pressure and prune expired event families and conversion links in bounded batches.
// Invariants: Emergency cooldowns are per database and overloaded retention statements get at most one retry.
// Outbound module/file tree:
// telemetry-worker/src/retention.js
// ├── external: Cloudflare D1 [runtime]
// └── telemetry-worker/src/events.js
// Inbound consuming file tree:
// telemetry-worker/src/retention.js
// ├── telemetry-worker/src/event-db.js
// └── telemetry-worker/src/worker.js
import { WEB_EVENTS, INSTALL_FUNNEL_EVENTS } from "./events.js";

// ---------------------------------------------------------------------------
// Self-defense against the D1 size cap.
//
// D1 hard-caps each database at 10 GB on the Workers Paid plan (500 MB on the
// free plan). When the old free-plan cap was hit, every insert failed and
// telemetry silently stopped being recorded (June 2026; ~3 days of events were
// lost). SQLite files never shrink on DELETE - the
// nightly prune frees pages *inside* the file and the day's inserts recycle
// them - so the steady state is "file at high-water mark, internal free-page
// pool cycling". Two triggers defend the pool:
//
// 1. Size growth: every D1 result carries `meta.size_after`. If the file
//    grows past the soft limit (just above the high-water mark), the free
//    pool is exhausted and real growth has resumed; run an emergency prune.
// 2. Full-error: if an insert fails with a full/limit error, prune
//    immediately. This bounds a June-style outage to minutes instead of days.
//
// Emergency prunes use halved retention windows and are rate-limited per
// isolate.
// ---------------------------------------------------------------------------
// Paid D1 storage beyond the included 5 GB is billed pay-as-you-go
// (~$0.75/GB-month), so the guardrail sits at 8 GB: well below D1's 10 GB
// per-database hard cap, leaving 2 GB of headroom for an emergency prune to
// catch up before inserts would start failing.
export const D1_SOFT_LIMIT_BYTES = 8_000_000_000;
export const D1_HARD_LIMIT_BYTES = 10_000_000_000;
const EMERGENCY_PRUNE_COOLDOWN_MS = 10 * 60 * 1000;
// Best-effort per-isolate state (resets on isolate recycle, which is fine:
// the next request re-observes the size from its own insert result).
const dbPressure = new WeakMap();
export function pressureFor(env) {
  if (!dbPressure.has(env.DB)) {
    dbPressure.set(env.DB, { size: 0, lastPruneAt: 0 });
  }
  return dbPressure.get(env.DB);
}

export function isD1Overload(err) {
  const message = [err?.message, err?.cause?.message].filter(Boolean).join(" ");
  return Number(err?.code) === 7429 || Number(err?.cause?.code) === 7429
    || /\b7429\b|\bD1(?: DB| database)? is overloaded\b/i.test(message);
}

export function observeDbSize(result, env) {
  const pressure = pressureFor(env);
  const size = result?.meta?.size_after;
  if (Number.isFinite(size) && size > 0) {
    pressure.size = size;
  }
  return pressure.size;
}

export function isDbFullError(err) {
  const message = String(err?.message || err || "").toLowerCase();
  // D1 surfaces the cap as SQLITE_FULL ("database or disk is full") or an
  // explicit size-limit message. Keep this narrow: a false positive triggers
  // an unnecessary (rate-limited) prune, but matching e.g. "LIMIT" in SQL
  // syntax errors would prune on every malformed query.
  return (
    message.includes("sqlite_full")
    || message.includes("disk is full")
    || message.includes("database is full")
    || message.includes("exceeds the maximum size")
    || message.includes("maximum database size")
  );
}

export function maybeScheduleEmergencyPrune(env, ctx, force = false) {
  const pressure = pressureFor(env);
  if (!ctx || typeof ctx.waitUntil !== "function") return;
  if (!force && pressure.size < D1_SOFT_LIMIT_BYTES) {
    return;
  }
  const now = Date.now();
  if (now - pressure.lastPruneAt < EMERGENCY_PRUNE_COOLDOWN_MS) {
    return;
  }
  pressure.lastPruneAt = now;
  ctx.waitUntil(emergencyPrune(env));
}

export async function emergencyPrune(env) {
  console.error(
    `EMERGENCY PRUNE: db size ${pressureFor(env).size} bytes; soft limit ${D1_SOFT_LIMIT_BYTES}; pruning with halved retention windows`,
  );
  await pruneOldEvents(env, { retentionScale: 0.5 });
}

// Retention windows, in days, per event type. Children (turn_details /
// session_details) are deleted before their parent events rows to satisfy the
// FOREIGN KEY (event_id) constraints.
//
// Rationale:
// - turn_end / session_start / onboarding_step are the high-volume rows that
//   filled the database; their aggregate signal is captured in the
//   daily_active_users rollup at insert time.
// - session_end / session_crash power the headline "total users" and crash
//   metrics; keep them for 12 months per the documented retention policy.
// - install and feedback rows are tiny and act as identity/product anchors;
//   they are never pruned here.
// - web_pageview is the high-volume website row; keep a 90-day raw tail in D1
//   (matching firehose retention) and prune beyond it. web_cta_click is the
//   low-volume conversion anchor; keep 12 months. Web vitals need only a
//   30-day performance window; classified web errors remain useful for 90 days.
// - subscription_activated and account_linked are identity/revenue anchors and
//   are never pruned (like install / feedback).
const RETENTION_DAYS = {
  turn_end: 30,
  session_start: 30,
  onboarding_step: 30,
  upgrade: 60,
  auth_success: 180,
  session_end: 365,
  session_crash: 365,
  session_concurrency: 365,
  web_pageview: 90,
  web_cta_click: 365,
  web_vital: 30,
  web_error: 90,
  install_funnel: 90,
  subscription_login: 180,
  subscription_router_error: 90,
  subscription_budget_exhausted: 365,
  todo_session: 365,
  prompt_submitted: 30,
  telemetry_opt_out: 365,
  desktop_update: 365,
};

const PRUNE_BATCH_LIMIT = 2000;
// Two 2k batches per family each hour allow 96k expired rows/day/family,
// about 4x the busiest family's 24k/day measured on 2026-11-13. Small batches
// reduce D1 CPU bursts while leaving room for both stores and emergency passes.
const PRUNE_MAX_BATCHES_PER_FAMILY = 2;

async function runRetentionStatement(statement) {
  try {
    return await statement.run();
  } catch (err) {
    if (!isD1Overload(err)) throw err;
    // D1's overload protection uses a ten-second resource window. Retry only
    // this idempotent retention statement, once, after that window clears.
    await new Promise((resolve) => setTimeout(resolve, 11000));
    return statement.run();
  }
}

export async function pruneOldEvents(env, options = {}) {
  const retentionScale = options.retentionScale ?? 1;
  const maxBatches = options.maxBatches ?? PRUNE_MAX_BATCHES_PER_FAMILY;
  const linkageDays = Math.max(1, Math.round(90 * retentionScale));
  const linkageCutoff = `-${linkageDays} days`;
  // The conversion key is deliberately short-lived. Keep the aggregate CTA and
  // install anchors, but sever the browser <-> CLI join after 90 days.
  for (const table of ["web_details", "install_details"]) {
    try {
      for (let batch = 0; batch < maxBatches; batch++) {
        // Drive this from the small, partially indexed detail table. An IN
        // subquery over old events materializes millions of unrelated IDs.
        const result = await runRetentionStatement(env.DB.prepare(
          `UPDATE ${table} SET conversion_id = NULL WHERE rowid IN (
             SELECT detail.rowid FROM ${table} AS detail
             WHERE detail.conversion_id IS NOT NULL AND EXISTS (
               SELECT 1 FROM events
               WHERE events.event_id = detail.event_id
                 AND events.created_at < datetime('now', ?)
             ) LIMIT ?
           )`
        ).bind(linkageCutoff, PRUNE_BATCH_LIMIT));
        if ((result?.meta?.changes ?? result?.changes ?? 0) < PRUNE_BATCH_LIMIT) break;
      }
    } catch (err) {
      console.warn(`${table} attribution redaction failed`, err?.message || err);
    }
  }
  for (const [eventType, days] of Object.entries(RETENTION_DAYS)) {
    // A backlogged early family must not starve later families indefinitely.
    let batchesUsed = 0;
    const scaledDays = Math.max(1, Math.round(days * retentionScale));
    const cutoff = `-${scaledDays} days`;
    while (batchesUsed < maxBatches) {
      // Delete web_details children first (own try/catch: databases that
      // predate migration 0016 have no web_details table, and that must not
      // abort pruning of the event rows themselves).
      if (WEB_EVENTS.includes(eventType)) {
        try {
          await runRetentionStatement(env.DB.prepare(
            `DELETE FROM web_details WHERE event_id IN (
               SELECT event_id FROM events
               WHERE event = ? AND created_at < datetime('now', ?) AND event_id IS NOT NULL
               LIMIT ?)`
          ).bind(eventType, cutoff, PRUNE_BATCH_LIMIT));
        } catch (err) {
          console.warn(`web_details prune failed for ${eventType}`, err?.message || err);
        }
      }
      if (INSTALL_FUNNEL_EVENTS.includes(eventType)) {
        try {
          await runRetentionStatement(env.DB.prepare(
            `DELETE FROM install_details WHERE event_id IN (
               SELECT event_id FROM events
               WHERE event = ? AND created_at < datetime('now', ?) AND event_id IS NOT NULL
               LIMIT ?)`
          ).bind(eventType, cutoff, PRUNE_BATCH_LIMIT));
        } catch (err) {
          console.warn(`install_details prune failed for ${eventType}`, err?.message || err);
        }
      }
      if (eventType === "desktop_update") {
        try {
          await runRetentionStatement(env.DB.prepare(
            `DELETE FROM desktop_update_details WHERE event_id IN (
               SELECT event_id FROM events
               WHERE event = ? AND created_at < datetime('now', ?) AND event_id IS NOT NULL
               LIMIT ?)`
          ).bind(eventType, cutoff, PRUNE_BATCH_LIMIT));
        } catch (err) {
          console.warn(`desktop_update_details prune failed`, err?.message || err);
        }
      }
      // Split main databases never had this bulk-only detail table. Legacy
      // unsplit databases and the bulk binding still need child cleanup.
      if (eventType === "todo_session" && (env.DB_MAIN || !env.DB_BULK)) {
        try {
          await runRetentionStatement(env.DB.prepare(
            `DELETE FROM todo_session_details WHERE event_id IN (
               SELECT event_id FROM events
               WHERE event = ? AND created_at < datetime('now', ?) AND event_id IS NOT NULL
               LIMIT ?)`
          ).bind(eventType, cutoff, PRUNE_BATCH_LIMIT));
        } catch (err) {
          console.warn("todo_session_details prune failed", err?.message || err);
        }
      }
      try {
        // Delete detail children first so the events FK never blocks the prune.
        await runRetentionStatement(env.DB.prepare(
          `DELETE FROM turn_details WHERE event_id IN (
             SELECT event_id FROM events
             WHERE event = ? AND created_at < datetime('now', ?) AND event_id IS NOT NULL
             LIMIT ?)`
        ).bind(eventType, cutoff, PRUNE_BATCH_LIMIT));
        await runRetentionStatement(env.DB.prepare(
          `DELETE FROM session_details WHERE event_id IN (
             SELECT event_id FROM events
             WHERE event = ? AND created_at < datetime('now', ?) AND event_id IS NOT NULL
             LIMIT ?)`
        ).bind(eventType, cutoff, PRUNE_BATCH_LIMIT));
        const result = await runRetentionStatement(env.DB.prepare(
          `DELETE FROM events WHERE id IN (
             SELECT id FROM events
             WHERE event = ? AND created_at < datetime('now', ?)
             LIMIT ?)`
        ).bind(eventType, cutoff, PRUNE_BATCH_LIMIT));
        observeDbSize(result, env);
        const changes = result?.meta?.changes ?? result?.changes ?? 0;
        // Empty event families must not consume the deletion budget, or adding
        // a family permanently starves later families of retention checks.
        if (changes > 0) batchesUsed += 1;
        if (changes < PRUNE_BATCH_LIMIT) {
          break;
        }
      } catch (err) {
        console.warn(`retention prune failed for ${eventType}`, err?.message || err);
        break;
      }
    }
  }
}
