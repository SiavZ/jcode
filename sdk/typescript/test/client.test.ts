// Purpose: Exercise framing, handshakes, correlated replies, checkpoints, message sends and event streams over local sockets.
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
