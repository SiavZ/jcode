# jcode in T3 Code over ACP: gap analysis against Claude Code and Codex

Date: 2026-12-10. Scope: jcode `b0375f0bc` (the ACP front end T3 launches as
`jcode acp --quiet`) and the shared daemon `e8784403c`, against the T3 fork at
`16a11ba013` and the installed bundle `0.1.12-fork.202612100940.0d5d27f`.
Evidence comes from source, an isolated `jcode acp` run, T3's `statev2.sqlite`
(a read-only copy), the T3 provider event log, and `~/.jcode/logs/jcode-2026-12-10.log`.
The failing thread is `eb74dea6-222b-4156-885b-eaf535ddad25`.

## 1. Summary

Most of the plumbing already works. T3 selects its jcode flavor, opts in to all
four `_jcode/*` extensions, and gets steering, subagent child threads, usage
limits, elicitation and T3's MCP tools. One thing blocks parity. When jcode
leaves work running in the background, T3 settles the thread straight away.
The agent has no tool that keeps the thread Working. Claude Code has
`t3_background_wait`. T3 hides that tool from ACP agents, and its ACP adapter
does not hold a turn open for background commands. The thread therefore looks
idle while CI runs. A finished task comes back as a fake user message ("jcode
resumed on its own…") that starts a new run. The agent never sees Claude Code's
own background shells in jcode's `bg` tool, and jcode's T3 note says only
"`t3_background_wait` is not available here". So when the user said "use t3
background task", the agent replied that it could not. The other gaps are
smaller:

- T3 tool calls made through jcode's `mcp` wrapper show up as plain `mcp` rows.
- Background completions that arrive after `session/close` are lost.
- T3 ignores per-turn token usage from jcode.
- T3 ignores the fork and resume support that jcode advertises.

## 2. Capability matrix

| T3 feature | Claude Code | Codex | jcode over ACP (today) |
|---|---|---|---|
| T3 MCP tools reachable | yes, native, deferred behind ToolSearch | yes, native | yes, through the stdio bridge. HTTP is advertised but T3 never sends it |
| T3 tool rows rendered as T3 tools | yes | yes | partial. Direct `mcp__t3…` calls and Claude-runtime calls render as T3 tools. Calls through jcode's `mcp` wrapper render as a generic `mcp` row (356 rows) |
| `send_to_user` guidance | yes, T3 adapter text | no adapter text (tool description only) | yes, from jcode's own system note |
| Keep thread Working while background work runs (`t3_background_wait`) | yes | no, not advertised | **no** |
| Background task tracked by T3 | yes | not checked | partial. `_jcode/background_task` updates T3's running set, but the turn is never held |
| Finished background task resumes the agent in the thread | yes, through the SDK | not checked | yes, through jcode's wake relay. It posts a pseudo-user message and opens a new run |
| Active steering | yes | yes | yes, `_jcode/steer` (verified at runtime) |
| Subagents as child threads | yes | yes | yes, `_jcode/subagent` (504 subagent items across jcode threads) |
| Structured questions (elicitation) | yes | yes | yes (42 `user_input_request` items) |
| Proposed-plan card | yes | yes | partial. jcode sends a markdown `plan_update` and T3 maps it to `proposed_plan`, but no jcode thread has one yet |
| Todo list | yes | yes | yes (125 `todo_list` items) |
| Usage-limits panel | yes | yes | yes, `_jcode/account_usage` |
| Per-turn token usage | yes | yes | **no**. T3 reads it only for glm |
| Approvals honor T3 runtime mode | native | native | partial. Only turns that a T3 prompt drives ask T3. Daemon-started turns fall back to jcode's own policy |
| Fork, native resume, rollback | fork and rollback | full | **no**. The jcode flavor keeps the ACP baseline (no fork, no native resume, rollback replays history), although jcode advertises `fork` and `resume` |
| Memory tools | gated by a T3 setting | same | same. The denial is T3's credential setting, not a jcode issue |

## 3. Gaps, ranked by user impact

### G1. The thread goes idle while background work runs, and the agent cannot wait

- **What the user sees:** In run 7 the agent said "Both tasks report back to
  me" while a build and CI were running. T3 completed the run at 09:42:49.058Z,
  0.1 s after the prompt returned (`orchestration_v2_projection_runs`). The user
  then asked "where is it now" three times (runs 11 to 13). Claude Code would
  have called `t3_background_wait` and the thread would have stayed Working.
- **Root cause (T3):**
  - `t3_background_wait` is added only when an adapter sets
    `tools.supportsBackgroundWait` (`apps/server/src/orchestration-v2/ProviderSessionManager.ts:645`).
    Only Claude (`ClaudeAdapterV2.ts:670`), OpenCode and Cursor set it.
    `AcpProviderCapabilitiesV2` does not (`packages/provider-acp/src/server/adapter.ts`, `tools` block).
    Neither does `jcodeAcpCapabilities` (`packages/provider-acp-registry/src/server/jcodeAcp.ts:62-75`).
  - `awaitBackgroundTasks` exists only for flavors with `toolOutlivesPrompt`
    (`packages/provider-acp/src/server/adapter.ts:10874-10892`). The jcode flavor has none.
  - `hasDeferredBackgroundWork` skips commands outright ("Commands are as often a
    dev server as a wait", `adapter.ts:4536`). So the
    `deferFinalizeForBackgroundWork` that jcode negotiates (`jcodeAcp.ts:478-479`)
    never holds a turn for a shell. `_jcode/background_task` only updates
    `runningBackgroundTaskIds` (`adapter.ts:2832-2868`).
- **Side:** both.
- **Smallest fix:**
  - T3 fork:
    1. Set `tools.supportsBackgroundWait: true` in `jcodeAcpCapabilities`.
    2. Give `awaitBackgroundTasks` a branch for flavors that report task IDs.
       Match `taskIds` against `runningBackgroundTaskIds` and record the matches
       in an "awaited" set that `hasDeferredBackgroundWork` checks.
    3. Clear the set on `_jcode/background_task` completed or failed.
  - jcode: emit the "not available" sentence only when `t3_background_wait` is
    missing from the session's t3-code tool list (`crates/jcode-app-core/src/agent/prompting.rs:33-37`, `:210-215`).
- **Status:** verified-source. The symptom is verified at runtime (run timings).

### G2. The model does not know that its background shells are already T3-tracked, and says it cannot

- **What the user sees:** Asked to "use t3 background task", the agent loaded
  `mcp__jcode__bg`, found only its own `look for deploy…` task, and answered that
  jcode can only list, wait and cancel (run 10, item 10000007).
- **Root cause (jcode):**
  - Under the Claude Code runtime, Claude CLI's `run_in_background` shells are
    mirrored only as bus events. `publish_started` emits a UI activity
    notification and `publish_finished` emits `BackgroundTaskCompleted` with
    `wake: false` (`crates/jcode-provider-claude-code-runtime/src/background.rs:131-170`).
    Nothing is registered with the `BackgroundTaskManager` that `bg` lists
    (`crates/jcode-app-core/src/tool/bg.rs:542`; the actions are list, status,
    output, tail, cancel, cleanup, delivery and wait).
  - These events still reach T3 as `_jcode/background_task`. The daemon fans
    them out as `ServerEvent::Notification` (`crates/jcode-app-core/src/server/background_tasks.rs:853-878`),
    and the ACP layer parses those (`src/cli/acp/jcode_ext.rs:223-245`, `:375-418`).
  - The T3 note (`prompting.rs:33-37`) does not say any of this.
- **Side:** jcode.
- **Smallest fix:** Add one sentence to `T3_HOSTING_GUIDANCE`: "Background
  commands you start (Bash `run_in_background`) are already reported to T3 and
  resume this thread when they finish; there is no separate T3 background task
  to start." Optionally list the mirrored tasks in `bg`.
- **Status:** verified-source. Verified at runtime from the transcript and the daemon log.

### G3. A finished task shows up as a fake user message and opens a new run

- **What the user sees:** Run 8 starts with a user-styled message: "jcode
  resumed on its own (a background task finished or a message arrived) and
  continues here. [jcode-wake:…]". Its `createdBy` is agent and its
  `creationSource` is mcp (item 8000001). The first post failed: `ACP: T3 MCP
  thread send failed, trying the t3 CLI: exit status: 0` at 11:43:36 local. The
  MCP reply carried `"isError":true`, and the `t3` CLI fallback delivered it.
- **Root cause (jcode):**
  - `wake_relay.rs:44-87` posts `t3_thread_send` whenever the daemon starts a
    turn while no prompt is open. `t3_poster` (`wake_relay.rs:120-147`) checks
    only the environment. It does not check whether T3 opted in to
    `background_tasks`. With that opt-in, T3 turns on `enablePostSettleContinuation`
    for jcode (`jcodeAcp.ts:480-481`, `adapter.ts:2444-2446`).
  - The trigger at 11:43:35 local was a turn that Claude Code started itself
    after its background build finished. The daemon log shows `TURN_START …
    turn=4` with no client `message` request before it, `self_turn.rs`
    adopted the turn, and the wake relay posted it.
  - `run()` does not log the stdout of a failed post (`wake_relay.rs:183-205`),
    so the `isError` reason is unknown.
- **Side:** jcode.
- **Smallest fix:**
  1. When the client opted in to `background_tasks`, stream the self-started
     turn as `session/update` outside a prompt and let T3's post-settle
     continuation pick it up. Keep the relay for clients that did not opt in.
  2. Log the MCP stdout when a post fails.
- **Status:** symptom verified at runtime. That T3's post-settle path renders
  the output correctly without the relay is inferred, not tested.

### G4. T3 tools called through jcode's `mcp` wrapper render as generic rows

- **What the user sees:** 356 T3-tool calls in jcode threads appear as a row
  titled `mcp`: `t3_thread_read` 89, `t3_thread_send` 63, `delegate_task` 50,
  and so on. They lose T3's tool presentation. In 32 calls the model also
  guessed the server name `t3` instead of `t3-code`.
- **Root cause (jcode):** `tool_update` adds `_meta.toolName` only for
  `mcp__server__tool` names (`src/cli/acp/event_mapper.rs:228-235`). T3
  recognizes a wrapped call only when `_meta.is_mcp_tool_call === true` and
  `rawInput.server` and `rawInput.tool` are set
  (`packages/provider-acp/src/server/runtimeModel.ts:1137-1143`). jcode already
  sends `server` and `tool` in `rawInput`.
- **Side:** jcode.
- **Smallest fix:** In `tool_update` (or where `rawInput` is attached,
  `event_mapper.rs:144`), set `_meta.is_mcp_tool_call = true` for the `mcp` tool
  when `action == "call"`.
- **Status:** verified at runtime (DB rows) and in source.
- **Fixed:** 5997824cb4 and 3c085e6823 (`EventMapper::mark_mcp_call`).

### G5. Background completions after `session/close` are lost

- **What the user sees:** Results of tasks that finish after T3 releases the
  session never reach the thread. The log has `Failed to notify attached
  clients for background task completion on session session_macaque…` at
  10:39:55 and 10:40:38 local. T3 had closed the session at 08:38:05Z
  (10:38:05 local).
- **Root cause (jcode):** `crates/jcode-app-core/src/server/background_tasks.rs:120`
  only warns when no client is attached. The wake relay lives in the `jcode acp`
  process that T3 has already shut down.
- **Side:** jcode. T3 could also reload idle threads.
- **Smallest fix:** On an undeliverable completion for a session that has a
  recorded `T3CODE_THREAD_ID`, post it with `t3 thread send`. That is the
  relay's CLI fallback, run from the daemon.
- **Status:** verified at runtime (log).
- **Fixed:** 4c94ff4e0f, hardened in f1cd9668d5 and 6fb71b79cc (`server/t3_thread_post.rs`).
  Completions with `wake == false` are still not posted.

### G6. T3 ignores jcode's per-turn token usage

- **Root cause (T3):** `reportsPerTurnPromptUsage` is set only for glm
  (`packages/provider-acp-registry/src/server/adapter.ts:295`). jcode returns
  the accumulated turn usage in `PromptResponse.usage` (`src/cli/acp/tests.rs:312`).
- **Side:** T3 fork. **Fix:** add `reportsPerTurnPromptUsage: true` to the jcode flavor.
- **Status:** verified-source.

### G7. Approvals in turns T3 did not start bypass T3's runtime mode

- **Root cause (jcode):** `answer_tool_approval` defers to the session's own
  policy when no T3 prompt drives the turn, or when the client request fails
  (`src/cli/acp/permission.rs:33-51`). Wake turns run before T3's prompt adopts
  them.
- **Side:** jcode. **Fix:** while a wake is pending, hold approvals until the
  adopting prompt arrives rather than defer.
- **Status:** verified-source. The effective default policy was not checked.
- **Fixed:** wake-held approvals replay in the adopting prompt or are rejected
  after `ADOPT_WAIT`; idle approvals go through `ask_shown` (e807f13f01).

### G8. T3 does not use fork, native resume or conversation rollback for jcode

- **Root cause (T3):** `jcodeAcpCapabilities` (`jcodeAcp.ts:62-75`) overrides
  only `turns` and `subagents`. The baseline keeps `canForkThread:false`,
  `supportsNativeResume:false` and `providerCanRollbackConversation:false`.
  jcode advertises `sessionCapabilities.{fork,resume}` (`src/cli/acp/dispatch.rs:132`).
- **Side:** T3 fork. **Fix:** set the flags the jcode session API already meets, starting with fork.
- **Status:** verified-source. Whether jcode's fork semantics match T3's was not checked.

### Low or no impact (kept for the record)

- **HTTP MCP and MCP-over-ACP:** jcode advertises `mcpCapabilities.http`
  (`dispatch.rs:131`). T3 builds `httpServers` only with `mcpOverHttp`
  (`packages/provider-acp/src/server/adapter.ts:1157-1158`), so jcode always
  gets the stdio bridge, which works. jcode does not advertise `acp`
  (`AcpSessionRuntime.ts:2374-2388`). No change needed.
- **Protocol version:** T3 sends `protocolVersion: 2`. jcode answers 1
  (`src/cli/acp.rs:59`), which turns off T3's v2-only paths (`adapter.ts:2443`, `:10021`).
  The effect is inferred to be minor.
- **MCP schema cache:** there is one entry per server name, but the fingerprint
  hashes the env, including T3's per-thread token
  (`crates/jcode-base/src/mcp/schema_cache.rs:93-113`). Each new thread
  therefore misses the cache. It never serves a stale tool set.
- **Live re-attach keeps the old MCP manager:** confirmed in
  `crates/jcode-app-core/src/server/subscribe_working_dir.rs:61-85`. It did not
  bite in this thread: T3 tools worked at 09:40Z after the 09:34Z T3 restart.
  Inferred, low.

## 4. Doc corrections

- `jcode/docs/acp-jcode-extension.md:536-561`: the "T3 Code 0.1.12 status" and
  "What T3 must implement" sections are stale for the installed fork. It selects
  the jcode flavor by command basename (`provider-acp-registry/src/server/adapter.ts:250-252`;
  bundle line 255398). It sends `_meta.jcode.extensions` with steer, subagents,
  background_tasks and usage (`jcodeAcp.ts:31`, `:474`). It handles every
  `_jcode/*` method listed. It enables `deferFinalizeForBackgroundWork` and
  `enablePostSettleContinuation` (`jcodeAcp.ts:476-481`). Rewrite the section
  as "T3 fork ≥ 0.1.12-fork.20261210: all four extensions in use". Keep a note
  that upstream T3 may differ (not checked).
- `jcode/crates/jcode-app-core/src/agent/prompting.rs:33-37`: add the G2 sentence.
  Make the `t3_background_wait` sentence conditional once G1 lands.
- `jcode/src/cli/acp/wake_relay.rs:13-17`: "T3 shows ACP output only inside an
  open `session/prompt`" no longer holds for the jcode flavor, which has
  post-settle continuation.
- `t3code/docs/user/providers-acp.md:49-50`: "Jcode's ACP runtime currently does
  not use MCP servers supplied by ACP hosts, so Jcode sessions cannot call T3
  Code's MCP tools" is false. jcode connects the t3-code bridge and calls
  `send_to_user`, `pull_request_*`, `delegate_task` and others in this thread.

## 5. Not checked

- No `_jcode/background_task` frame was captured on the wire. T3's provider
  event log records only requests (all 52 entries for this thread have
  `kind: request`), and the extension frames are not logged. The opt-in path is
  verified at runtime (initialize below). Extension traffic is proven
  indirectly by `_jcode/steer` (the request `method: unknown` at 09:37:13.176Z
  matches the daemon's `soft_interrupt` at 11:37:13 local) and by the 504
  subagent items. Emission is covered by unit tests in
  `src/cli/acp/jcode_ext_tests.rs:350` and `jcode_ext_idle_tests.rs:60`, which
  were not run here.
- Codex's background-task behavior in T3.
- Why the first wake post returned `isError`.
- The proposed-plan card end to end (no jcode thread uses plan mode).
- jcode's default approval policy when it defers.
- `pull_request_read` omitting commit statuses. It is provider-independent, on
  the T3 side, and was not re-verified.
- Out of scope, but seen in this thread: `pull_request_create` at 08:34:06Z
  opened `pingdotgg/t3code#52446` upstream. The agent then unlinked it and used
  `SiavZ/t3code#21`.

## Appendix: initialize probe (verified-runtime)

This used the installed `~/.local/bin/jcode` (`b0375f0bc`) with an isolated
`JCODE_HOME`, `TMPDIR`, `JCODE_TEST_SESSION=1` and `--socket`, and sent T3's
exact `initialize`. The client capabilities came from bundle lines 243010-243022
and 255398: `protocolVersion 2`, `fs` false/false, `terminal:false`,
`session.{notices,compaction}`, `elicitation.form`, and
`_meta.jcode.extensions:[steer,subagents,background_tasks,usage]`. Response:

```json
{"agentCapabilities":{"_meta":{"jcode":{"extensionVersion":1,"extensions":["steer","subagents","background_tasks","usage"],"profile":"standard"}},"loadSession":true,"mcpCapabilities":{"http":true,"sse":false},"promptCapabilities":{"audio":false,"embeddedContext":true,"image":true},"sessionCapabilities":{"close":{},"fork":{},"list":{},"resume":{}}},"agentInfo":{"name":"jcode","title":"Jcode","version":"1.4.0"},"authMethods":[],"protocolVersion":1}
```

`jcodeOffers` (`jcodeAcp.ts:52-58`) passes: the name is `jcode` and all four
extensions are listed. jcode records the opt-in in `dispatch.rs:28-33` through
`jcode_ext::opted_in` (`jcode_ext.rs:52-61`).
