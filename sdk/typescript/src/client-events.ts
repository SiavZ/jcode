// Purpose: Match message acknowledgements and stream buffered events from one connection or discovered sessions.
// Invariants: Listen before notifying. Drain received session events on close and stop global discovery and child connections on abort, overflow or return.
// Outbound module/file tree:
// sdk/typescript/src/client-events.ts
// ├── external: node:events [build]
// ├── sdk/typescript/src/errors.ts
// └── sdk/typescript/src/protocol.ts
// Inbound consuming file tree:
// sdk/typescript/src/client-events.ts
// ├── sdk/typescript/src/client.ts
// └── sdk/typescript/test/error-docs.test.ts
import type { EventEmitter } from "node:events";
import type { ApiEvent, ApiRequest, MediaAttachment, ServerFrame, SessionInfo } from "./protocol.js";
import { HarnessError } from "./errors.js";

export interface GlobalEventsOptions {
  /** Stop discovery and close every per-session child connection. */
  signal?: AbortSignal;
  /** Milliseconds between checks for newly created sessions. Defaults to 1000. */
  discoveryIntervalMs?: number;
  /** Maximum events waiting for the consumer before the iterator fails loudly. Defaults to 10000. */
  maxBufferedEvents?: number;
}

export interface SendMessageOptions {
  /** Attach images or videos to the persisted user message. */
  images?: MediaAttachment[];
  /** Persist the message as context without starting a model turn. */
  noReply?: boolean;
  /** Wait for message_accepted when starting a normal model turn. */
  waitForAccept?: boolean;
  /** Maximum acknowledgement wait in milliseconds. */
  acceptTimeoutMs?: number;
}

export function notifyMessage(
  client: EventEmitter & { notify(request: ApiRequest): void },
  sessionId: string,
  content: string,
  images: MediaAttachment[],
  options: Pick<SendMessageOptions, "waitForAccept" | "acceptTimeoutMs">,
  reminder?: string,
): Promise<void> | undefined {
  const accepted = (options.waitForAccept ?? true)
    ? waitForAcceptance(client, sessionId, options.acceptTimeoutMs ?? 10_000)
    : undefined;
  try {
    client.notify({
      req: "send_message",
      session_id: sessionId,
      content,
      images,
      ...(reminder ? { system_reminder: reminder } : {}),
    });
  } catch (error) {
    accepted?.cancel();
    throw error;
  }
  return accepted?.promise;
}

/** `cancel()` releases the listeners and timer when the triggering write failed. */
function waitForAcceptance(
  client: EventEmitter,
  sessionId: string,
  timeoutMs: number,
): { promise: Promise<void>; cancel: () => void } {
  let finish!: () => void;
  const promise = new Promise<void>((resolve) => {
    finish = () => {
      clearTimeout(timer);
      client.off("event", onEvent);
      client.off("close", finish);
      resolve();
    };
    const onEvent = (frame: ServerFrame) => {
      if (frame.ev === "message_accepted" && frame.session_id === sessionId) finish();
    };
    // Resolving on timeout rather than rejecting keeps a missing ack from
    // failing an otherwise healthy turn: the stream is the source of truth.
    const timer = setTimeout(finish, timeoutMs);
    timer.unref?.();
    client.on("event", onEvent);
    client.once("close", finish);
  });
  return { promise, cancel: finish };
}

export function sessionEvents(client: EventEmitter, closed: boolean, sessionId?: string): AsyncIterableIterator<ApiEvent> {
  const queue: ApiEvent[] = [];
  let resolveNext: ((result: IteratorResult<ApiEvent>) => void) | undefined;
  let done = false;

  const onEvent = (frame: ServerFrame) => {
    const owner = frame.ev === "attached" || frame.ev === "session_forked"
      ? (frame.session as SessionInfo | undefined)?.session_id : frame.session_id;
    if (sessionId && owner !== undefined && owner !== sessionId) return;
    if (resolveNext) {
      const resolve = resolveNext;
      resolveNext = undefined;
      resolve({ value: frame as ApiEvent, done: false });
    } else {
      queue.push(frame as ApiEvent);
    }
  };
  const onClose = () => {
    // Drain frames already received, including a possible turn_done.
    done = true;
    client.off("event", onEvent);
    client.off("close", onClose);
    if (resolveNext) {
      const resolve = resolveNext;
      resolveNext = undefined;
      resolve({ value: undefined as never, done: true });
    }
  };
  const stop = (): Promise<IteratorResult<ApiEvent>> => {
    queue.length = 0;
    onClose();
    return Promise.resolve({ value: undefined as never, done: true });
  };

  if (closed) done = true;
  else {
    client.on("event", onEvent);
    client.once("close", onClose);
  }

  return {
    [Symbol.asyncIterator]() {
      return this;
    },
    next: () => {
      if (queue.length > 0) {
        return Promise.resolve({ value: queue.shift()!, done: false });
      }
      if (done) return stop();
      return new Promise<IteratorResult<ApiEvent>>((resolve) => {
        resolveNext = resolve;
      });
    },
    return: stop,
    throw: stop,
  };
}

interface ChildClient {
  events(sessionId: string): AsyncIterableIterator<ApiEvent>;
  attachSession(sessionId: string): Promise<SessionInfo>;
  close(): Promise<void>;
}

export function globalEvents(
  parent: EventEmitter,
  listSessions: () => Promise<SessionInfo[]>,
  connect: () => Promise<ChildClient>,
  options: GlobalEventsOptions,
): AsyncIterableIterator<ApiEvent> {
  const discoveryIntervalMs = options.discoveryIntervalMs ?? 1_000;
  const maxBufferedEvents = options.maxBufferedEvents ?? 10_000;
  if (!Number.isFinite(discoveryIntervalMs) || discoveryIntervalMs < 0) {
    throw new HarnessError("invalid_option", "discoveryIntervalMs must be a finite number >= 0");
  }
  if (!Number.isInteger(maxBufferedEvents) || maxBufferedEvents < 1) {
    throw new HarnessError("invalid_option", "maxBufferedEvents must be a positive integer");
  }

  type Waiter = {
    resolve: (result: IteratorResult<ApiEvent>) => void;
    reject: (error: Error) => void;
  };
  type Child = {
    client: ChildClient;
    stream: AsyncIterableIterator<ApiEvent>;
    pump?: Promise<void>;
  };

  const queue: ApiEvent[] = [];
  const children = new Map<string, Child>();
  const starting = new Set<string>();
  const startTasks = new Set<Promise<void>>();
  let waiter: Waiter | undefined;
  let stopped = false;
  let terminalError: Error | undefined;
  let discoveryTimer: NodeJS.Timeout | undefined;
  let cleanupPromise: Promise<void> | undefined;

  const settleWaiter = () => {
    if (!waiter) return;
    const pending = waiter;
    waiter = undefined;
    if (terminalError) pending.reject(terminalError);
    else pending.resolve({ value: undefined as never, done: true });
  };

  const onParentClose = (error?: Error) => {
    void finish(error);
  };
  const onAbort = () => {
    void finish();
  };

  const finish = (error?: Error): Promise<void> => {
    if (cleanupPromise) return cleanupPromise;
    stopped = true;
    terminalError = error;
    queue.length = 0;
    if (discoveryTimer) clearTimeout(discoveryTimer);
    parent.off("close", onParentClose);
    options.signal?.removeEventListener("abort", onAbort);
    settleWaiter();

    const closing: Promise<unknown>[] = [];
    for (const { client, stream, pump } of children.values()) {
      closing.push(Promise.resolve(stream.return?.(undefined as never)));
      closing.push(client.close());
      if (pump) closing.push(pump);
    }
    children.clear();
    closing.push(...startTasks);
    cleanupPromise = Promise.allSettled(closing).then(() => undefined);
    return cleanupPromise;
  };

  const enqueue = (event: ApiEvent) => {
    if (stopped) return;
    if (waiter) {
      const pending = waiter;
      waiter = undefined;
      pending.resolve({ value: event, done: false });
      return;
    }
    if (queue.length >= maxBufferedEvents) {
      void finish(
        new HarnessError(
          "event_buffer_overflow",
          `globalEvents consumer fell behind ${maxBufferedEvents} buffered events`,
        ),
      );
      return;
    }
    queue.push(event);
  };

  const startChild = async (sessionId: string): Promise<void> => {
    if (stopped || children.has(sessionId) || starting.has(sessionId)) return;
    starting.add(sessionId);
    let child: ChildClient | undefined;
    try {
      child = await connect();
      if (stopped) {
        await child.close();
        return;
      }
      const stream = child.events(sessionId);
      const childState: Child = { client: child, stream };
      children.set(sessionId, childState);
      await child.attachSession(sessionId);
      if (stopped) return;

      const pump = (async () => {
        try {
          for await (const event of stream) enqueue(event);
        } finally {
          if (children.get(sessionId) === childState) children.delete(sessionId);
          await childState.client.close();
        }
      })();
      childState.pump = pump;
      void pump;
    } catch (error) {
      if (child && children.get(sessionId)?.client === child) children.delete(sessionId);
      await child?.close();
      if (
        !stopped &&
        !(error instanceof HarnessError && error.code === "unknown_session")
      ) {
        void finish(error instanceof Error ? error : new Error(String(error)));
      }
    } finally {
      starting.delete(sessionId);
    }
  };

  const scan = async (): Promise<void> => {
    if (stopped) return;
    try {
      const sessions = await listSessions();
      if (stopped) return;
      const tasks = sessions.map((session) => {
        const task = startChild(session.session_id);
        startTasks.add(task);
        void task.finally(() => startTasks.delete(task));
        return task;
      });
      await Promise.allSettled(tasks);
    } catch (error) {
      if (!stopped) void finish(error instanceof Error ? error : new Error(String(error)));
    }
    if (!stopped && discoveryIntervalMs > 0) {
      discoveryTimer = setTimeout(() => void scan(), discoveryIntervalMs);
      discoveryTimer.unref?.();
    }
  };

  parent.once("close", onParentClose);
  if (options.signal?.aborted) void finish();
  else {
    options.signal?.addEventListener("abort", onAbort, { once: true });
    void scan();
  }

  return {
    [Symbol.asyncIterator]() {
      return this;
    },
    next: () => {
      if (queue.length > 0) {
        return Promise.resolve({ value: queue.shift()!, done: false });
      }
      if (terminalError) return Promise.reject(terminalError);
      if (stopped) {
        return Promise.resolve({ value: undefined as never, done: true });
      }
      if (waiter) {
        return Promise.reject(
          new HarnessError("concurrent_next", "globalEvents does not support concurrent next() calls"),
        );
      }
      return new Promise<IteratorResult<ApiEvent>>((resolve, reject) => {
        waiter = { resolve, reject };
      });
    },
    return: async () => {
      await finish();
      return { value: undefined as never, done: true };
    },
    throw: async (error?: unknown) => {
      await finish();
      throw error;
    },
  };
}
