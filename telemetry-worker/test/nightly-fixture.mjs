// Purpose: Test scheduled retention and pricing with a deterministic offline catalog.
// Invariants: The fixture mocks fetch, waits for every scheduled job and checks that the only request targets the pricing catalog.
// Outbound module/file tree:
// telemetry-worker/test/nightly-fixture.mjs
// ├── external: node:assert/strict [test]
// ├── telemetry-worker/src/model-pricing.js
// └── telemetry-worker/src/worker.js
// Inbound consuming file tree:
// telemetry-worker/test/nightly-fixture.mjs
// ├── telemetry-worker/test/model-pricing.test.mjs
// ├── telemetry-worker/test/oauth-account.test.mjs
// └── telemetry-worker/test/usage-report.test.mjs
import assert from "node:assert/strict";
import { CATALOG_URL } from "../src/model-pricing.js";
import worker from "../src/worker.js";

export const opus = { input: 4, output: 20, cache_read: 0.2, cache_write: 5 };

export async function fetchCatalog() {
  const models = { "claude-opus-5-5": { cost: opus } };
  // Price sync rejects catalogs with fewer than 100 IDs.
  for (let i = 0; i < 150; i++) models[`filler-${i}`] = { cost: { input: 1 } };
  return Response.json({ anthropic: { models } });
}

export async function runNightly(t, env) {
  const catalogFetch = t.mock.method(globalThis, "fetch", fetchCatalog);
  const jobs = [];
  await worker.scheduled({ cron: "17 4 * * *" }, env, { waitUntil(p) { jobs.push(p); } });
  await Promise.all(jobs);
  assert.deepEqual(catalogFetch.mock.calls.map(call => call.arguments[0]), [CATALOG_URL]);
}
