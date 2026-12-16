// Purpose: Check TypeScript turn handling against the Rust SDK's event fixtures.
// Invariants: Only matching events reach a turn. Abnormal structured turns reject without retries and a buffered completion survives transport close.
// Outbound module/file tree:
// sdk/typescript/test/turn-parity.test.ts
// ├── crates/jcode-sdk/tests/turn-parity.json
// ├── external: node:assert/strict [test]
// ├── external: node:fs [test]
// ├── external: node:test [test]
// ├── sdk/typescript/src/index.ts
// └── sdk/typescript/test/mock-harness.ts
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { JcodeClient, type ApiEvent } from "../dist/index.js";
import { startMockHarness } from "./mock-harness.ts";

// Rust deserializes and reserializes each fixture in structured_output.rs.
const fixtures: Record<string, ApiEvent[]> = JSON.parse(readFileSync(
  new URL("../../../crates/jcode-sdk/tests/turn-parity.json", import.meta.url), "utf8",
));

test("Rust session, history and usage fields survive the public SDK", async (t) => {
  const server = await startMockHarness({
    onRequest(request, send) {
      if (request.req === "send_message") {
        for (const event of [...fixtures.other_session, ...fixtures.completed]) send({ v: 1, ...event });
      } else {
        const index = request.req === "list_sessions" ? 0 : 1;
        send({ v: 1, reply_to: request.id, ...fixtures.metadata[index] });
      }
    },
  });
  t.after(() => server.close());
  const client = await JcodeClient.connect({ socketPath: server.socketPath });
  t.after(() => client.close());
  const [session] = await client.listSessions();
  assert.deepEqual([session.saved, session.save_label, session.updated_at_ms, session.last_active_at_ms],
    [true, "draft", 100, 90]);
  const [tool, answer] = await client.getHistory("s1");
  assert.equal(tool.tool?.id, "call-1");
  assert.equal(tool.tool?.name, "read");
  assert.deepEqual(tool.tool?.input, { path: "notes" });
  assert.equal(answer.response_stats?.cache_creation_tokens, 55);
  const received: string[] = [];
  const turn = await client.run("s1", "hello", { onEvent: (event) => received.push(event.ev) });
  assert.deepEqual(received, fixtures.completed.map((event) => event.ev));
  assert.equal(turn.usage?.cacheCreationInput, 55);
});

test("abnormal structured turns reject without validating or retrying", async (t) => {
  let prompts = 0;
  let events: ApiEvent[] = [];
  const server = await startMockHarness({
    onRequest(_, send) {
      prompts++;
      for (const event of events) send({ v: 1, ...event });
    },
  });
  t.after(() => server.close());
  const client = await JcodeClient.connect({ socketPath: server.socketPath });
  t.after(() => client.close());
  for (const name of ["interrupted", "interrupted_valid", "failed", "failed_valid"]) {
    events = fixtures[name];
    prompts = 0;
    await assert.rejects(client.runStructured("s1", "summary", { schema: { type: "object" } }),
      { code: name.startsWith("failed") ? "internal" : "cancelled" });
    assert.equal(prompts, 1, name);
  }
  events = fixtures.failed_valid;
  assert.equal((await client.run("s1", "summary")).stopReason, "unknown");
});

test("close before acceptance or mid-answer fails, but a buffered turn_done wins", async () => {
  for (const count of [0, 2, fixtures.completed.length]) {
    let data: (chunk: string) => void;
    let close: (error?: Error) => void;
    const failure = new Error("transport lost");
    const client = await JcodeClient.connect({ transport: {
      onData(listener) { data = listener; },
      onClose(listener) { close = listener; },
      close() { close(); },
      write(line) {
        const { id, req } = JSON.parse(line);
        if (req === "hello") {
          data(JSON.stringify({ v: 1, ev: "hello_ok", reply_to: id }) + "\n");
          return;
        }
        for (const event of fixtures.completed.slice(0, count)) {
          data(JSON.stringify({ v: 1, ...event }) + "\n");
        }
        if (count) close(failure);
        close();
      },
    } });
    const turn = client.run("s1", "hello");
    if (count === 0) await assert.rejects(turn, { code: "disconnected" });
    else if (count === 2) await assert.rejects(turn, (error) => error === failure);
    else assert.equal((await turn).text, "done");
    assert.equal(client.listenerCount("event"), 0);
  }
});

test("late replies stay out of turns while notification and unsolicited errors reach them", async (t) => {
  let expired: number;
  const server = await startMockHarness({
    onRequest(request, send) {
      const error = { v: 1, ev: "error", code: "unknown_session", message: "rejected" };
      if (request.req === "list_sessions") expired = request.id;
      else if (request.content === "reject") send({ ...error, reply_to: request.id });
      else if (request.content === "unsolicited") send(error);
      else {
        send({ ...error, reply_to: expired });
        for (const event of fixtures.completed) send({ v: 1, ...event });
      }
    },
  });
  t.after(() => server.close());
  const client = await JcodeClient.connect({ socketPath: server.socketPath, requestTimeoutMs: 200 });
  t.after(() => client.close());
  await assert.rejects(client.listSessions(), { code: "timeout" });
  assert.equal((await client.run("s1", "hello")).text, "done");
  await assert.rejects(client.run("s1", "reject"), { code: "unknown_session" });
  await assert.rejects(client.run("s1", "unsolicited"), { code: "unknown_session" });
});
