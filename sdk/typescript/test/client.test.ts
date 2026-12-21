// Purpose: Exercise framing, handshakes, correlated replies, turns, checkpoints and interrupt handling over local sockets.
// Invariants: Preserve byte-split Unicode, isolate session events and retain legacy request shapes when optional fields are absent.
// Outbound module/file tree:
// sdk/typescript/test/client.test.ts
// ├── external: node:assert/strict [test]
// ├── external: node:fs [test]
// ├── external: node:os [test]
// ├── external: node:path [test]
// ├── external: node:test [test]
// ├── sdk/typescript/src/index.ts
// └── sdk/typescript/test/mock-harness.ts
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  JcodeClient,
  HarnessError,
  NdjsonDecoder,
  type MediaAttachment,
} from "../dist/index.js";
import { startMockHarness } from "./mock-harness.ts";
import os from "node:os";
import path from "node:path";
import fs from "node:fs";
import type { RewindCheckpoint, RewindResult, RewindTargetKind } from "../dist/index.js";

test("ndjson decoder reassembles frames split across chunks", () => {
  const decoder = new NdjsonDecoder();
  assert.deepEqual(decoder.push('{"v":1,"ev":"p'), []);
  assert.deepEqual(decoder.push('ong"}\n\n{"v":1,"ev":"ok"}\n'), [
    { v: 1, ev: "pong" },
    { v: 1, ev: "ok" },
  ]);
});

test("ndjson decoder preserves UTF-8 across every byte split", () => {
  const frame = { v: 1, ev: "text_delta", text: "你好🙂" };
  const bytes = Buffer.from(JSON.stringify(frame) + "\n");
  for (let split = 1; split < bytes.length; split++) {
    const decoder = new NdjsonDecoder();
    assert.deepEqual(decoder.push(bytes.subarray(0, split)), []);
    assert.deepEqual(decoder.push(bytes.subarray(split)), [frame], `split at byte ${split}`);
  }
});

test("ndjson decoder keeps byte and string chunks in order", () => {
  const decoder = new NdjsonDecoder();
  assert.deepEqual(decoder.push(Buffer.concat([Buffer.from('{"text":"'), Buffer.from([0xe4])])), []);
  assert.deepEqual(decoder.push('!"}\n'), [{ text: "\uFFFD!" }]);
  assert.deepEqual(decoder.push(Buffer.from('{"text":"好"}\n')), [{ text: "好" }]);
});

test("handshake records server identity and capabilities", async () => {
  const server = await startMockHarness();
  const client = await JcodeClient.connect({ socketPath: server.socketPath });
  assert.equal(client.server, "mock/0.1");
  assert.deepEqual(client.capabilities, ["sessions", "streaming"]);
  client.close();
  await server.close();
});

for (const failure of ["timeout", "write", "unexpected reply"] as const) {
  test(`failed handshake closes the transport once and preserves the ${failure} error`, async (t) => {
    t.mock.timers.enable({ apis: ["setTimeout"] });
    const writeError = new Error("write failed");
    let closes = 0;
    let receive: (line: string) => void;
    const connecting = JcodeClient.connect({
      requestTimeoutMs: 100,
      transport: {
        onData(listener) { receive = listener; },
        onClose() {},
        write() {
          if (failure === "write") throw writeError;
          if (failure === "unexpected reply") receive('{"reply_to":1,"ev":"pong"}\n');
        },
        close() { closes++; throw new Error("cleanup failed"); },
      },
    });
    t.mock.timers.tick(100);
    await assert.rejects(connecting, (error) => failure === "write" ? error === writeError :
      error instanceof HarnessError && error.code === (failure === "timeout" ? "timeout" : "handshake_failed"));
    assert.equal(closes, 1);
  });
}

for (const targetKind of [undefined, "user_prompt", "assistant_message"] as const satisfies readonly (RewindTargetKind | undefined)[]) {
test(`checkpoint helpers return ${targetKind ?? "legacy"} results after streamed history`, async () => {
  const checkpoint: RewindCheckpoint = { id: "cp1", message_index: 0, prompt: "original", can_restore_files: true, changed_file_count: 1 };
  const result: RewindResult = { mode: "conversation_only", prompt: targetKind === "assistant_message" ? "" : "original", removed_messages: 2, restored_files: 0 };
  if (targetKind !== undefined) {
    checkpoint.target_kind = targetKind;
    result.target_kind = targetKind;
  }
  if (targetKind !== "assistant_message") {
    result.images = [["image/png", "aW1hZ2UtYnl0ZXM="]];
  }
  const server = await startMockHarness({
    onRequest(request, send) {
      if (request.req === "list_rewind_checkpoints") {
        assert.equal(request.session_id, "s1");
        send({ v: 1, reply_to: request.id, ev: "rewind_checkpoints", session_id: "s1", checkpoints: [checkpoint] });
      } else if (request.req === "rewind_checkpoint") {
        assert.equal(request.checkpoint_id, "cp1");
        assert.equal(request.mode, "conversation_only");
        send({ v: 1, ev: "history", session_id: "s1", messages: [] });
        send({ v: 1, reply_to: request.id, ev: "rewind_complete", session_id: "s1", result });
      }
    },
  });
  const client = await JcodeClient.connect({ socketPath: server.socketPath });
  const order: string[] = [];
  client.on("history", () => order.push("history"));
  try {
    assert.deepEqual(await client.listRewindCheckpoints("s1"), [checkpoint]);
    assert.deepEqual(await client.rewindCheckpoint("s1", "cp1", "conversation_only"), result);
    order.push("complete");
    assert.deepEqual(order, ["history", "complete"]);
    if (targetKind === undefined) {
      assert.equal(Object.hasOwn(checkpoint, "target_kind"), false);
      assert.equal(Object.hasOwn(result, "target_kind"), false);
    }
  } finally {
    client.close();
    await server.close();
  }
});
}

test("replies are correlated by id even when out of order", async () => {
  const server = await startMockHarness({
    onRequest(request, send) {
      if (request.req === "ping") {
        // Answer late, after the list_sessions that followed it.
        setTimeout(() => send({ v: 1, reply_to: request.id, ev: "pong" }), 30);
      }
      if (request.req === "list_sessions") {
        send({
          v: 1,
          reply_to: request.id,
          ev: "sessions",
          sessions: [{ session_id: "s1", status: "idle" }],
        });
      }
    },
  });
  const client = await JcodeClient.connect({ socketPath: server.socketPath });
  const [, sessions] = await Promise.all([client.ping(), client.listSessions()]);
  assert.deepEqual(sessions, [{ session_id: "s1", status: "idle" }]);
  client.close();
  await server.close();
});

test("error frames reject as HarnessError", async () => {
  const server = await startMockHarness({
    onRequest(request, send) {
      send({
        v: 1,
        reply_to: request.id,
        ev: "error",
        code: "unknown_session",
        message: "no such session",
      });
    },
  });
  const client = await JcodeClient.connect({ socketPath: server.socketPath });
  await assert.rejects(() => client.attachSession("nope"), (error: unknown) => {
    assert.ok(error instanceof HarnessError);
    assert.equal((error as HarnessError).code, "unknown_session");
    return true;
  });
  client.close();
  await server.close();
});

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

test("sendMessage supports context-only options and waits for request completion", async () => {
  let received: any;
  const server = await startMockHarness({
    onRequest(request, send) {
      if (request.req === "send_message") {
        received = request;
        send({ v: 1, reply_to: request.id, ev: "ok" });
      }
    },
  });
  const client = await JcodeClient.connect({ socketPath: server.socketPath });
  await client.sendMessage("s1", "context", {
    noReply: true,
    images: [["image/png", "abc"]],
  });
  assert.equal(received.no_reply, true);
  assert.deepEqual(received.images, [["image/png", "abc"]]);
  client.close();
  await server.close();
});

test("sendMessage retains the legacy images argument", async () => {
  let received: any;
  const server = await startMockHarness({
    onRequest(request, send) {
      if (request.req === "send_message") {
        received = request;
        send({ v: 1, ev: "message_accepted", session_id: request.session_id });
      }
    },
  });
  const client = await JcodeClient.connect({ socketPath: server.socketPath });
  await client.sendMessage("s1", "normal", [["image/jpeg", "xyz"]]);
  assert.deepEqual(received.images, [["image/jpeg", "xyz"]]);
  assert.equal(received.no_reply, undefined);
  client.close();
  await server.close();
});

test("sendMessage noReply waits for request ok and does not wait for turn events", async () => {
  let observed: any;
  const server = await startMockHarness({
    onRequest(request, send) {
      if (request.req === "send_message") {
        observed = request;
        send({ v: 1, reply_to: request.id, ev: "ok" });
      }
    },
  });
  const client = await JcodeClient.connect({ socketPath: server.socketPath });
  const seenTurn = new Promise<boolean>((resolve) => {
    const timer = setTimeout(() => resolve(false), 20);
    timer.unref?.();
    client.once("turn_done", () => {
      clearTimeout(timer);
      resolve(true);
    });
  });

  await client.sendMessage("s1", "context only", { noReply: true });

  assert.equal(observed.req, "send_message");
  assert.equal(observed.session_id, "s1");
  assert.equal(observed.content, "context only");
  assert.equal(observed.no_reply, true);
  assert.equal(await seenTurn, false);
  client.close();
  await server.close();
});

test("events() buffers while the consumer is busy and filters by session", async () => {
  const server = await startMockHarness();
  const client = await JcodeClient.connect({ socketPath: server.socketPath });
  const stream = client.events("s1");
  const collected: string[] = [];
  const consumer = (async () => {
    for await (const event of stream) {
      if (event.ev === "text_delta") {
        collected.push((event as { text: string }).text);
        await new Promise((r) => setTimeout(r, 10));
      }
      if (event.ev === "turn_done") break;
    }
  })();
  for (const text of ["a", "b", "c"]) {
    server.broadcast({ v: 1, ev: "text_delta", session_id: "s1", text });
  }
  server.broadcast({ v: 1, ev: "text_delta", session_id: "s2", text: "x" });
  server.broadcast({ v: 1, ev: "turn_done", session_id: "s1" });
  await consumer;
  assert.deepEqual(collected, ["a", "b", "c"]);
  client.close();
  await server.close();
});

test("events() return settles a pending next call", async () => {
  const server = await startMockHarness();
  const client = await JcodeClient.connect({ socketPath: server.socketPath });
  const stream = client.events("s1");
  const pending = stream.next();
  await stream.return();
  assert.deepEqual(await pending, { value: undefined, done: true });
  await client.close();
  await server.close();
});

test("unknown event kinds still surface on the generic channel", async () => {
  const server = await startMockHarness();
  const client = await JcodeClient.connect({ socketPath: server.socketPath });
  const seen = new Promise<any>((resolve) => client.once("event", resolve));
  server.broadcast({ v: 1, ev: "some_future_event", payload: 1 });
  const frame = await seen;
  assert.equal(frame.ev, "some_future_event");
  client.close();
  await server.close();
});

test("pending requests reject when the connection drops", async () => {
  const server = await startMockHarness();
  const client = await JcodeClient.connect({ socketPath: server.socketPath });
  const pending = client.ping();
  await server.close();
  await assert.rejects(() => pending);
});

test("a missing bridge socket explains how to start it", async () => {
  const missing = path.join(os.tmpdir(), `jcode-sdk-absent-${process.pid}.sock`);
  await assert.rejects(
    () => JcodeClient.connect({ socketPath: missing }),
    (error: HarnessError) => {
      assert.equal(error.name, "HarnessError");
      assert.equal(error.code, "connect_failed");
      assert.match(error.message, /jcode api-bridge/);
      assert.match(error.message, new RegExp(missing.replace(/[/\\]/g, "\\$&")));
      return true;
    },
  );
});

test("a stale socket file reports a dead bridge, not a missing one", async () => {
  // A bridge killed with SIGKILL leaves its socket file behind, so the path
  // exists and dialling gets ECONNREFUSED. "Not found" would send the user
  // looking for a config problem that is not there.
  const stale = path.join(os.tmpdir(), `jcode-sdk-stale-${process.pid}.sock`);
  fs.writeFileSync(stale, "");
  try {
    await assert.rejects(
      () => JcodeClient.connect({ socketPath: stale }),
      (error: HarnessError) => {
        assert.equal(error.code, "connect_failed");
        assert.match(error.message, /stale socket file|not a socket|could not connect/);
        return true;
      },
    );
  } finally {
    fs.rmSync(stale, { force: true });
  }
});
