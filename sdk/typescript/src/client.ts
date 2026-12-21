// Purpose: Connect to a bridge, manage private instances and expose typed session, runtime, tool and turn operations.
// Invariants: Complete the version handshake before returning a client. Subscribe before sending a turn and shut down owned instances on connection failure or close.
// Outbound module/file tree:
// sdk/typescript/src/client.ts
// ├── external: node:events [runtime]
// ├── sdk/typescript/src/client-events.ts
// ├── sdk/typescript/src/connection.ts
// ├── sdk/typescript/src/errors.ts
// ├── sdk/typescript/src/launch.ts
// ├── sdk/typescript/src/protocol.ts
// ├── sdk/typescript/src/session-payloads.ts
// ├── sdk/typescript/src/sockets.ts
// ├── sdk/typescript/src/tools.ts
// └── sdk/typescript/src/turn.ts
// Inbound consuming file tree:
// sdk/typescript/src/client.ts
// ├── crates/jcode-sdk/src/sdk_tests/parity.rs
// ├── sdk/typescript/src/index.ts
// └── sdk/typescript/test/error-docs.test.ts
import { EventEmitter } from "node:events";
import { apiSocketPath } from "./sockets.js";
import { launchInstance, type LaunchOptions, type LaunchedInstance } from "./launch.js";
import { HarnessError } from "./errors.js";
import type { SessionToolsOptions, ToolResult } from "./tools.js";
import { Connection, unixSocketTransport, type ConnectOptions, type Transport } from "./connection.js";
import { globalEvents, sessionEvents, notifyMessage,
  type GlobalEventsOptions, type SendMessageOptions } from "./client-events.js";
import { collectTurn, structuredTurn, type RunOptions, type RunStructuredOptions,
  type StructuredTurnResult, type TurnResult } from "./turn.js";
import { runtimeInfo, backgroundResult, requireSessionTools, sessionRequest, fileStatus, type CreateSessionOptions,
  type FileContent, type FileStatus, type RuntimeInfo } from "./session-payloads.js";
import { API_VERSION_MAJOR } from "./protocol.js";
import type {
  AppletAction, ApiEvent, ApiRequest, HistoryMessage, MediaAttachment, PermissionDecision,
  RenderedImage, RewindCheckpoint, RewindMode, RewindResult, RuntimeCommand, ServerFrame,
  SessionInfo, SessionToolDefinition, TextMatch, TodoEffects, TodoSnapshot,
} from "./protocol.js";

export { HarnessError, unixSocketTransport };
export type { ConnectOptions, Transport, GlobalEventsOptions, CreateSessionOptions, FileContent, FileStatus,
  RuntimeInfo, RunOptions, RunStructuredOptions, SendMessageOptions, StructuredTurnResult, TurnResult };
export type { AssistantTextMessage } from "./turn.js";

/** Correlated replies resolve requests. Stream frames reach event and per-kind listeners. */
export class JcodeClient extends EventEmitter {
  private readonly connection: Connection;
  private instance?: LaunchedInstance;
  /** Server identity from the handshake, e.g. "jcode-harness-api-bridge/0.1.0". */
  server = "";
  /** Capability strings advertised by the server. */
  capabilities: string[] = [];

  /** Check negotiated support before depending on an optional feature. */
  supports(capability: string): boolean {
    return this.capabilities.includes(capability);
  }

  private constructor(transport: Transport, timeout: number, socketPath: string | undefined, name: string) {
    super();
    this.setMaxListeners(0);
    this.connection = new Connection(this, transport, timeout, socketPath, name);
  }

  /** State directory of the instance this client launched, if any. */
  get instanceHome(): string | undefined {
    return this.instance?.jcodeHome;
  }

  /** Start a private instance. Logins are inherited unless inheritLogins is false. */
  static async launch(options: LaunchOptions & ConnectOptions = {}): Promise<JcodeClient> {
    const instance = await launchInstance(options);
    try {
      const client = await JcodeClient.connect({ ...options, socketPath: instance.socketPath });
      client.instance = instance;
      return client;
    } catch (error) {
      await instance.shutdown();
      throw error;
    }
  }

  /** Connect to an existing bridge and share its live sessions. */
  static async connect(options: ConnectOptions = {}): Promise<JcodeClient> {
    const socketPath = options.transport ? undefined : (options.socketPath ?? apiSocketPath());
    const transport = options.transport ?? (await unixSocketTransport(socketPath!));
    const clientName = options.clientName ?? "jcode-sdk-ts";
    const client = new JcodeClient(transport, options.requestTimeoutMs ?? 30_000, socketPath, clientName);
    try {
      const frame = await client.request({
        req: "hello", min_version: API_VERSION_MAJOR, max_version: API_VERSION_MAJOR, client: clientName,
        supports_tool_output_delta: true, supports_user_response: options.supportsUserResponse ?? false,
        supports_inline_html: options.supportsInlineHtml ?? false,
      });
      if (frame.ev !== "hello_ok") throw new HarnessError("handshake_failed", `unexpected reply: ${frame.ev}`);
      client.server = String(frame.server ?? "");
      client.capabilities = (frame.capabilities as string[] | undefined) ?? [];
      return client;
    } catch (error) {
      try { if (!client.connection.closed) await client.close(); }
      catch { /* Preserve the handshake failure even when a custom transport fails to close. */ }
      throw error;
    }
  }

  /** Send a raw request and await its reply frame. */
  request(request: ApiRequest): Promise<ServerFrame> {
    return this.connection.requestFrame(request);
  }

  async listSessions(options: { includeArchived?: boolean; limit?: number } = {}): Promise<SessionInfo[]> {
    const frame = await this.connection.expectReply(
      { req: "list_sessions", include_archived: options.includeArchived, limit: options.limit }, "sessions");
    return frame.sessions ?? [];
  }

  async listSessionsLimited(limit: number): Promise<SessionInfo[]> {
    return this.listSessions({ limit });
  }

  /** Reversibly hide a session from the default list. No transcript is deleted. */
  async archiveSession(sessionId: string): Promise<void> {
    await this.connection.requestOk({ req: "archive_session", session_id: sessionId });
  }

  async restoreSession(sessionId: string): Promise<void> {
    await this.connection.requestOk({ req: "restore_session", session_id: sessionId });
  }

  /** Auto-archive inactive sessions after this many days; omit to disable. */
  async setRetentionPolicy(archiveAfterDays?: number): Promise<void> {
    await this.connection.requestOk({ req: "set_retention_policy", archive_after_days: archiveAfterDays });
  }

  async createSession(options?: string | CreateSessionOptions): Promise<SessionInfo> {
    const { request, tools } = sessionRequest(options, this);
    const frame = await this.connection.expectReply(request, "attached");
    if (tools) await this.configureTools(frame.session.session_id, tools);
    return frame.session;
  }

  /** Replace the session tool policy while idle. Await before sending another message. */
  async configureTools(sessionId: string, options: SessionToolsOptions): Promise<void> {
    requireSessionTools(this);
    await this.connection.configureTools(sessionId, options);
  }

  /** Inspect the effective model-visible tool definitions. */
  async listTools(sessionId: string): Promise<SessionToolDefinition[]> {
    requireSessionTools(this);
    return (await this.connection.expectReply({ req: "list_tools", session_id: sessionId }, "tools")).tools;
  }

  /** Low-level response API for applications handling tool_call events themselves. */
  async submitToolResult(sessionId: string, callId: string, result: string | ToolResult): Promise<void> {
    const value = typeof result === "string" ? { output: result } : result;
    await this.connection.expectReply({ req: "tool_result", session_id: sessionId, call_id: callId,
      output: value.output, error: value.error }, "ok");
  }

  async attachSession(sessionId: string): Promise<SessionInfo> {
    const frame = await this.connection.expectReply({ req: "attach_session", session_id: sessionId }, "attached");
    return frame.session;
  }

  /** Clone a session's complete persisted context into a new idle session. */
  async forkSession(sessionId: string): Promise<SessionInfo> {
    const frame = await this.connection.expectReply({ req: "fork_session", session_id: sessionId }, "session_forked");
    return frame.session;
  }

  async detachSession(sessionId: string): Promise<void> {
    await this.connection.requestOk({ req: "detach_session", session_id: sessionId });
    this.connection.toolCallbacks.abort(sessionId);
    this.connection.toolCallbacks.sessions.delete(sessionId);
  }

  /** Wait for message_accepted by default. noReply stores context without starting a turn. */
  async sendMessage(sessionId: string, content: string, options?: SendMessageOptions): Promise<void>;
  async sendMessage(sessionId: string, content: string, images?: MediaAttachment[],
    options?: Omit<SendMessageOptions, "images">): Promise<void>;
  async sendMessage(sessionId: string, content: string,
    imagesOrOptions: MediaAttachment[] | SendMessageOptions = [],
    legacyOptions: Omit<SendMessageOptions, "images"> = {},
  ): Promise<void> {
    const options: SendMessageOptions = Array.isArray(imagesOrOptions)
      ? { ...legacyOptions, images: imagesOrOptions }
      : imagesOrOptions;
    const images = options.images ?? [];
    if (options.noReply) {
      await this.connection.requestOk({ req: "send_message", session_id: sessionId, content, images, no_reply: true });
      return;
    }
    await notifyMessage(this, sessionId, content, images, options);
  }

  /** Submit a hidden recovery continuation without awaiting message acceptance. */
  async sendSystemReminder(sessionId: string, reminder: string): Promise<void> {
    this.notify({ req: "send_message", session_id: sessionId, content: "", system_reminder: reminder });
  }

  /** Attach a hidden reminder for this turn only. */
  async sendMessageWithReminder(sessionId: string, content: string, images: MediaAttachment[] = [],
    systemReminder?: string, options: Pick<SendMessageOptions, "waitForAccept" | "acceptTimeoutMs"> = {},
  ): Promise<void> {
    await notifyMessage(this, sessionId, content, images, options, systemReminder?.trim());
  }

  /** Write a request without expecting a request-level reply. */
  notify(request: ApiRequest): void {
    this.connection.notify(request);
  }

  async cancel(sessionId: string): Promise<void> {
    await this.connection.requestOk({ req: "cancel", session_id: sessionId });
    this.connection.toolCallbacks.abort(sessionId);
  }

  async softInterrupt(sessionId: string, content: string, urgent = false): Promise<void> {
    await this.softInterruptWithImages(sessionId, content, [], urgent);
  }

  /** Inject images or videos at the next safe point without cancelling the turn. */
  async softInterruptWithImages(sessionId: string, content: string, images: MediaAttachment[], urgent = false): Promise<void> {
    await this.softInterruptWithId(sessionId, content, { images, urgent });
  }

  /** Older bridges without soft_interrupt_ids accept the message but drop the id. */
  async softInterruptWithId(sessionId: string, content: string,
    options: { clientId?: string; images?: MediaAttachment[]; urgent?: boolean } = {},
  ): Promise<void> {
    const images = options.images ?? [];
    await this.connection.requestOk({
      req: "soft_interrupt", session_id: sessionId, content, images: images.length > 0 ? images : undefined,
      urgent: options.urgent ?? false, client_id: options.clientId,
    });
  }

  async getHistory(sessionId: string): Promise<HistoryMessage[]> {
    return (await this.getHistoryWithImages(sessionId)).messages;
  }

  async getHistoryWithImages(sessionId: string): Promise<{ messages: HistoryMessage[]; images: RenderedImage[] }> {
    const frame = await this.connection.expectReply({ req: "get_history", session_id: sessionId }, "history");
    return { messages: frame.messages ?? [], images: frame.images ?? [] };
  }

  async peekSession(sessionId: string, limit?: number): Promise<HistoryMessage[]> {
    const frame = await this.connection.expectReply({ req: "peek_session", session_id: sessionId, limit }, "history");
    return frame.messages ?? [];
  }

  async clear(sessionId: string): Promise<void> {
    await this.connection.requestOk({ req: "clear", session_id: sessionId });
  }

  async rewind(sessionId: string, messageIndex: number): Promise<void> {
    await this.connection.requestOk({ req: "rewind", session_id: sessionId, message_index: messageIndex });
  }

  async listRewindCheckpoints(sessionId: string): Promise<RewindCheckpoint[]> {
    const frame = await this.connection.expectReply(
      { req: "list_rewind_checkpoints", session_id: sessionId }, "rewind_checkpoints");
    return frame.checkpoints;
  }

  /** Conversation History is streamed before this completion reply. */
  async rewindCheckpoint(sessionId: string, checkpointId: string, mode: RewindMode): Promise<RewindResult> {
    const frame = await this.connection.expectReply(
      { req: "rewind_checkpoint", session_id: sessionId, checkpoint_id: checkpointId, mode }, "rewind_complete");
    return frame.result;
  }

  async respondToPermission(sessionId: string, requestId: string, decision: PermissionDecision): Promise<void> {
    await this.connection.requestOk({ req: "permission_response", session_id: sessionId, request_id: requestId, decision });
  }

  /** Return the attached session's model catalog and the serving model. */
  async listModels(sessionId: string): Promise<{ models: string[]; current?: string }> {
    const frame = await this.connection.expectReply({ req: "list_models", session_id: sessionId }, "models");
    return { models: frame.models ?? [], current: frame.current };
  }

  async runtimeCommand(sessionId: string, command: RuntimeCommand, args: string[] = []): Promise<{
    session_id: string; command: RuntimeCommand; data: unknown; message: string;
  }> {
    // Let the bridge recheck stale capabilities without resubmitting the command.
    const frame = await this.connection.expectReply(
      { req: "runtime_command", session_id: sessionId, command, args }, "runtime_command_result",
    );
    return { session_id: frame.session_id, command: frame.command, data: frame.data, message: frame.message };
  }

  async transferSession(sessionId: string): Promise<SessionInfo> {
    const frame = await this.connection.expectReply({ req: "transfer_session", session_id: sessionId }, "session_forked");
    return frame.session;
  }

  async getRuntimeInfo(sessionId: string): Promise<RuntimeInfo> {
    await this.ping();
    const frame = await this.connection.expectReply({ req: "get_runtime_info", session_id: sessionId }, "runtime_info");
    return runtimeInfo(this.server, this.capabilities, frame);
  }

  /** Persist an API key in jcode's owner-only provider store and hot-reload it. */
  async setApiKey(provider: string, apiKey: string): Promise<void> {
    await this.connection.expectReply({ req: "set_api_key", provider, api_key: apiKey }, "credential_updated");
  }

  async clearApiKey(provider: string): Promise<void> {
    await this.connection.expectReply({ req: "clear_api_key", provider }, "credential_updated");
  }

  /** Reload credentials saved by an out-of-band OAuth login. No secrets or chat messages. */
  async notifyAuthChanged(provider: string): Promise<void> {
    await this.connection.expectReply({ req: "notify_auth_changed", provider }, "ok");
  }

  /** Refresh quota after redeeming a banked usage reset. */
  async invalidateUsage(provider: string, accountLabel?: string): Promise<void> {
    const account = accountLabel === undefined ? {} : { account_label: accountLabel };
    await this.connection.expectReply({ req: "invalidate_usage", provider, ...account }, "ok");
  }

  async readFile(sessionId: string, path: string, maxBytes?: number): Promise<FileContent> {
    const frame = await this.connection.expectReply(
      { req: "read_file", session_id: sessionId, path, max_bytes: maxBytes }, "file_content");
    return { path: frame.path, content: frame.content, size: frame.size, truncated: frame.truncated };
  }

  async findFiles(sessionId: string, query: string, limit?: number): Promise<string[]> {
    const frame = await this.connection.expectReply({ req: "find_files", session_id: sessionId, query, limit }, "files");
    return frame.paths;
  }

  async searchText(sessionId: string, query: string, options: { path?: string; limit?: number } = {}): Promise<TextMatch[]> {
    const frame = await this.connection.expectReply(
      { req: "search_text", session_id: sessionId, query, ...options }, "text_matches");
    return frame.matches;
  }

  /** Read persisted todo state. Requires todo_state. */
  async todoState(sessionId: string): Promise<TodoSnapshot> {
    const frame = await this.connection.expectReply({ req: "get_todo_state", session_id: sessionId }, "todo_state");
    return frame.state;
  }

  /** Apply a follow-up decision's persistent effects. */
  async ackTodoFollowUp(sessionId: string, effects: TodoEffects): Promise<void> {
    if (!effects.clear_gate_observations && !effects.mark_long_session_review_delivered) {
      return;
    }
    await this.connection.expectReply({ req: "ack_todo_follow_up", session_id: sessionId, effects }, "ok");
  }

  async fileStatus(sessionId: string, path: string): Promise<FileStatus> {
    const frame = await this.connection.expectReply({ req: "file_status", session_id: sessionId, path }, "file_status");
    return fileStatus(frame);
  }

  /** Reject unknown models and provider refusals with invalid_request. */
  async setModel(sessionId: string, model: string): Promise<void> {
    await this.connection.requestOk({ req: "set_model", session_id: sessionId, model });
  }

  /** Override a session context budget. Null or zero restores its default. */
  async setContextCap(sessionId: string, maxContextTokens: number | null): Promise<number> {
    if (maxContextTokens !== null && (!Number.isSafeInteger(maxContextTokens) || maxContextTokens < 0)) {
      throw new RangeError("maxContextTokens must be a non-negative safe integer or null");
    }
    const frame = await this.connection.expectReply(
      { req: "set_context_cap", session_id: sessionId, max_context_tokens: maxContextTokens }, "context_cap_changed");
    return frame.effective_budget;
  }

  /** The provider decides which effort names are valid. */
  async setReasoningEffort(sessionId: string, effort: string): Promise<void> {
    await this.connection.requestOk({ req: "set_reasoning_effort", session_id: sessionId, effort });
  }

  /** Schedule compaction at the next safe point. Read history later for the result. */
  async compact(sessionId: string): Promise<string> {
    const frame = await this.connection.expectReply({ req: "compact", session_id: sessionId }, "compacted");
    return frame.message;
  }

  /** Set a session's title. Omit `title` to restore the generated one. */
  async renameSession(sessionId: string, title?: string): Promise<void> {
    await this.connection.requestOk({ req: "rename_session", session_id: sessionId, title });
  }

  /** Replace the session's process-local environment overlay. Empty clears it. */
  async setSessionEnv(sessionId: string, env: Record<string, string>): Promise<void> {
    await this.connection.requestOk({ req: "set_session_env", session_id: sessionId, env });
  }

  /** Bookmark or unbookmark a session. A label also becomes its title. */
  async setSessionSaved(sessionId: string, saved: boolean, label?: string): Promise<void> {
    await this.connection.requestOk({ req: "set_session_saved", session_id: sessionId, saved, label });
  }

  /** Report a user action in an agent applet instance. */
  async appletAction(sessionId: string, instance: string, action: AppletAction,
    state: Record<string, unknown> = {}, sourceKey?: string): Promise<void> {
    await this.connection.requestOk({
      req: "applet_action", session_id: sessionId, instance, action, state, source_key: sourceKey,
    });
  }

  /** Close an agent applet instance. The agent is not woken. */
  async closeApplet(sessionId: string, instance: string): Promise<void> {
    await this.connection.requestOk({ req: "close_applet", session_id: sessionId, instance });
  }

  /** Restore the history the last `rewind` removed. */
  async rewindUndo(sessionId: string): Promise<void> {
    await this.connection.requestOk({ req: "rewind_undo", session_id: sessionId });
  }

  /** Drop soft interrupts that are queued but not yet delivered. */
  async cancelSoftInterrupts(sessionId: string): Promise<void> {
    await this.connection.requestOk({ req: "cancel_soft_interrupts", session_id: sessionId });
  }

  /** Cancel by client id atomically against delivery. Requires soft_interrupt_ids. */
  async cancelSoftInterruptsById(sessionId: string, clientIds: string[]): Promise<{
    cancelled: string[]; notQueued: string[];
  }> {
    const frame = await this.connection.expectReply(
      { req: "cancel_soft_interrupts", session_id: sessionId, client_ids: clientIds }, "soft_interrupts_cancelled");
    return { cancelled: frame.cancelled ?? [], notQueued: frame.not_queued ?? [] };
  }

  /** Return true if the interrupt was removed before delivery. */
  async cancelSoftInterrupt(sessionId: string, clientId: string): Promise<boolean> {
    const { cancelled } = await this.cancelSoftInterruptsById(sessionId, [clientId]);
    return cancelled.includes(clientId);
  }

  /** Move the running tool call to the background (the TUI's Alt+B). */
  async backgroundTool(sessionId: string): Promise<void> {
    await this.backgroundToolResult(sessionId);
  }

  /** Legacy bridges only reply ok, reported as moved: false. */
  async backgroundToolResult(sessionId: string): Promise<{
    moved: boolean; toolCallId?: string; toolName?: string;
  }> {
    const frame = await this.connection.requestOk({ req: "background_tool", session_id: sessionId });
    return backgroundResult(frame);
  }

  async ping(): Promise<void> {
    await this.connection.requestOk({ req: "ping" });
  }

  /** Buffer events between reads. Unknown protocol v1 tags can still arrive at runtime. */
  events(sessionId?: string): AsyncIterableIterator<ApiEvent> {
    return sessionEvents(this, this.connection.closed, sessionId);
  }

  /**
   * Discover sessions and attach one child socket per session. Custom transports cannot be cloned.
   * Events stay ordered within a session. Events before attachment or during reconnects are lost.
   * Returning, aborting the signal or closing this client closes all child connections.
   */
  globalEvents(options: GlobalEventsOptions = {}): AsyncIterableIterator<ApiEvent> {
    const childOptions = this.connection.childOptions();
    return globalEvents(this, () => this.listSessions({ includeArchived: true }),
      () => JcodeClient.connect(childOptions), options);
  }

  /** Collect one turn. text includes narration and finalText holds the last framed reply. */
  async run(sessionId: string, content: string, options: RunOptions = {}): Promise<TurnResult> {
    const stream = this.events(sessionId);
    try {
      await this.sendMessage(sessionId, content, { images: options.images, waitForAccept: false });
    } catch (error) {
      await stream.return?.();
      throw error;
    }
    return collectTurn(stream, options,
      (id) => this.respondToPermission(sessionId, id, "allow"), () => this.connection.closeError);
  }

  /** Validate the final answer against a JSON schema with bounded corrective prompts. */
  async runStructured<T = unknown>(
    sessionId: string, content: string, options: RunStructuredOptions<T>,
  ): Promise<StructuredTurnResult<T>> {
    return structuredTurn(content, options, (prompt, opts) => this.run(sessionId, prompt, opts));
  }

  /** Disconnect and await shutdown of any private instance launched by this client. */
  close(): Promise<void> {
    this.connection.close();
    const instance = this.instance;
    this.instance = undefined;
    return instance ? instance.shutdown() : Promise.resolve();
  }
}
