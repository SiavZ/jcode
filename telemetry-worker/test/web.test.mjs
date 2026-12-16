// Purpose: Exercise page views, web quality, installation conversion and CORS handling.
// Invariants: Assertions cover validation, bounded fields, dataset positions and allowed and fallback origins.
// Outbound module/file tree:
// telemetry-worker/test/web.test.mjs
// ├── external: node:assert/strict [test]
// ├── external: node:test [test]
// ├── telemetry-worker/src/worker.js
// └── telemetry-worker/test/worker-fixture.mjs
import test from "node:test";
import assert from "node:assert/strict";
import worker from "../src/worker.js";
import { EVENT_URL, makeBody, postRequest, makeDb, makeFirehose, makeCtx } from "./worker-fixture.mjs";

// ---------------------------------------------------------------------------
// Website analytics events (web_pageview / web_cta_click)
// ---------------------------------------------------------------------------

function makeWebBody(overrides = {}) {
  return {
    event: "web_pageview",
    visitor_id: "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee",
    path: "/pricing",
    referrer: "https://news.ycombinator.com/",
    utm_source: "hn",
    utm_medium: "social",
    utm_campaign: "launch",
    event_id: "web-event-1",
    session_id: "web-session-1",
    pageview_id: "web-pageview-1",
    ...overrides,
  };
}

test("web_pageview is normalized and stored in events + web_details", async () => {
  const db = makeDb();
  const ctx = makeCtx();

  const response = await worker.fetch(postRequest(makeWebBody()), { DB: db }, ctx);
  const json = await response.json();

  assert.equal(response.status, 200);
  assert.equal(json.ok, true);
  assert.equal(json.durable, true);

  const eventsInsert = db.executed.find(({ sql }) => /INSERT OR IGNORE INTO events/.test(sql));
  assert.ok(eventsInsert, "events row inserted");
  // visitor_id doubles as the telemetry id; version/os/arch are defaulted.
  assert.ok(eventsInsert.values.includes("aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee"));
  assert.ok(eventsInsert.values.includes("web"));

  const detailInsert = db.executed.find(({ sql }) => /INSERT OR IGNORE INTO web_details/.test(sql));
  assert.ok(detailInsert, "web_details row inserted");
  assert.ok(detailInsert.values.includes("/pricing"));
  assert.ok(detailInsert.values.includes("hn"));
});

test("web_pageview without event_id mints one so web_details still lands", async () => {
  // Defensive compatibility for older beacons and hand-written clients.
  const db = makeDb();
  const ctx = makeCtx();

  const body = makeWebBody();
  delete body.event_id;
  const response = await worker.fetch(postRequest(body), { DB: db }, ctx);
  assert.equal(response.status, 200);

  const detailInsert = db.executed.find(({ sql }) => /INSERT OR IGNORE INTO web_details/.test(sql));
  assert.ok(detailInsert, "web_details row inserted despite missing event_id");
  assert.ok(detailInsert.values.includes("/pricing"));
});

test("web_pageview without visitor_id is rejected", async () => {
  const db = makeDb();
  const response = await worker.fetch(
    postRequest(makeWebBody({ visitor_id: undefined })),
    { DB: db },
    makeCtx(),
  );
  assert.equal(response.status, 400);
});

test("web_pageview without path is rejected", async () => {
  const db = makeDb();
  const response = await worker.fetch(
    postRequest(makeWebBody({ path: undefined })),
    { DB: db },
    makeCtx(),
  );
  assert.equal(response.status, 400);
});

test("web_cta_click requires cta", async () => {
  const db = makeDb();
  const missing = await worker.fetch(
    postRequest(makeWebBody({ event: "web_cta_click" })),
    { DB: db },
    makeCtx(),
  );
  assert.equal(missing.status, 400);

  const ok = await worker.fetch(
    postRequest(makeWebBody({ event: "web_cta_click", cta: "plus_early_access" })),
    { DB: db },
    makeCtx(),
  );
  assert.equal(ok.status, 200);
  const detailInsert = db.executed.find(({ sql }) => /INSERT OR IGNORE INTO web_details/.test(sql));
  assert.ok(detailInsert.values.includes("plus_early_access"));
});

test("install CTA details retain the anonymous conversion dimensions", async () => {
  const db = makeDb();
  const webFirehose = makeFirehose();
  const installFirehose = makeFirehose();
  const conversionId = "11111111-2222-4333-8444-555555555555";
  const response = await worker.fetch(
    postRequest(makeWebBody({
      event: "web_cta_click",
      cta: "install",
      conversion_id: conversionId,
      placement: "hero",
      install_method: "shell",
    })),
    { DB: db, FIREHOSE_WEB: webFirehose, FIREHOSE_INSTALL: installFirehose },
    makeCtx(),
  );
  assert.equal(response.status, 200);
  const detailInsert = db.executed.find(({ sql }) => /INSERT OR IGNORE INTO web_details/.test(sql));
  assert.ok(detailInsert.values.includes(conversionId));
  assert.ok(detailInsert.values.includes("web-pageview-1"));
  assert.ok(detailInsert.values.includes("hero"));
  assert.ok(detailInsert.values.includes("shell"));
  assert.equal(webFirehose.points.length, 1);
  assert.equal(installFirehose.points.length, 1);
  assert.deepEqual(installFirehose.points[0].indexes, [conversionId]);
  assert.equal(installFirehose.points[0].blobs[0], "web_cta_click");
  assert.equal(installFirehose.points[0].blobs[2], conversionId);
  assert.equal(installFirehose.points[0].blobs[6], "hero");
});

function makeInstallFunnelBody(overrides = {}) {
  return {
    id: "11111111-2222-4333-8444-555555555555",
    event: "install_funnel",
    version: "web",
    os: "web",
    arch: "web",
    conversion_id: "11111111-2222-4333-8444-555555555555",
    stage: "script_request",
    outcome: "success",
    source: "install_endpoint",
    install_method: "shell",
    ...overrides,
  };
}

test("install funnel stages are validated and persisted in install_details", async () => {
  const db = makeDb();
  const installFirehose = makeFirehose();
  const response = await worker.fetch(
    postRequest(makeInstallFunnelBody()),
    { DB: db, FIREHOSE_INSTALL: installFirehose },
    makeCtx(),
  );
  assert.equal(response.status, 200);
  const detailInsert = db.executed.find(({ sql }) => /INSERT OR IGNORE INTO install_details/.test(sql));
  assert.ok(detailInsert, "install_details row inserted");
  assert.ok(detailInsert.values.includes("script_request"));
  assert.ok(detailInsert.values.includes("success"));
  assert.equal(installFirehose.points.length, 1);
  assert.equal(installFirehose.points[0].blobs[3], "script_request");
  assert.equal(installFirehose.points[0].blobs[4], "success");

  const invalid = await worker.fetch(
    postRequest(makeInstallFunnelBody({ conversion_id: "not-a-uuid" })),
    { DB: makeDb() },
    makeCtx(),
  );
  assert.equal(invalid.status, 400);
});

test("first-run install events join to the conversion id without widening events", async () => {
  const db = makeDb();
  const conversionId = "11111111-2222-4333-8444-555555555555";
  const response = await worker.fetch(
    postRequest(makeBody({
      event: "install",
      event_id: "install-event-1",
      step: undefined,
      install_conversion_id: conversionId,
    })),
    { DB: db },
    makeCtx(),
  );
  assert.equal(response.status, 200);
  const eventInsert = db.executed.find(({ sql }) => /INSERT OR IGNORE INTO events/.test(sql));
  assert.equal(eventInsert.sql.includes("conversion_id"), false);
  const detailInsert = db.executed.find(({ sql }) => /INSERT OR IGNORE INTO install_details/.test(sql));
  assert.ok(detailInsert.values.includes(conversionId));
  assert.ok(detailInsert.values.includes("first_run"));
  assert.ok(detailInsert.values.includes("cli"));
});

test("web free-text fields are length-capped (size defense)", async () => {
  const db = makeDb();
  const response = await worker.fetch(
    postRequest(makeWebBody({ path: "/" + "x".repeat(5000), referrer: "r".repeat(5000) })),
    { DB: db },
    makeCtx(),
  );
  assert.equal(response.status, 200);
  const detailInsert = db.executed.find(({ sql }) => /INSERT OR IGNORE INTO web_details/.test(sql));
  for (const value of detailInsert.values) {
    assert.ok(String(value).length <= 200, "web detail values capped at 200 chars");
  }
});

test("web events are firehosed to FIREHOSE_WEB with visitor_id as index1", async () => {
  const db = makeDb();
  const firehose = makeFirehose();
  const webFirehose = makeFirehose();

  const response = await worker.fetch(
    postRequest(makeWebBody({ event: "web_cta_click", cta: "install" })),
    { DB: db, FIREHOSE: firehose, FIREHOSE_WEB: webFirehose },
    makeCtx(),
  );
  const json = await response.json();

  assert.equal(json.firehose, true);
  assert.equal(firehose.points.length, 0, "CLI firehose untouched by web events");
  assert.equal(webFirehose.points.length, 1);
  const point = webFirehose.points[0];
  assert.deepEqual(point.indexes, ["aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee"]);
  // FIREHOSE_WEB_SCHEMA blob positions (append-only contract):
  assert.equal(point.blobs[0], "web_cta_click"); // blob1 = event
  assert.equal(point.blobs[7], "/pricing"); // blob8 = path
  assert.equal(point.blobs[9], "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee"); // blob10 = visitor_id
  assert.equal(point.blobs[13], "install"); // blob14 = cta
});

test("web_vital validates, caps, stores, and appends firehose fields", async () => {
  const db = makeDb();
  const webFirehose = makeFirehose();
  const response = await worker.fetch(
    postRequest(makeWebBody({
      event: "web_vital",
      metric_name: "LCP",
      metric_value: 999_999,
      rating: "poor",
      message: "must not persist",
      url: "https://jcode.sh/private?token=secret",
    })),
    { DB: db, FIREHOSE_WEB: webFirehose },
    makeCtx(),
  );

  assert.equal(response.status, 200);
  const detailInsert = db.executed.find(({ sql }) => /INSERT OR IGNORE INTO web_details/.test(sql));
  assert.ok(detailInsert.sql.includes("metric_name"));
  assert.ok(detailInsert.sql.includes("metric_value"));
  assert.ok(detailInsert.sql.includes("rating"));
  assert.ok(detailInsert.values.includes("LCP"));
  assert.ok(detailInsert.values.includes(300_000));
  assert.ok(detailInsert.values.includes("poor"));
  assert.ok(!detailInsert.values.some((value) => String(value).includes("must not persist")));
  assert.ok(!detailInsert.values.some((value) => String(value).includes("token=secret")));

  const point = webFirehose.points[0];
  assert.equal(point.blobs[17], "LCP"); // blob18 = metric_name
  assert.equal(point.blobs[18], "poor"); // blob19 = rating
  assert.equal(point.blobs[19], ""); // blob20 = error_kind
  assert.equal(point.doubles[1], 300_000); // double2 = metric_value
});

test("web_vital accepts only standard finite nonnegative metrics and ratings", async () => {
  const invalidBodies = [
    { metric_name: "FID", metric_value: 1, rating: "good" },
    { metric_name: "CLS", metric_value: -1, rating: "poor" },
    { metric_name: "CLS", metric_value: "0.1", rating: "good" },
    { metric_name: "CLS", metric_value: null, rating: "good" },
    { metric_name: "CLS", metric_value: 0.1, rating: "okay" },
  ];
  for (const fields of invalidBodies) {
    const response = await worker.fetch(
      postRequest(makeWebBody({ event: "web_vital", ...fields })),
      { DB: makeDb(), FIREHOSE_WEB: makeFirehose() },
      makeCtx(),
    );
    assert.equal(response.status, 400, JSON.stringify(fields));
  }

  const clsDb = makeDb();
  const clsResponse = await worker.fetch(
    postRequest(makeWebBody({ event: "web_vital", metric_name: "CLS", metric_value: 99, rating: "poor" })),
    { DB: clsDb },
    makeCtx(),
  );
  assert.equal(clsResponse.status, 200);
  const clsInsert = clsDb.executed.find(({ sql }) => /INSERT OR IGNORE INTO web_details/.test(sql));
  assert.ok(clsInsert.values.includes(10));
});

test("web_error stores only an allowed coarse classification", async () => {
  for (const error_kind of ["script", "promise", "resource"]) {
    const db = makeDb();
    const webFirehose = makeFirehose();
    const response = await worker.fetch(
      postRequest(makeWebBody({
        event: "web_error",
        error_kind,
        error_message: "private failure detail",
        stack: "secret stack",
        filename: "https://cdn.example/private.js",
      })),
      { DB: db, FIREHOSE_WEB: webFirehose },
      makeCtx(),
    );
    assert.equal(response.status, 200);
    const detailInsert = db.executed.find(({ sql }) => /INSERT OR IGNORE INTO web_details/.test(sql));
    assert.ok(detailInsert.values.includes(error_kind));
    assert.ok(!detailInsert.values.some((value) => /private|secret|cdn\.example|ycombinator/.test(String(value))));
    assert.equal(webFirehose.points[0].blobs[19], error_kind); // blob20
  }

  const rejected = await worker.fetch(
    postRequest(makeWebBody({ event: "web_error", error_kind: "TypeError: secret" })),
    { DB: makeDb() },
    makeCtx(),
  );
  assert.equal(rejected.status, 400);
});

// ---------------------------------------------------------------------------
// CORS for the website beacon
// ---------------------------------------------------------------------------

test("OPTIONS preflight from jcode.sh echoes the origin", async () => {
  const response = await worker.fetch(
    new Request(EVENT_URL, {
      method: "OPTIONS",
      headers: { Origin: "https://jcode.sh" },
    }),
    { DB: makeDb() },
    makeCtx(),
  );
  assert.equal(response.headers.get("Access-Control-Allow-Origin"), "https://jcode.sh");
  assert.equal(response.headers.get("Vary"), "Origin");
  assert.ok(/POST/.test(response.headers.get("Access-Control-Allow-Methods")));
});

test("OPTIONS preflight from the production website echoes the origin", async () => {
  const response = await worker.fetch(
    new Request(EVENT_URL, {
      method: "OPTIONS",
      headers: { Origin: "https://solosystems.dev" },
    }),
    { DB: makeDb(), ALLOWED_ORIGIN: "https://fallback.example" },
    makeCtx(),
  );
  assert.equal(response.headers.get("Access-Control-Allow-Origin"), "https://solosystems.dev");
  assert.equal(response.headers.get("Vary"), "Origin");
});

test("OPTIONS preflight from pages.dev preview echoes the origin", async () => {
  const response = await worker.fetch(
    new Request(EVENT_URL, {
      method: "OPTIONS",
      headers: { Origin: "https://solosystems.pages.dev" },
    }),
    { DB: makeDb() },
    makeCtx(),
  );
  assert.equal(response.headers.get("Access-Control-Allow-Origin"), "https://solosystems.pages.dev");
});

test("other origins fall back to ALLOWED_ORIGIN default", async () => {
  const response = await worker.fetch(
    new Request(EVENT_URL, {
      method: "OPTIONS",
      headers: { Origin: "https://evil.example" },
    }),
    { DB: makeDb() },
    makeCtx(),
  );
  assert.equal(response.headers.get("Access-Control-Allow-Origin"), "*");
});

test("POST responses from the beacon origin carry CORS headers", async () => {
  const db = makeDb();
  const request = new Request(EVENT_URL, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Origin: "https://jcode.sh",
    },
    body: JSON.stringify(makeWebBody()),
  });
  const response = await worker.fetch(request, { DB: db }, makeCtx());
  assert.equal(response.status, 200);
  assert.equal(response.headers.get("Access-Control-Allow-Origin"), "https://jcode.sh");
});
