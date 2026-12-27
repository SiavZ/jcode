# jcode ACP extension (`_jcode/*`)

Status: version 1. Implemented in `src/cli/acp/jcode_ext.rs`.

Standard ACP has no way to steer a running turn, show subagents, track
background tasks or report account usage. `jcode acp` adds these as vendor
extensions, the same way Grok uses `_x.ai/*` and Kiro uses `_kiro/*`. Clients
that do not opt in see nothing new.

The extension has five parts, plus one marker:

| Extension          | Client → agent request | Agent → client notification |
|--------------------|------------------------|-----------------------------|
| `steer`            | `_jcode/steer`         | `_jcode/steer_update`       |
| `subagents`        | none                   | `_jcode/subagent`           |
| `background_tasks` | none                   | `_jcode/background_task`    |
| `usage`            | `_jcode/account_usage` | `_jcode/account_usage`      |
| `turns`            | none                   | `_jcode/turn`               |

`uncached_prompt_usage` is a marker with no messages: when listed,
`PromptResponse.usage.inputTokens` leaves out cached tokens on every provider,
including OpenAI-family ones whose raw input already counts them. Builds that do
not list it pass OpenAI-family input through with the cache included.

A usage or rate-limit failure of a prompt also carries structured `data` on its
JSON-RPC error (see "Rate-limit errors"). That needs no opt-in.

## Negotiation

### Agent announcement

`initialize` always returns the extension list under
`agentCapabilities._meta.jcode`:

```json
{
  "protocolVersion": 1,
  "agentInfo": { "name": "jcode", "title": "Jcode", "version": "0.x.y" },
  "agentCapabilities": {
    "loadSession": true,
    "_meta": {
      "jcode": {
        "profile": "standard",
        "extensionVersion": 1,
        "extensions": ["steer", "subagents", "background_tasks", "usage", "turns", "uncached_prompt_usage"]
      }
    }
  }
}
```

With `acp.profile = "extended"` or `"full"` the list also contains
`raw_server_event`, the older debugging stream of raw daemon events.

### Client opt-in

The client lists the extensions it handles in `initialize`:

```json
{
  "jsonrpc": "2.0", "id": 0, "method": "initialize",
  "params": {
    "protocolVersion": 1,
    "clientCapabilities": {
      "_meta": { "jcode": { "extensions": ["steer", "subagents", "background_tasks", "usage", "turns"] } }
    }
  }
}
```

jcode sends a `_jcode/*` notification only when its extension is in that list.
The requests (`_jcode/steer`, `_jcode/account_usage`) work without opt-in,
because sending one is already an opt-in. Unknown names are ignored. Only the
first `initialize` of a process counts.

In T3: identify jcode by `initializeResult.agentInfo.name === "jcode"` in
`packages/provider-acp-registry/src/server/adapter.ts`. Send the list through
the flavor's `clientCapabilitiesMeta`. Check
`agentCapabilities._meta.jcode.extensions` before enabling each feature, so an
older jcode keeps the plain ACP behaviour.

## Common fields

- `sessionId`: the ACP session the notification belongs to. This is always the
  parent session the client created or loaded.
- Times are RFC 3339 UTC strings.
- Fields shown as optional may be missing or `null`.

## 1. Steering (`steer`)

Steering adds a user message to a turn that is already running. jcode queues it
and the model sees it at the next safe point:

- after the current model response, or
- after a tool finishes, or
- after all tools of a step finish.

The running tool is not interrupted.

### `_jcode/steer` (request, client → agent)

Params:

| Field       | Type             | Notes |
|-------------|------------------|-------|
| `sessionId` | string           | Required. |
| `prompt`    | `ContentBlock[]` | Required. Same blocks as `session/prompt`: text, images, resource links and embedded resources. |
| `clientId`  | string           | Optional. Echoed in `_jcode/steer_update`. jcode makes one when missing. |
| `urgent`    | boolean          | Optional, default false. When true, jcode may skip the remaining tools of the current step to deliver it sooner. |

Result:

```json
{ "queued": true, "clientId": "steer-abc" }
```

Errors:

| Code     | When | `error.data` |
|----------|------|--------------|
| `-32602` | Missing `sessionId` or `prompt`, or an unknown session. | none |
| `-32000` | No `session/prompt` is running on this session, it is being cancelled, or the running turn is another client's. Also when the prompt waits behind a turn jcode started itself and jcode does not ask this client for that turn's approvals (it asks a client that opted in to `background_tasks`, or that runs jcode in a T3 thread). Otherwise the steer joins that turn. | `{"jcode":{"kind":"no_active_turn"}}` |

On `no_active_turn` the client should send the message as a normal
`session/prompt`.

### `_jcode/steer_update` (notification, agent → client)

```json
{
  "sessionId": "session_x",
  "clientId": "steer-abc",
  "status": "injected",
  "point": "C",
  "content": "use the smaller fixture instead"
}
```

| `status`        | Meaning |
|-----------------|---------|
| `injected`      | The model now sees the message. `point` says where: `A` after the response stream, `B` the response had no tools, `C` between tools (on the Claude Code runtime, inside its running turn), `D` after all tools, `turn_start` it started a turn. |
| `followup_turn` | The turn ended before a safe point. jcode sent the message as a follow-up turn inside the same `session/prompt`. Several such steers run together as one turn, in order. If jcode is busy with a turn it started itself, the follow-up waits for that turn; a `session/cancel` during that wait drops it. The prompt's response comes after the follow-up turn ends. |
| `cancelled`     | `session/cancel`, or a failed turn, ended the prompt before delivery. The model did not see it, with one exception: on the Claude Code runtime, a stop that lands at the moment the CLI starts the steer can report `cancelled` for a message the model already read. |

Every accepted steer gets exactly one `_jcode/steer_update`, and it is sent
before the `session/prompt` response.

The `session/prompt` that was running does not resolve until all its steers
are delivered. Follow-up turns stream into it as usual.

A server reload keeps the undelivered steers that the server saved before it
restarted. They get their update once the prompt continues, or ends, on the new
server. A steer the new server does not know, as after a crash, is reported
`cancelled`.

### How T3 should use it

- Implement the flavor's `steering.send` with `_jcode/steer`. Return `clientId`
  as the steer id.
- Treat `injected` and `followup_turn` as the injection (`injectedSteerId`), and
  emit `steer.updated` with status `completed`. Map `cancelled` to `cancelled`,
  and put the text back in the composer.
- Render the steer as a user message at the point where it was injected, not
  where it was typed.
- Injection waits for a safe point. A long tool call can delay it well past
  T3's 2-second wait. After that wait, show the steer as pending rather than
  failed, until the update arrives.
- Capabilities: `supportsActiveSteering: true`,
  `activeSteeringAcceptsAttachments: true`,
  `activeSteeringInterruptsTools: false`.
- On `no_active_turn`, fall back to a new prompt or to T3's queue.

Backends: native providers get the steer at the next safe point, as above.
On the Claude Code runtime, Claude Code runs its own tool loop inside one jcode
step, so jcode hands the steer to the running `claude` process:

- The model reads it when the running tool returns. jcode then reports
  `injected` with point `C`, after that tool's result and before the reply to
  the steer. A steer does not stop the running tool.
- With no tool left to run, Claude Code starts the steer as soon as its reply
  ends. That is still `injected` with point `C`, inside the same
  `session/prompt`. If the reply ended in an error, that error is only logged,
  and the steer's own result decides how the prompt ends.
- `session/cancel` withdraws a steer Claude Code has not started. If Claude
  Code does not confirm that, jcode restarts it, so the steer cannot run later.
- An older `claude` that does not report when it starts a message
  (`command_lifecycle`) gets the steer when its turn ends, at point `D`. So does
  a steer that Claude Code refuses or does not start.
- `urgent` has no effect there.

## 2. Subagents (`subagents`)

### `_jcode/subagent` (notification, agent → client)

One notification per change, with upsert semantics. Key it by `subagentId`,
create the child thread on first sight, and update it after that.

```json
{
  "sessionId": "session_parent",
  "subagentId": "session_fox_123",
  "source": "swarm",
  "childSessionId": "session_fox_123",
  "title": "Fix parser tests",
  "name": "fox",
  "status": "running",
  "rawStatus": "running",
  "progress": "running cargo test",
  "role": "agent",
  "model": "claude-opus-4-1",
  "provider": "claude-code",
  "todoProgress": { "completed": 2, "total": 5 }
}
```

| Field             | Type   | Notes |
|-------------------|--------|-------|
| `subagentId`      | string | Stable id. Use it as `nativeTaskId`. |
| `source`          | string | `swarm`: a jcode swarm worker. `tool`: a subagent tool call (Claude Code's `Task` or `Agent`, or jcode's `subagent`). |
| `status`          | string | `running`, `idle`, `completed`, `failed` or `cancelled`. These are the same values as `AcpAdapterV2SubagentUpdate.status`. |
| `rawStatus`       | string | `swarm` only. The daemon's own word, such as `ready`, `queued`, `crashed` or `rate_limited`. |
| `title`           | string | The task label, the friendly name, the tool's `description`, or `"Subagent"`. |
| `name`            | string | `swarm` only. Friendly name, such as `fox`. |
| `prompt`          | string | `tool` only, on the first update. The prompt given to the subagent. |
| `agentType`       | string | `tool` only. The `subagent_type` input. |
| `progress`        | string | `swarm`, while running or idle. Current detail line. |
| `result`          | string | Terminal states. `tool`: the subagent's own report. For Claude Code's `Agent`/`Task`, jcode removes the wrapping Claude Code adds for the parent model (tools-used note, `[Subagent hand-back]` frame and indent, `agentId` and `<usage>` trailers), as T3's Claude adapter does. `swarm`: the member's final detail line. |
| `error`           | string | `tool`, when the call failed. |
| `model`, `provider` | string | When known. |
| `role`            | string | `swarm` only: `agent` or `coordinator`. |
| `todoProgress`    | object | `swarm` only: `{completed, total}` of the worker's todo list. |
| `childSessionId`  | string | `swarm` only. A real jcode session id. |
| `parentToolCallId`| string | `tool` only. The ACP `toolCallId` of the call that runs the subagent. |
| `toolName`        | string | `tool` only. |

When it is sent:

- **`swarm`:** jcode workers this session spawned, that is swarm members whose
  report-back session is this session. jcode sends an update when a member
  appears and whenever its status, detail, model or todo progress changes.
  The daemon's 5-second status refresh is not forwarded unless something
  changed. A stopped worker leaves the swarm without a last status; jcode
  then sends one final update with `rawStatus: "removed"`, status `completed`
  if the worker was idle (otherwise `cancelled`), and its last detail as
  `result`.
- **`tool`:** `running` when the tool call starts executing (its input is
  complete), then `completed` or `failed` when it ends. A Claude Code `Agent`
  launched in the background ends its tool call with only a launch
  acknowledgement; it stays `running` until its background task (section 3,
  kind `subagent`, `taskId` = Claude Code's agentId) finishes, and then
  `result` is that task's output preview.

Status mapping for `swarm`:

| Daemon status | `status` |
|---------------|----------|
| `completed`, `done` | `completed` |
| `failed`, `crashed` | `failed` |
| `stopped`, `cancelled`, `closed`, `disconnected` | `cancelled` |
| `ready`, `idle` | `idle` (the worker finished its turn and waits for instructions) |
| anything else | `running` |

### How T3 should render it

- Implement `extractSubagentUpdate`, or call `emitSubagent` from a
  `registerExtensions` handler, with `nativeTaskId = subagentId`, `prompt`
  (empty string when missing), `title`, `model`, `status`, `childSessionId`
  and `result`.
- For `source: "tool"`, set `suppressNormalTool` and link the subagent to the
  tool row through `parentToolCallId`. This is the same pattern as Claude Code
  subagents.
- Child timeline. For `swarm` workers, the child's own messages and tool calls
  are not streamed on this connection; jcode subscribes only to the parent
  session. To show the transcript, use the transcript backfill below.
- Capabilities: `supportsSubagents: true`, `exposesSubagentThreadIds: true`
  (swarm only), `emitsSubagentLifecycle: true`.

### Transcript backfill for `swarm` workers

`session/load {sessionId: childSessionId, cwd, mcpServers: []}` on a
`childSessionId` this connection reported (as `_jcode/subagent` with
`source: "swarm"`, under a session that is still loaded) replays the worker's
transcript. jcode does not attach to the worker:

- It reads the worker's own context through the daemon
  (`comm_read_context`, a read-only request, sent as the worker since its
  spawner is not necessarily a swarm coordinator). While the worker is still
  finishing a turn the daemon reports it busy and jcode retries, for up to 30
  seconds, so a load sent right after the worker turns `idle` returns the
  whole turn. If the daemon no longer hosts the worker, jcode reads its stored
  session instead (`jcode acp` and the daemon share a jcode home on one host).
- The transcript goes out as `session/update` frames under `childSessionId`,
  before the response: `user_message_chunk` and `agent_message_chunk` per
  message, each with a stable `messageId` (`<childSessionId>:history:<n>`),
  and each tool as `tool_call` (pending), `tool_call_update` (input) and
  `tool_call_update` (completed, with its output, plus `locations` and
  `diff` content for file tools). Other notes in the transcript, such as the
  worker's task instruction or a todo reminder, come as
  `agent_message_chunk`.
- The response is `{"_meta": {"jcode": {"readOnly": true}}}`, with no
  `configOptions`, `models` or `modes`. `session/resume` of a worker gives the
  same response without replaying.
- The worker is not touched: no tool-approval route, environment, questions,
  idle reader or cancel reach it from this connection, and it keeps running
  and taking instructions from its coordinator (the parent session's model,
  through jcode's `swarm` tool). Requests for `childSessionId` itself, such as
  `session/prompt` or `session/set_mode`, fail with "Unknown ACP session id".
  To instruct a worker, prompt the parent.
- Each call replays the full transcript again. Call it when the worker turns
  `idle` or terminal, and replace the child's earlier backfill rather than
  appending to it.
- An error means no transcript (unknown session or unreadable store). For a
  `childSessionId` jcode has not reported on this connection, `session/load`
  is the normal attach, which is not meant for workers.

Backend notes:

- **jcode native providers:** subagents are swarm workers, reported as
  `swarm`.
- **Claude Code runtime:** Claude Code's own `Task` and `Agent` calls are
  reported as `tool`, with prompt, title, status and the final result. Claude
  Code does not expose the subagent's inner turns to jcode, which only sees
  status lines such as "Subagent: Grep". So these child threads show the
  prompt and the result, but no inner tool calls. Background Claude Code
  subagents also appear as background tasks of kind `subagent` (section 3).
- swarm workers started from a Claude Code session are jcode sessions and are
  reported as `swarm`, as on native providers.

## 3. Background tasks (`background_tasks`)

### `_jcode/background_task` (notification, agent → client)

Upsert by `taskId`.

```json
{
  "sessionId": "session_x",
  "taskId": "bg_7",
  "status": "completed",
  "kind": "command",
  "label": "cargo test",
  "toolName": "bash",
  "durationSecs": 41.2,
  "exitCode": 0,
  "failureSummary": null,
  "outputPreview": "test result: ok. 212 passed"
}
```

| Field            | Type   | Notes |
|------------------|--------|-------|
| `taskId`         | string | Stable id. The agent can read the full output with `bg action="output" task_id=...`. |
| `status`         | string | `running`, `completed` or `failed`. A task superseded by a newer one is `completed`. |
| `kind`           | string | `command` (shell), `monitor`, `subagent` or `background_task` (anything else). These are T3's roster kinds. |
| `label`          | string | Display name. |
| `toolName`       | string | Progress and completion updates only. The tool that started it, such as `bash`. Claude Code tasks use `shell`, `subagent`, `monitor` or `workflow`. |
| `progress`       | object | Progress updates only: `{percent: number \| null, summary: string}`. |
| `durationSecs`   | number | Completion only. |
| `exitCode`       | number | Completion only, when the task had one. |
| `failureSummary` | string | Failed completion only: the first error line jcode found. |
| `outputPreview`  | string | Completion only: the tail of the output. |

When it is sent:

1. `running` with `kind` and `label` when the task starts.
2. `running` with `progress` each time the task reports progress.
3. `completed` or `failed` when it ends.

Delivery: these notifications come from the daemon's session notifications.
During a `session/prompt` they are always forwarded. Between prompts the ACP
process keeps reading the session stream (`spawn_idle_events` in
`src/cli/acp/daemon_events.rs`) and forwards them as they happen. A client
that shows `session/update`s only inside a prompt, as T3 Code does, keeps
them in the thread history only; see "Turns jcode starts on its own".

### How T3 should render it

- Call `applyBackgroundTaskMutation({sessionId, taskId, status, output})` with
  `output = outputPreview` on completion, and
  `report = {kind, label, exitCode}`.
- Keep the row on the roster while `running`, with the progress summary as its
  detail. Show a completion notification item on `completed` or `failed`.
- `deferFinalizeForBackgroundWork`: jcode wakes itself when a task it started
  finishes (unless the task was started with `wake: false`). The result then
  arrives as a new turn on its own, not inside the prompt that started it.

Backends: jcode native background tasks (`bash` with `run_in_background`, the
`bg` tool, self-dev builds) and Claude Code runtime tasks (background shells,
subagents, monitors and workflows) use the same notification. For Claude Code
tasks there is no progress or exit code: only start and finish, with Claude
Code's own summary as the preview.

### Turns jcode starts on its own

When a background task finishes, a peer or worker reports, or a schedule
fires, the daemon may start a turn with no `session/prompt` open. It sends
`turn_started` first (the ACP subscription takes turn identity for this) and
ends the turn with `done` or `error` whose `id` is 0.

Standard ACP has no way to open a prompt from the agent side. When T3 Code
hosts the process (`T3CODE_THREAD_ID` is set, and so is T3's MCP call command
or a `t3` CLI is on `PATH`), `src/cli/acp/wake_relay.rs` relays the turn:

1. The between-turn reader holds the turn's events instead of forwarding them.
2. It posts a short message ending in a marker `[jcode-wake:<id>]` to the
   thread with T3's MCP tool `t3_thread_send` (`mode: "queue"`), through
   `$T3_ACP_MCP_NODE [$T3_ACP_MCP_ENTRYPOINT] acp-mcp-call` (on Windows
   `$T3_ACP_MCP_CALL` with the arguments on stdin). If that fails, for example
   because T3 revoked the token, it runs `t3 thread send <thread> <message>`.
3. T3 sends the message back as a `session/prompt`. A prompt whose text
   contains the pending marker (T3 may wrap it in its own instruction blocks)
   is not sent to the daemon. It replays the held events, reads the live turn
   to its end and returns the turn's stop reason and usage, or its error.
4. If both posts fail, the turn streams between prompts as before.

Other prompts:

- A prompt without the marker that arrives while a turn is held first shows
  the held events, then runs normally (queued behind the turn if it is still
  running). The held turn is never lost.
- A prompt with a marker that is no longer pending (its turn was shown by an
  earlier prompt, or the daemon restarted) ends at once with `end_turn` and
  sends nothing.
- `session/cancel` during a relay prompt cancels the daemon turn, like any
  prompt.

A turn's `error` that reaches no prompt failure, such as a failed wake, is
shown as an `agent_message_chunk` (`[Jcode error: ...]`).

Limits: one held turn per session, and a turn that another client of the
same session starts (a TUI attached to it) is relayed too. A relay prompt for
such a turn that is still running waits for an `id` 0 end, so cancel it if it
hangs.

`ServerEvent::BackgroundToolResult` is not forwarded. It is the daemon's reply
to a client asking to move the running tool to the background (the TUI's
Ctrl+B), and it only reaches the client that asked. T3 has no such action yet.
If one is added, a `_jcode/background_tool` request can wrap
`Request::BackgroundTool`.

## 4. Account usage (`usage`)

### `_jcode/account_usage` (notification, agent → client, and request)

The same payload is used for the notification and for the request's result:

```json
{
  "sessionId": "session_x",
  "checkedAt": "2026-12-01T10:00:00Z",
  "accounts": [
    {
      "provider": "anthropic",
      "label": "work",
      "email": "me@example.com",
      "exhausted": false,
      "error": null,
      "windows": [
        { "id": "primary", "kind": "session", "windowDurationMins": 300,
          "label": "5h", "usedPercent": 35.0, "resetsAt": "2026-12-01T13:00:00Z" },
        { "id": "secondary", "kind": "weekly", "windowDurationMins": 10080,
          "label": "7d", "usedPercent": 12.5 },
        { "id": "Opus / week", "kind": "other", "label": "Opus / week",
          "usedPercent": 61.0, "resetsAt": "2026-12-04T00:00:00Z" }
      ]
    }
  ]
}
```

- `sessionId` is only present on the notification.
- `accounts` lists the OAuth accounts saved in jcode on the daemon host
  (`jcode login`): Anthropic and OpenAI. API-key profiles have no quota
  windows and are not listed. After a Claude Code CLI turn, the CLI's own
  login is listed too, labelled `Claude Code` (or `Claude Code (<instance>)`),
  with the windows from its last `rate_limit_event`: `five_hour` (session),
  `seven_day` (weekly) and a per-model window such as `seven_day_opus`
  (other). It has `checkedAt` (when the CLI reported) and no `email` or
  `error`. The list can be empty.
- Each window has the shape of T3's `ServerProviderUsageWindow`: `id`, `kind`
  (`session`, `weekly`, `monthly` or `other`), `label`, `usedPercent` (0 to
  100), and optional `resetsAt` and `windowDurationMins`.
- `error` is a safe status line, such as
  `"Couldn't fetch usage (429: lookup throttled)"`. When it is set, windows may
  hold the last known values, for display only.
- `exhausted: true` means the account is at a hard limit now.

When it is sent:

- The notification is sent after every `session/prompt` that ran a model
  turn ends, whether it succeeded or failed. Slash-command prompts that only
  ran a jcode command do not send it.
- The request `_jcode/account_usage` (params `{}`, or `{sessionId}`) returns the
  same payload on demand, for a status probe or when the panel opens.

The daemon caches usage for 30 seconds, and each provider endpoint for 5
minutes. Polling more often returns cached data and costs nothing.

### How T3 should render it

- Add a usage hook for the jcode flavor that calls
  `snapshot.applyUsageLimits({windows, checkedAt, authLabel})`, the way
  `ClaudeDriver` and `CodexDriver` do. There is no generic ACP path to the
  panel today.
- With several accounts, either show the account whose provider matches the
  session's current model, or prefix each window label with the account
  label and set `providerIds`.
- Call `_jcode/account_usage` once when the provider snapshot is built, so the
  panel is filled before the first turn.
- With an empty `accounts` list, mark the panel `unavailable` rather than
  showing 0%.

On the Claude Code runtime, the CLI's windows appear only after its first
turn in the daemon's lifetime, because the CLI reports them with each turn
and jcode has no way to ask for them earlier. Rate-limit rejections from
Claude Code also reach T3, through the prompt error below.

`TokenUsage` (context fill) is already sent as the standard
`session/update` `usage_update {used, size}`, and per-turn token totals go in
the `session/prompt` result's `usage`. Neither needs the extension.
`ModelUsageUpdated` counts how often each model is chosen, not quota, so it is
not forwarded.

## 5. Rate-limit errors

When a turn fails on a usage or rate limit, the `session/prompt` error carries
`data`. No opt-in is needed: `data` is standard JSON-RPC and other clients
ignore it.

```json
{
  "jsonrpc": "2.0", "id": 7,
  "error": {
    "code": -32000,
    "message": "Claude usage limit reached. Resets at 3pm.",
    "data": {
      "jcode": {
        "kind": "usage_limit",
        "retryAfterSecs": 5400,
        "resetsAt": "2026-12-01T15:00:00Z",
        "serverResumes": false
      }
    }
  }
}
```

- `kind` is `usage_limit` whenever the daemon knows when the limit lifts. That
  covers provider 429 `retry-after`, Claude Code `rate_limit_event`
  rejections and subscription limits.
- `serverResumes: true` means jcode itself will continue the turn after the
  reset. T3 should show "resumes automatically" and not offer a retry button.

In T3, implement the flavor's `promptFailure`. When
`error.data.jcode.kind === "usage_limit"`, return
`{class: "usage_limit", message, code: "usage_limit", retryable: true, resetAt: resetsAt}`.
Then refresh the panel with `_jcode/account_usage`.

## 6. Turn state (`turns`)

### `_jcode/turn` (notification, agent → client)

Says when each daemon turn runs and when it is really over, for turns inside a
prompt and turns the daemon starts itself. Silence never means an end: a turn
can wait for minutes on one tool or model call.

```json
{ "sessionId": "s", "turn": { "generation": "g", "id": "7" }, "state": "running" }
{ "sessionId": "s", "turn": { "generation": "g", "id": "7" }, "state": "waiting", "retryAfterSecs": 18000 }
{ "sessionId": "s", "turn": { "generation": "g", "id": "7" }, "state": "ended" }
```

- `turn` names one turn. `generation` changes when the session gets a new
  runtime (a daemon restart). `id` is a decimal string that grows within one
  generation. A session has one current turn. Before a different turn is
  reported, the open one is reported `ended`.
- `running` comes before the turn's first output, and again when a waiting turn
  resumes.
- `waiting`: the turn hit a provider limit and jcode resumes it by itself. Keep
  the session attached and do not send the prompt again. `retryAfterSecs` is
  optional.
- `ended` comes after the turn's last output, and before the response of a
  prompt that ran it. A cancelled or replaced turn also ends.
- An unchanged state is not sent again, except that `session/load` or
  `session/resume` of a session that is already open repeats its open turn,
  after the response. An idle session sends nothing. Ignore a state for any turn other
  than the current one unless it is `running` or `waiting` for a new turn.
- After a daemon restart jcode reattaches and sends what changed. If it cannot
  reattach, it reports the open turn `ended`.
- A turn reported `running` or `waiting` streams. A turn held for a wake prompt
  is not reported until a prompt claims it: its states then come with the
  replayed output. If no prompt claims it, it is never reported.
- A turn that streamed before it waited streams again when it resumes, with no
  wake, also while a background task runs.
- A turn reported open is never held for a wake. Its tool approval waits for the
  client's answer with no time limit, until the turn ends. A client that cannot
  show the request must answer `cancelled` or an error: the call is then refused
  and the turn streams on.
- With this extension, `session/cancel` with no prompt open cancels the turn
  last reported open, and leaves a newer turn alone.

Limits: a client that first attaches to a waiting turn sees `running`, because
the daemon does not say on attach that a turn waits. After a stop, `ended` can
come just before the last output. With a daemon older than this extension, a
turn that another client cancelled ends only at the next turn, a stop or a
disconnect, and a stop cancels whatever turn runs.

## T3 fork ≥ 0.1.12-fork.20261210: all four extensions in use

The SiavZ T3 fork (checked at `16a11ba013`) has a jcode flavor in
`provider-acp-registry` (`jcodeAcp.ts`):

- It selects the flavor by command basename, not by `agentInfo.name`.
- It sends `_meta.jcode.extensions` with `steer`, `subagents`,
  `background_tasks` and `usage`, and checks that `initialize` lists them.
- It handles every `_jcode/*` method in this document: `_jcode/steer` and
  `_jcode/steer_update`, `_jcode/subagent` (including `session/load` backfill
  of a swarm child), `_jcode/background_task` and `_jcode/account_usage`.
- Its `promptFailure` maps `data.jcode.kind === "usage_limit"`.
- It enables `deferFinalizeForBackgroundWork` and `enablePostSettleContinuation`
  when jcode offers `background_tasks`.

jcode adds a short T3 note to the system prompt of sessions whose client
attached the `t3-code` MCP server. It covers `send_to_user`, ending a turn
during background work, background commands already reporting to T3, and
`watch_pull_request`. It tells the model to call `t3_background_wait` when
t3-code lists that tool, and says the tool is unavailable once t3-code's tools
are known and lack it.

Upstream T3 Code may differ; it was not checked. A client without the jcode
flavor runs `jcode acp` as a generic ACP agent, sends no `_meta.jcode`, and
shows an update sent while no prompt is open only in the thread history. The
wake relay above covers that case.
