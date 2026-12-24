// Purpose: Exercise full turns, their usage and soft interrupts over a local socket.
// Invariants: Isolate session events and keep the request shapes of older bridges.
// Outbound module/file tree:
// sdk/typescript/test/client-turns.test.ts
// ├── external: node:assert/strict [test]
// ├── external: node:test [test]
// ├── sdk/typescript/src/index.ts
// └── sdk/typescript/test/mock-harness.ts
import { test } from "node:test";
import assert from "node:assert/strict";
import { JcodeClient, type MediaAttachment } from "../dist/index.js";
import { startMockHarness } from "./mock-harness.ts";

test("run() collects a full turn and auto-approves permissions", async (t) => {
  const server = await startMockHarness({
    onRequest(request, send) {
      if (request.req === "send_message") {
        send({ v: 1, reply_to: request.id, ev: "ok" });
        const s = "s1";
        send({ v: 1, ev: "message_accepted", session_id: s });
        send({ v: 1, ev: "reasoning_delta", session_id: s, text: "think" });
        send({
          v: 1,
          ev: "permission_request",
          session_id: s,
          request_id: "p1",
          tool_name: "bash",
          description: "ls",
        });
        send({ v: 1, ev: "text_delta", session_id: s, text: "hello " });
        send({ v: 1, ev: "text_delta", session_id: s, text: "world" });
        send({
          v: 1,
          ev: "tool_done",
          session_id: s,
          call_id: "c1",
          name: "bash",
          output: "ok",
        });
        send({ v: 1, ev: "token_usage", session_id: s, input: 10, output: 4 });
        // A different session must not leak into this turn.
        send({ v: 1, ev: "text_delta", session_id: "other", text: "IGNORE" });
        send({ v: 1, ev: "turn_done", session_id: s });
      }
      if (request.req === "permission_response") {
        send({ v: 1, reply_to: request.id, ev: "ok" });
      }
    },
  });
  t.after(() => server.close());
  const client = await JcodeClient.connect({ socketPath: server.socketPath });
  t.after(() => client.close());
  const turn = await client.run("s1", "hi", { autoApprove: true });
  assert.equal(turn.text, "hello world");
  assert.equal(turn.reasoning, "think");
  assert.deepEqual(turn.toolCalls, [
    { callId: "c1", name: "bash", output: "ok", error: undefined },
  ]);
  assert.deepEqual(turn.usage, {
    input: 10, output: 4, cacheReadInput: undefined, cacheCreationInput: undefined, effectiveBudget: undefined,
  });
});

test("run sends mixed images and video on the existing images field", async (t) => {
  const images: MediaAttachment[] = [["image/png", "aW1hZ2U="], ["video/webm", "GkXfow=="]];
  let received: unknown;
  const server = await startMockHarness({
    onRequest(request, send) {
      if (request.req !== "send_message") return;
      received = request.images;
      send({ v: 1, ev: "message_accepted", session_id: "s1" });
      send({ v: 1, ev: "turn_done", session_id: "s1" });
    },
  });
  t.after(() => server.close());
  const client = await JcodeClient.connect({ socketPath: server.socketPath });
  t.after(() => client.close());
  await client.run("s1", "Compare", { images });
  assert.deepEqual(received, images);
});

test("softInterrupt preserves images, videos and the legacy text-only wire shape", async () => {
  const received: any[] = [];
  const server = await startMockHarness({
    onRequest(request, send) {
      received.push(request);
      send({ v: 1, reply_to: request.id, ev: "ok" });
    },
  });
  const client = await JcodeClient.connect({ socketPath: server.socketPath });
  try {
    const images: MediaAttachment[] = [["image/png", "aW1hZ2U="], ["video/webm", "GkXfow=="]];
    await client.softInterruptWithImages("s1", "look", images, true);
    await client.softInterrupt("s1", "text only");
    assert.deepEqual(received.map(({ v, id, ...request }) => request), [
      {
        req: "soft_interrupt", session_id: "s1", content: "look",
        images, urgent: true,
      },
      { req: "soft_interrupt", session_id: "s1", content: "text only", urgent: false },
    ]);
  } finally {
    client.close();
    await server.close();
  }
});

test("run() preserves cache creation, its TTL breakdown and the effective context budget", async (t) => {
  const server = await startMockHarness({
    onRequest(request, send) {
      if (request.req !== "send_message") return;
      send({ v: 1, reply_to: request.id, ev: "ok" });
      send({ v: 1, ev: "message_accepted", session_id: "s1" });
      send({ v: 1, ev: "token_usage", session_id: "s1", input: 10, output: 4,
        cache_read_input: 5, cache_creation_input: 42,
        cache_write_ttls: { five_minutes: 12, one_hour: 30 }, effective_budget: 90_000 });
      send({ v: 1, ev: "turn_done", session_id: "s1" });
    },
  });
  t.after(() => server.close());
  const client = await JcodeClient.connect({ socketPath: server.socketPath });
  t.after(() => client.close());
  const turn = await client.run("s1", "hi");
  assert.deepEqual(turn.usage, {
    input: 10, output: 4, cacheReadInput: 5, cacheCreationInput: 42,
    cacheWriteTtls: { fiveMinutes: 12, oneHour: 30 }, effectiveBudget: 90_000,
  });
});

test("run() replaces usage snapshots and distinguishes missing cache writes from zero", async (t) => {
  const server = await startMockHarness({
    onRequest(request, send) {
      if (request.req !== "send_message") return;
      send({ v: 1, reply_to: request.id, ev: "ok" });
      send({ v: 1, ev: "message_accepted", session_id: "s1" });
      send({ v: 1, ev: "token_usage", session_id: "s1", input: 10, output: 4,
        cache_read_input: 5, cache_creation_input: 42,
        cache_write_ttls: { five_minutes: 42, one_hour: 0 } });
      send({ v: 1, ev: "token_usage", session_id: "s1", input: 20, output: 6,
        cache_creation_input: request.content === "zero" ? 0 : undefined });
      send({ v: 1, ev: "turn_done", session_id: "s1" });
    },
  });
  t.after(() => server.close());
  const client = await JcodeClient.connect({ socketPath: server.socketPath });
  t.after(() => client.close());
  const latest = {
    input: 20, output: 6, cacheReadInput: undefined, cacheCreationInput: undefined, effectiveBudget: undefined,
  };
  assert.deepEqual((await client.run("s1", "zero")).usage, { ...latest, cacheCreationInput: 0 });
  assert.deepEqual((await client.run("s1", "unknown")).usage, latest);
});

test("soft interrupt ids: tag, cancel by id, and background result", async () => {
  const received: any[] = [];
  const server = await startMockHarness({
    capabilities: ["soft_interrupt_ids", "background_tool_result"],
    onRequest(request, send) {
      received.push(request);
      if (request.req === "cancel_soft_interrupts" && request.client_ids) {
        send({
          v: 1, reply_to: request.id, ev: "soft_interrupts_cancelled",
          cancelled: request.client_ids.filter((id: string) => id !== "f1"),
          not_queued: request.client_ids.filter((id: string) => id === "f1"),
        });
      } else if (request.req === "background_tool") {
        send({
          v: 1, reply_to: request.id, ev: "background_tool_result",
          moved: true, tool_call_id: "call_1", tool_name: "bash",
        });
      } else {
        send({ v: 1, reply_to: request.id, ev: "ok" });
      }
    },
  });
  const client = await JcodeClient.connect({ socketPath: server.socketPath });
  try {
    assert.ok(client.supports("soft_interrupt_ids"));
    await client.softInterruptWithId("s1", "steer", { clientId: "f1" });
    assert.deepEqual(
      await client.cancelSoftInterruptsById("s1", ["f1", "f2"]),
      { cancelled: ["f2"], notQueued: ["f1"] },
    );
    assert.equal(await client.cancelSoftInterrupt("s1", "f1"), false);
    assert.equal(await client.cancelSoftInterrupt("s1", "f2"), true);
    assert.deepEqual(await client.backgroundToolResult("s1"), {
      moved: true, toolCallId: "call_1", toolName: "bash",
    });
    await client.cancelSoftInterrupts("s1");
    const { v, id, ...first } = received[0];
    assert.deepEqual(first, {
      req: "soft_interrupt", session_id: "s1", content: "steer", urgent: false, client_id: "f1",
    });
    const clearAll = received.at(-1);
    assert.equal(clearAll.req, "cancel_soft_interrupts");
    assert.equal(clearAll.client_ids, undefined);
  } finally {
    client.close();
    await server.close();
  }
});

test("backgroundToolResult degrades to moved:false against an older bridge", async () => {
  const server = await startMockHarness({
    onRequest(request, send) {
      send({ v: 1, reply_to: request.id, ev: "ok" });
    },
  });
  const client = await JcodeClient.connect({ socketPath: server.socketPath });
  try {
    assert.deepEqual(await client.backgroundToolResult("s1"), { moved: false });
    await client.backgroundTool("s1");
  } finally {
    client.close();
    await server.close();
  }
});
