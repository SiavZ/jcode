// Purpose: Route telemetry requests and schedule database maintenance and model pricing.
// Invariants: Private routes bypass event analytics, validated events reach the firehose before D1 and usage acknowledgements require durable storage.
// Outbound module/file tree:
// telemetry-worker/src/worker.js
// ├── external: Cloudflare D1 [runtime]
// ├── telemetry-worker/src/concurrency.js
// ├── telemetry-worker/src/daily-activity.js
// ├── telemetry-worker/src/event-db.js
// ├── telemetry-worker/src/event-details.js
// ├── telemetry-worker/src/event-store.js
// ├── telemetry-worker/src/events.js
// ├── telemetry-worker/src/firehose.js
// ├── telemetry-worker/src/http.js
// ├── telemetry-worker/src/model-pricing.js
// ├── telemetry-worker/src/oauth-account.js
// ├── telemetry-worker/src/retention.js
// ├── telemetry-worker/src/transcript.js
// └── telemetry-worker/src/usage-report.js
// Inbound consuming file tree:
// telemetry-worker/src/worker.js
// ├── telemetry-worker/scripts/run-retention.mjs
// ├── telemetry-worker/test/concurrency.test.mjs
// ├── telemetry-worker/test/event-details.test.mjs
// ├── telemetry-worker/test/model-pricing.test.mjs
// ├── telemetry-worker/test/nightly-fixture.mjs
// ├── telemetry-worker/test/oauth-account.test.mjs
// ├── telemetry-worker/test/retention.test.mjs
// ├── telemetry-worker/test/transcript.test.mjs
// ├── telemetry-worker/test/usage-report.test.mjs
// ├── telemetry-worker/test/web.test.mjs
// └── telemetry-worker/test/worker.test.mjs
import { CONCURRENCY_EVENTS } from "./concurrency.js";
import { oauthAccount } from "./oauth-account.js";
import { syncModelPrices } from "./model-pricing.js";
import { corsHeaders, jsonResponse } from "./http.js";
import { ingestTranscript } from "./transcript.js";
import {
  KNOWN_EVENTS, WEB_EVENTS, SUBSCRIPTION_EVENTS, normalizeCountry,
  normalizeWebEvent, normalizeInstallFunnelEvent, normalizeInstallConversion,
  normalizeSubscriptionEvent, normalizeDiscoveryEvent, normalizeTodoSessionEvent,
} from "./events.js";
import { normalizeUsageReportEvent } from "./usage-report.js";
import { writeFirehose } from "./firehose.js";
import { bulkEnv } from "./event-db.js";
import { insertEvent } from "./event-store.js";
import { insertConcurrencyDetails } from "./event-details.js";
import { repairDailyActivityYesterday } from "./daily-activity.js";
import {
  D1_SOFT_LIMIT_BYTES, D1_HARD_LIMIT_BYTES, pressureFor, observeDbSize,
  isDbFullError, isD1Overload, maybeScheduleEmergencyPrune, emergencyPrune, pruneOldEvents,
} from "./retention.js";

export { FIREHOSE_USAGE_SCHEMA } from "./firehose.js";
export { normalizeUsageReportEvent };

export default {
  async fetch(request, env, ctx) {
    const url = new URL(request.url);
    if (url.pathname === "/v1/oauth-account" || url.pathname === "/v1/oauth-account/check") {
      return oauthAccount(request, env, url.pathname.endsWith("/check"));
    }
    const cors = corsHeaders(request, env);
    if (request.method === "OPTIONS") {
      return new Response(null, {
        headers: cors,
      });
    }

    // Monitoring endpoint: database size vs the soft limit, so cap pressure
    // is observable before inserts start failing.
    if (request.method === "GET" && url.pathname === "/v1/health") {
      try {
        const probe = await env.DB.prepare("SELECT 1").run();
        observeDbSize(probe, env);
        if (env.DB_BULK) {
          const bulkProbe = await env.DB_BULK.prepare("SELECT 1").run();
          observeDbSize(bulkProbe, { DB: env.DB_BULK });
        }
      } catch (err) {
        return jsonResponse(
          { ok: false, error: "d1 probe failed", detail: String(err?.message || err) },
          500,
          cors,
        );
      }
      return jsonResponse({
        ok: true,
        db_size_bytes: pressureFor(env).size,
        db_soft_limit_bytes: D1_SOFT_LIMIT_BYTES,
        db_hard_limit_bytes: D1_HARD_LIMIT_BYTES,
        over_soft_limit: pressureFor(env).size >= D1_SOFT_LIMIT_BYTES,
        bulk_db_size_bytes: env.DB_BULK ? pressureFor({ DB: env.DB_BULK }).size : null,
        bulk_db_soft_limit_bytes: env.DB_BULK ? D1_SOFT_LIMIT_BYTES : null,
        bulk_db_hard_limit_bytes: env.DB_BULK ? D1_HARD_LIMIT_BYTES : null,
        bulk_over_soft_limit: env.DB_BULK ? pressureFor({ DB: env.DB_BULK }).size >= D1_SOFT_LIMIT_BYTES : null,
        last_emergency_prune_at_ms: pressureFor(env).lastPruneAt || null,
        bulk_last_emergency_prune_at_ms: env.DB_BULK ? pressureFor({ DB: env.DB_BULK }).lastPruneAt || null : null,
      }, 200, cors);
    }

    if (request.method !== "POST") {
      return jsonResponse({ error: "Method not allowed" }, 405, cors);
    }

    if (url.pathname === "/v1/transcript") {
      return ingestTranscript(request, env, cors);
    }

    const isUsageV2 = url.pathname === "/v2/usage";
    if (url.pathname !== "/v1/event" && !isUsageV2) {
      return jsonResponse({ error: "Not found" }, 404, cors);
    }

    let body;
    try {
      body = await request.json();
    } catch {
      return jsonResponse({ error: "Invalid JSON" }, 400, cors);
    }

    if (body === null || typeof body !== "object" || Array.isArray(body)) {
      return jsonResponse({ error: "Invalid event body" }, 400, cors);
    }
    // Reject incompatible clients before normalization or any storage side effects.
    // This dedicated route lets v2 clients safely retry against older servers (404).
    if (isUsageV2 && (body.event !== "usage_report" || body.usage_contract_version !== 2)) {
      return jsonResponse({ error: "Expected usage_report with usage_contract_version 2" }, 400, cors);
    }

    // Web beacon events are normalized before the generic required-field
    // check: the browser has no version/os/arch, so sensible defaults are
    // filled in, and the anonymous visitor_id doubles as the telemetry id.
    if (typeof body.event === "string" && WEB_EVENTS.includes(body.event)) {
      const problem = normalizeWebEvent(body);
      if (problem) {
        return jsonResponse({ error: problem }, 400, cors);
      }
    }

    if (body.event === "install_funnel") {
      const problem = normalizeInstallFunnelEvent(body);
      if (problem) {
        return jsonResponse({ error: problem }, 400, cors);
      }
    }

    if (body.event === "install" && body.install_conversion_id != null) {
      const problem = normalizeInstallConversion(body);
      if (problem) {
        return jsonResponse({ error: problem }, 400, cors);
      }
    }

    if (!body.id || !body.event || !body.version || !body.os || !body.arch) {
      return jsonResponse({ error: "Missing required fields" }, 400, cors);
    }

    if (!KNOWN_EVENTS.includes(body.event)) {
      return jsonResponse({ error: "Unknown event type" }, 400, cors);
    }

    // Coarse geography, resolved at the edge rather than collected by the
    // client. Clients cannot spoof or set this: any inbound `country` field is
    // overwritten. Country only, so this stays consistent with TELEMETRY.md
    // (no IP, city, region, coordinates, or timezone is read or stored).
    body.country = normalizeCountry(request.cf?.country);

    if (SUBSCRIPTION_EVENTS.includes(body.event)) {
      const problem = normalizeSubscriptionEvent(body);
      if (problem) {
        return jsonResponse({ error: problem }, 400, cors);
      }
    }

    if (body.event === "discovery") {
      const problem = normalizeDiscoveryEvent(body);
      if (problem) {
        return jsonResponse({ error: problem }, 400, cors);
      }
    }

    if (body.event === "todo_session") {
      const problem = normalizeTodoSessionEvent(body);
      if (problem) {
        return jsonResponse({ error: problem }, 400, cors);
      }
    }

    if (body.event === "usage_report") {
      const problem = normalizeUsageReportEvent(body);
      if (problem) {
        return jsonResponse({ error: problem }, 400, cors);
      }
    }

    // Firehose first: even if D1 is at its size cap, the raw event is
    // recorded in Analytics Engine and the day is reconstructable.
    const firehoseOk = writeFirehose(env, body);

    let durableOk = true;
    let concurrencyDurable = null;
    const storeEnv = bulkEnv(env, body.event);
    try {
      await insertEvent(storeEnv, body);
      if (CONCURRENCY_EVENTS.includes(body.event)) {
        concurrencyDurable = await insertConcurrencyDetails(storeEnv, body);
      }
    } catch (err) {
      durableOk = false;
      console.error(
        `d1 insert failed for ${body.event} (db_size=${pressureFor(storeEnv).size})`,
        err?.message || err,
      );
      // A full/limit failure means the internal free-page pool is exhausted
      // (June 2026 failure mode). Prune NOW so telemetry recovers within
      // minutes instead of staying dead until someone notices.
      if (isDbFullError(err) && ctx && typeof ctx.waitUntil === "function") {
        maybeScheduleEmergencyPrune(storeEnv, ctx, true);
      }
    }

    maybeScheduleEmergencyPrune(storeEnv, ctx);

    if (body.event === "session_concurrency" && !concurrencyDurable && !firehoseOk) {
      // The parent row alone does not contain the metric. Preserve it but ask
      // the client to retry until a detail or the complete firehose point lands.
      return jsonResponse({ error: "Concurrency storage unavailable", durable: durableOk,
        concurrency_durable: false, firehose: false }, 503, cors);
    }
    if (body.event === "usage_report" && !durableOk) {
      return jsonResponse({ error: "Usage storage unavailable", durable: false, firehose: firehoseOk }, 503, cors);
    }
    if (!durableOk && !firehoseOk) {
      return jsonResponse({ error: "Internal error" }, 500, cors);
    }
    return jsonResponse({ ok: true, durable: durableOk, firehose: firehoseOk,
      ...(body.event === "usage_report" ? { id: body.id, event_id: body.event_id } : {}),
      ...(CONCURRENCY_EVENTS.includes(body.event) ? { concurrency_durable: concurrencyDurable === true } : {}),
    }, 200, cors);
  },

  // Hourly retention pruning bounds durable raw-history growth and keeps the
  // database inside its paid-plan storage budget. Aggregate signal is preserved
  // in the daily_active_users rollup and in long-retention lifecycle events.
  async scheduled(event, env, ctx) {
    ctx.waitUntil(
      (async () => {
        if (event.cron === "17 4 * * *") {
          // Private account data is not covered by ordinary event retention.
          // Run first so later maintenance failures cannot skip its 90-day expiry.
          try {
            for (let batch = 0; batch < 12; batch++) {
              const result = await env.DB.prepare(`DELETE FROM oauth_accounts WHERE rowid IN (
                SELECT rowid FROM oauth_accounts WHERE created_at < datetime('now', '-90 days') LIMIT 10000
              )`).run();
              if ((result.meta?.changes || 0) < 10000) break;
            }
          } catch {
            console.warn("private OAuth account retention failed");
          }
          // Price recently seen labels so new models are not silently valued at $0.
          // Runs before the ledger retention loop: pricing is three small reads
          // and a few batches, and it stopped on 2026-11-03, the first night the
          // ledger had rows past its 8-day window, because it sat behind that loop.
          await syncModelPricesWithRetry(env);
          try {
            for (let batch = 0; batch < 100; batch++) {
              const result = await env.DB.prepare(`DELETE FROM usage_report_ledger WHERE receipt_key IN (
                SELECT receipt_key FROM usage_report_ledger WHERE created_at < unixepoch('now', '-8 days') LIMIT 10000
              )`).run();
              if ((result.meta?.changes || 0) < 10000) break;
            }
          } catch (err) {
            console.warn("usage ledger retention failed", err?.message || err);
          }
          await repairDailyActivityYesterday(env);
        }
        await pruneOldEvents(env);
        if (env.DB_BULK) {
          await pruneOldEvents({ ...env, DB: env.DB_BULK, DB_MAIN: env.DB });
        }
        // If the normal prune did not free enough headroom, escalate with the
        // emergency (halved) retention windows instead of waiting for inserts
        // to start failing mid-day.
        const stores = [env];
        if (env.DB_BULK) stores.push({ ...env, DB: env.DB_BULK, DB_MAIN: env.DB });
        for (const store of stores) {
          try {
            observeDbSize(await store.DB.prepare("SELECT 1").run(), store);
          } catch {
            // ignore: size stays at last observation
          }
          if (pressureFor(store).size >= D1_SOFT_LIMIT_BYTES) {
            await emergencyPrune(store);
          }
        }
      })(),
    );
  },
};

// One retry after D1's ten-second overload window, so a busy database at 04:17
// does not cost a whole day of pricing. The upserts are idempotent. Never
// throws: later nightly maintenance must still run.
export async function syncModelPricesWithRetry(env, { cooldownMs = 11000, ...options } = {}) {
  for (let attempt = 0; attempt < 2; attempt++) {
    try {
      return await syncModelPrices(env, options);
    } catch (err) {
      console.warn("model price sync failed", err?.message || err);
      if (attempt > 0 || !isD1Overload(err)) return null;
      await new Promise((resolve) => setTimeout(resolve, cooldownMs));
    }
  }
  return null;
}
