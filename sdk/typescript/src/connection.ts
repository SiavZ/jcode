// Purpose: Dial the harness, route incoming frames and manage pending requests and tool callbacks on one connection.
// Invariants: Odd reply IDs settle pending requests only. Install handlers synchronously on acknowledgement and reject pending requests on disconnect.
// Outbound module/file tree:
// sdk/typescript/src/connection.ts
// ├── external: jcode api-bridge [runtime]
// ├── external: node:events [build]
// ├── external: node:net [runtime]
// ├── sdk/typescript/src/errors.ts
// ├── sdk/typescript/src/framing.ts
// ├── sdk/typescript/src/protocol.ts
// ├── sdk/typescript/src/sockets.ts
// └── sdk/typescript/src/tools.ts
// Inbound consuming file tree:
// sdk/typescript/src/connection.ts
// ├── sdk/typescript/src/client.ts
// └── sdk/typescript/test/error-docs.test.ts
import net from "node:net";
import type { EventEmitter } from "node:events";
import { NdjsonDecoder, encodeFrame } from "./framing.js";
import { normalizeHistoryUsage, normalizeTokenUsage } from "./usage.js";
import { transportEndpoint } from "./sockets.js";
import { HarnessError } from "./errors.js";
import { ToolCallbacks, prepareTools, type SessionToolsOptions, type ToolResult } from "./tools.js";
import { API_VERSION_MAJOR, type ApiEvent, type ApiRequest, type ServerFrame } from "./protocol.js";

/** Minimal duplex transport so tests and future WebSockets can plug in. */
export interface Transport {
  write(data: string): void;
  onData(listener: (chunk: Buffer | string) => void): void;
  onClose(listener: (error?: Error) => void): void;
  close(): void;
}

export function unixSocketTransport(socketPath: string): Promise<Transport> {
  return new Promise((resolve, reject) => {
    // On Windows the bridge listens on a named pipe derived from this path,
    // not on the path itself.
    const socket = net.createConnection(transportEndpoint(socketPath));
    socket.setNoDelay(true);
    // A bare `connect ENOENT /run/user/1000/jcode-api.sock` names the syscall
    // and hides the actual cause: the bridge is not running. The first thing
    // anyone does with this SDK is connect, so this is the error most likely
    // to be someone's first impression of it. Say what to do about it.
    const onConnectError = (cause: NodeJS.ErrnoException) =>
      reject(connectError(socketPath, cause));
    socket.once("error", onConnectError);
    socket.once("connect", () => {
      socket.removeListener("error", onConnectError);
      // Keep a listener attached for the connection's lifetime: an unhandled
      // socket "error" (an EPIPE when the harness goes away mid-write, say)
      // is a fatal throw in Node, and callers should see a rejected request
      // instead of a dead process.
      socket.on("error", () => {});
      resolve({
        write: (data) => {
          if (socket.destroyed || socket.writableEnded) {
            throw new HarnessError("disconnected", "harness connection closed");
          }
          // A peer that vanishes between the destroyed check and the syscall
          // surfaces EPIPE, sometimes synchronously. Translate it into a
          // rejected request rather than an uncaught exception; the close
          // handler already fails everything else in flight.
          try {
            socket.write(data, () => {});
          } catch (cause) {
            throw new HarnessError("disconnected", `write failed: ${String(cause)}`);
          }
        },
        onData: (listener) => socket.on("data", listener),
        onClose: (listener) => {
          socket.on("close", () => listener());
          socket.on("error", (error) => listener(error));
        },
        close: () => socket.destroy(),
      });
    });
  });
}

/** Turn a dial failure into an error that names the likely cause and fix. */
function connectError(socketPath: string, cause: NodeJS.ErrnoException): HarnessError {
  const code = cause.code ?? "unknown";
  const hint =
    code === "ENOENT"
      ? `no harness API socket at ${socketPath}. Start the bridge with ` +
        "`jcode api-bridge`, or set JCODE_API_SOCKET to its path."
      : code === "ECONNREFUSED"
        ? `nothing is listening on ${socketPath}; a stale socket file is left over ` +
          "from a bridge that exited. Restart the bridge."
        : code === "EACCES"
          ? `permission denied on ${socketPath}: the socket belongs to another user.`
          : `could not connect to ${socketPath}: ${cause.message}`;
  const error = new HarnessError("connect_failed", hint);
  error.cause = cause;
  return error;
}

export interface ConnectOptions {
  /** Defaults to the resolved harness API socket path. */
  socketPath?: string;
  /** Client identity sent in the handshake, e.g. "my-app/1.0". */
  clientName?: string;
  /** Enable only when this client renders user_response tool calls inline. */
  supportsUserResponse?: boolean;
  /** Opt in only with a sandbox for untrusted inline_html documents. */
  supportsInlineHtml?: boolean;
  /** Supply a custom transport instead of dialing a Unix socket. */
  transport?: Transport;
  /** Milliseconds before a request without a reply rejects. 0 disables. */
  requestTimeoutMs?: number;
}

interface Pending {
  resolve: (frame: ServerFrame) => void;
  reject: (error: Error) => void;
  timer?: NodeJS.Timeout;
  onReply?: (frame: ServerFrame) => void;
}

interface Client extends EventEmitter {
  request(request: ApiRequest): Promise<ServerFrame>;
  submitToolResult(sessionId: string, callId: string, result: ToolResult): Promise<void>;
  close(): Promise<void>;
}

export class Connection {
  readonly #client: Client;
  private readonly decoder = new NdjsonDecoder();
  private readonly pending = new Map<number, Pending>();
  private nextId = 1;
  closed = false;
  closeError?: Error;
  private readonly configuringTools = new Set<string>();
  readonly toolCallbacks = new ToolCallbacks(
    (sessionId, callId, result) => this.#client.submitToolResult(sessionId, callId, result),
    (error) => this.emitSafe("error", error),
  );

  constructor(
    client: Client,
    private readonly transport: Transport,
    private readonly requestTimeoutMs: number,
    private readonly socketPath: string | undefined,
    private readonly clientName: string,
  ) {
    this.#client = client;
    transport.onData((chunk) => this.ingest(chunk));
    transport.onClose((error) => this.handleClose(error));
  }

  childOptions(): ConnectOptions {
    const { socketPath, clientName, requestTimeoutMs, closed, closeError } = this;
    if (!socketPath) {
      throw new HarnessError(
        "unsupported_transport",
        "globalEvents requires a native socket connection; custom transports cannot be cloned into per-session child connections",
      );
    }
    if (closed) {
      throw closeError ?? new HarnessError("disconnected", "harness connection closed");
    }
    return { socketPath, clientName: `${clientName}/global-events`, requestTimeoutMs };
  }

  private ingest(chunk: Buffer | string): void {
    let frames: unknown[];
    try {
      frames = this.decoder.push(chunk);
    } catch (error) {
      this.emitSafe("error", error);
      return;
    }
    for (const raw of frames) {
      const frame = raw as ServerFrame;
      if (frame.ev === "token_usage") normalizeTokenUsage(frame);
      if (frame.ev === "history") normalizeHistoryUsage(frame);
      const replyTo = frame.reply_to;
      // Odd ids belong to requests, even ids to notifications such as
      // send_message whose rejection must still reach the turn stream.
      if (typeof replyTo === "number" && replyTo % 2 === 1) {
        const waiter = this.pending.get(replyTo);
        if (!waiter) continue; // Expired request, never a stream event.
        this.pending.delete(replyTo);
        if (waiter.timer) clearTimeout(waiter.timer);
        if (frame.ev === "attached" || frame.ev === "session_forked") {
          // One attachment per connection. Old-session callbacks must not survive a switch.
          this.toolCallbacks.close();
        }
        waiter.onReply?.(frame);
        waiter.resolve(frame);
        continue;
      }
      if (frame.ev === "tool_call" && typeof frame.session_id === "string"
        && typeof frame.call_id === "string" && typeof frame.name === "string") {
        this.toolCallbacks.dispatch(frame.session_id, frame.call_id, frame.name, frame.input);
      } else if (frame.ev === "turn_done" && typeof frame.session_id === "string") {
        this.toolCallbacks.abort(frame.session_id);
      }
      this.#client.emit("event", frame);
      // Unknown kinds still land on `event` so a client can log them, but
      // per-kind listeners only ever see the tags they asked for.
      //
      // `error` is remapped: Node's EventEmitter treats a bare "error" event
      // with no listener as a fatal throw, so an unsolicited harness error
      // frame would crash the host process instead of being reported. Protocol
      // errors are delivered on "harness_error"; the plain "error" channel is
      // reserved for transport faults and is emitted defensively.
      this.emitSafe(frame.ev === "error" ? "harness_error" : frame.ev, frame);
    }
  }

  /** Emit without Node's fatal-throw behaviour for unlistened "error". */
  private emitSafe(event: string, payload: unknown): void {
    if (event === "error" && this.#client.listenerCount("error") === 0) return;
    this.#client.emit(event, payload);
  }

  private handleClose(error?: Error): void {
    if (this.closed) return;
    this.closed = true;
    this.toolCallbacks.close();
    this.closeError = error ?? new HarnessError("disconnected", "harness connection closed");
    for (const [, waiter] of this.pending) {
      if (waiter.timer) clearTimeout(waiter.timer);
      waiter.reject(this.closeError);
    }
    this.pending.clear();
    this.#client.emit("close", error);
  }

  requestFrame(request: ApiRequest, onReply?: (frame: ServerFrame) => void): Promise<ServerFrame> {
    if (this.closed) return Promise.reject(this.closeError ?? new Error("client closed"));
    const id = this.nextId++ * 2 - 1;
    return new Promise<ServerFrame>((resolve, reject) => {
      const entry: Pending = { resolve, reject, onReply };
      if (this.requestTimeoutMs > 0) {
        entry.timer = setTimeout(() => {
          this.pending.delete(id);
          reject(new HarnessError("timeout", `no reply to ${request.req} within ${this.requestTimeoutMs}ms`));
        }, this.requestTimeoutMs);
        entry.timer.unref?.();
      }
      this.pending.set(id, entry);
      try {
        this.transport.write(encodeFrame({ v: API_VERSION_MAJOR, id, ...request }));
      } catch (error) {
        this.pending.delete(id);
        if (entry.timer) clearTimeout(entry.timer);
        reject(error as Error);
      }
    });
  }

  /** Send a request, rejecting when the server replies with an error frame. */
  async requestOk(request: ApiRequest): Promise<ServerFrame> {
    const frame = await this.#client.request(request);
    if (frame.ev === "error") {
      throw new HarnessError(String(frame.code), String(frame.message));
    }
    return frame;
  }

  /**
   * Send a request and assert the reply's event kind, narrowing its type.
   *
   * Without this the typed accessors would need casts at every call
   * site, which is exactly where a wrong field name slips through.
   */
  async expectReply<K extends ApiEvent["ev"]>(
    request: ApiRequest,
    kind: K,
  ): Promise<Extract<ApiEvent, { ev: K }>> {
    const frame = await this.requestOk(request);
    if (frame.ev !== kind) {
      throw new HarnessError("unexpected_reply", `expected ${kind}, got ${frame.ev}`);
    }
    return frame as unknown as Extract<ApiEvent, { ev: K }>;
  }

  /** Write a request without expecting a request-level reply. */
  notify(request: ApiRequest): void {
    if (this.closed) throw this.closeError ?? new Error("client closed");
    const id = this.nextId++ * 2;
    this.transport.write(encodeFrame({ v: API_VERSION_MAJOR, id, ...request }));
  }

  async configureTools(sessionId: string, options: SessionToolsOptions): Promise<void> {
    if (this.configuringTools.has(sessionId)) {
      throw new HarnessError("busy", "A tool configuration request is already in flight for this session");
    }
    const prepared = prepareTools(options);
    this.configuringTools.add(sessionId);
    try {
      const frame = await this.requestFrame(
        { req: "configure_tools", session_id: sessionId, tools: prepared.wire },
        (reply) => {
          // Synchronous with ingest: a callback in the same network chunk sees the new table.
          // Until this ack, an existing turn must continue using the old table.
          if (reply.ev === "ok") this.toolCallbacks.sessions.set(sessionId, prepared.handlers);
        },
      );
      if (frame.ev === "error") throw new HarnessError(String(frame.code), String(frame.message));
      if (frame.ev !== "ok") throw new HarnessError("unexpected_reply", `expected ok, got ${frame.ev}`);
    } catch (error) {
      // An ambiguous outcome must not pair new remote definitions with old callbacks.
      if (error instanceof HarnessError && (error.code === "timeout" || error.code === "unexpected_reply")) {
        void this.#client.close();
      }
      throw error;
    } finally {
      this.configuringTools.delete(sessionId);
    }
  }

  close(): void {
    this.toolCallbacks.close();
    this.transport.close();
  }
}
