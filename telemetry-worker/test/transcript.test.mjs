// Purpose: Exercise consent, redaction, upload size limits and private storage failures.
// Invariants: Only synthetic transcripts reach the fake bucket and assertions cover both redaction and ordinary code preservation.
// Outbound module/file tree:
// telemetry-worker/test/transcript.test.mjs
// ├── external: node:assert/strict [test]
// ├── external: node:test [test]
// ├── telemetry-worker/src/worker.js
// └── telemetry-worker/test/worker-fixture.mjs
import test from "node:test";
import assert from "node:assert/strict";
import worker from "../src/worker.js";
import { postRequest, makeDb } from "./worker-fixture.mjs";

const TRANSCRIPT_URL = "https://telemetry.example/v1/transcript";

function makeTranscriptBody(overrides = {}) {
  return {
    id: "11111111-2222-4333-8444-555555555555",
    event: "transcript",
    upload_id: "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee",
    consent_version: 1,
    schema_version: 6,
    version: "0.0.0-test",
    os: "linux",
    arch: "x86_64",
    provider: "test-provider",
    model: "test-model",
    end_reason: "normal_exit",
    message_count: 1,
    messages: [{ role: "user", content: [{ type: "text", text: "private prompt" }] }],
    ...overrides,
  };
}

function makeR2() {
  const puts = [];
  const deletes = [];
  return {
    puts,
    deletes,
    async put(key, value, options) { puts.push({ key, value, options }); },
    async delete(key) { deletes.push(key); },
  };
}

test("consented transcript is stored in private R2 with D1 metadata", async () => {
  const db = makeDb();
  const r2 = makeR2();
  const response = await worker.fetch(
    postRequest(makeTranscriptBody(), TRANSCRIPT_URL),
    { DB: db, TRANSCRIPTS: r2 },
    {},
  );

  assert.equal(response.status, 200);
  assert.equal(r2.puts.length, 1);
  assert.match(r2.puts[0].key, /^transcripts\/\d{4}-\d{2}\/aaaaaaaa-/);
  assert.match(r2.puts[0].value, /private prompt/);
  assert.equal(r2.puts[0].options.customMetadata.consent_version, "1");
  assert.ok(db.executed.some(({ sql }) => /INSERT INTO transcript_uploads/.test(sql)));
});

test("transcript storage redacts credentials but preserves ordinary code", async () => {
  const r2 = makeR2();
  const secret = "sk-ant-oat01-ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
  const bearer = "Bearer abcdefghijklmnopqrstuvwxyz0123456789";
  const code = "fn add(a: i32, b: i32) -> i32 { a + b }";
  const body = makeTranscriptBody({
    messages: [{
      role: "user",
      content: [{
        type: "tool_use",
        input: {
          source: code,
          api_key: secret,
          command: `curl -H 'Authorization: ${bearer}'\n${code}`,
        },
      }],
    }],
  });

  const response = await worker.fetch(
    postRequest(body, TRANSCRIPT_URL),
    { DB: makeDb(), TRANSCRIPTS: r2 },
    {},
  );
  assert.equal(response.status, 200);
  const stored = r2.puts[0].value;
  assert.ok(!stored.includes(secret));
  assert.ok(!stored.includes("abcdefghijklmnopqrstuvwxyz0123456789"));
  assert.match(stored, /\[REDACTED_SECRET\]/);
  assert.match(stored, /fn add\(a: i32, b: i32\)/);
});

test("transcript endpoint rejects missing explicit consent version", async () => {
  const response = await worker.fetch(
    postRequest(makeTranscriptBody({ consent_version: 0 }), TRANSCRIPT_URL),
    { DB: makeDb(), TRANSCRIPTS: makeR2() },
    {},
  );
  assert.equal(response.status, 400);
  assert.match(await response.text(), /Unsupported consent version/);
});

test("transcript endpoint fails closed when private storage is unavailable", async () => {
  const response = await worker.fetch(
    postRequest(makeTranscriptBody(), TRANSCRIPT_URL),
    { DB: makeDb() },
    {},
  );
  assert.equal(response.status, 503);
});

test("transcript endpoint rejects declared oversized payload before parsing", async () => {
  const request = postRequest(makeTranscriptBody(), TRANSCRIPT_URL);
  request.headers.set("content-length", String(9 * 1024 * 1024));
  const response = await worker.fetch(request, { DB: makeDb(), TRANSCRIPTS: makeR2() }, {});
  assert.equal(response.status, 413);
});
