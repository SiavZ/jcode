# Phase 10: User, client and API surfaces

Execution mode: parallel domain track.

Depends on:
- U1 needs O1 (ledger record and DTOs) and O5 (config types).
- U2 needs U1, B4, R1, R2 and R3, plus O3 through B4.
- U3 needs U1, O3 and O5 (README section 9.6).

Produces three milestones:
- **U1**: typed process contracts on the daemon wire, the harness API, the Rust SDK and the TypeScript SDK, with compatibility tests, plus `Request::ShutdownServer` and the `jcode server stop --json` cleanup fields that phase 05 S2 consumes (K31; S2 depends on U1).
- **U2**: `/processes`, the tasks dialog, info widget and session picker integration, the `bg` actions, the `jcode processes` CLI and the daemon request handler.
- **U3**: process notifications with the mobile push summary, the `[processes]` config display, the user guide, the runbook, telemetry counters and the changelog text.

This phase is the integrator for `crates/jcode-protocol` wire types (README section 6).

Contracts: [README](README.md) decisions D1 to D16 and the section 9 rulings K01 to K51, [FINDINGS](FINDINGS.md) (this phase owns F31 and F41), [milestone graph](milestone-graph.json), research [05](research/05-conventions-and-surfaces.md) and [02](research/02-session-server-lifecycle.md).

Planning baseline: `314c250d67`. The writer re-read every `path:line` below at that commit. Lines marked VERIFIED were read in the file. Lines marked INFERRED are reasoning, or facts about phases that are not written yet.

## 1. Goal, findings covered and limits

Goal: every process jcode owns can be seen and controlled wherever a user or client works:
- the TUI;
- the CLI, with or without a daemon;
- the agent's `bg` tool;
- the daemon wire, the harness API and both SDKs.

The phase also delivers the user-facing parts of D3, D4, D12, D13 and D14 as typed contracts, and does not scrape markdown for any of them.

| Finding or decision | Contract that closes it here |
| --- | --- |
| F31: no process list or kill surface (`/ps`, CLI, typed wire request or event) | `Request::ProcessList` and `Request::ProcessControl` on the wire; `ApiRequest::ListProcesses` and `ApiRequest::ControlProcess` in the harness API; SDK methods; `/processes`; `jcode processes ...`; `bg` actions `processes`, `retain` and `release`. Closed at U2. |
| F41: the `bg` tool's `cancel` does not check which session owns a task (`crates/jcode-app-core/src/tool/bg.rs:390-411`, E12) | L10-10: `cancel` refuses a task whose `session_id` is not `ctx.session_id`, with an error that names `/processes`. Closed at U2 by L10-10's cross-session cancel refusal test. |
| K31: phase 05 needs a typed daemon stop request | `Request::ShutdownServer { id, budget_ms: Option<u64> }`, answered by the existing `ServerEvent::Done { id }`, and the `jcode server stop --json` fields `cleanup` and `terminated_records` (L10-17). Closed at U1. |
| D3 residual adoption text | `ProcessActivity::ResidualAdopted` reaches clients that watch processes. Residual rows show in `/processes`, `/tasks` and `bg processes`. Phase 04 owns the tool-result text itself. |
| D4 retention | `ProcessControlAction::Retain { ttl_secs }` both retains and extends. `ProcessControlAction::Release` ends retention. `bg retain <task> [ttl]`, the `r` and `u` keys in `/processes`, and `jcode processes retain` and `release`. |
| D12 governance notifications | `ProcessActivity::Hot` and `CapReached` become human `Notification`s with scope `process_activity`, and `Hot` also a `NeedsInput` mobile push. This phase's notice module is the only process notifier (K44). Listening ports and CPU appear in every list surface. |
| D13 legacy list and reap | `ProcessScope::Legacy`, `ProcessTarget::AllLegacy`, at most one `LegacyDiscovered` notification per daemon start (sent only when the legacy pass created a new record, K48 CR-1), `jcode processes reap --legacy`, and the `R` key in `/processes`. They act on groups with `evidence: strong` only (K48 CR-2); weak ones stay listed. |
| D14 kill switch | Every list reply carries `supervision_enabled`. Every surface shows a one-line notice when it is false, and explicit user actions keep working. |

Limits:
- This phase does not detect, adopt, retain, expire or kill anything by itself. It calls the supervisor API from phase 03 (`terminate_record`, `retain`, `release`, `owned`, `all`, `subscribe`, `counters`), `Ledger::history`, the offline ledger (K14) and the governance outputs from phase 09.
- Discovering legacy orphans is phase 03's legacy pass (its section 5.4), proved on upgraded installs by phase 12 (F33). This phase lists, notifies and reaps records that are already in the `Legacy` state, and tests that with fixture records.
- The `bash` tool's `lifetime: "retained"` parameter belongs to phase 04.
- Agent guidance about the managed browser belongs to phase 07.
- The TUI has no screen-reader mode today (E30). This phase therefore does not add one. It keeps every state readable as text, every action available from the keyboard, and the CLI usable as plain text or JSON.

## 2. Evidence and entry conditions

### 2.1 Wire protocol and versioning

| ID | Evidence | Tag |
| --- | --- | --- |
| E1 | `Request` is `#[serde(tag = "type")]` (`crates/jcode-protocol/src/wire.rs:53-56`). `BackgroundTool { id }` is at `wire.rs:102-104`. `RuntimeCommand { id, command: String, args }` is at `wire.rs:507-513`. | VERIFIED |
| E2 | `ServerEvent` is `#[serde(tag = "type")]` (`crates/jcode-protocol/src/wire/events.rs:139-144`). `BackgroundToolResult` is at `events.rs:491-501`. `Pong { capabilities }` is at `events.rs:622-630`. `Notification { from_session, from_name, notification_type, message }` is at `events.rs:998-1009`. | VERIFIED |
| E3 | `NotificationType` is tagged on `kind` and has three variants and no catch-all (`crates/jcode-protocol/src/notifications.rs:5-44`). An old client that receives an unknown `kind` loses the whole event. This phase therefore adds **no** `NotificationType` variant and uses `Message { scope: Some("process_activity") }`. | VERIFIED |
| E4 | There is no protocol version constant and no `#[serde(other)]` in `jcode-protocol`; K10 adds `#[serde(other)] Unknown` to the growable process enums (L10-01). Features are negotiated through `Pong.capabilities`, which the server builds at `crates/jcode-app-core/src/server/session_connections.rs:35-45`. The only named constant is `CLIENT_FOCUS_CAPABILITY` (`crates/jcode-protocol/src/lib.rs:96-97`). | VERIFIED |
| E5 | An old TUI skips an unparseable line and counts it as stray (`crates/jcode-tui/src/tui/backend_protocol_io.rs:74-99`). After `MAX_STRAY_REMOTE_PROTOCOL_LINES = 32` stray lines in a row it disconnects (`crates/jcode-tui/src/tui/backend.rs:206`; the counter is a local that starts at 0 on each `next_wire_event` call, `backend_protocol_io.rs:130`). The server already keeps new events away from clients that did not opt in (`crates/jcode-app-core/src/server/client_lifecycle.rs:407-409`, filter at `:565-572`). | VERIFIED |
| E6 | The TUI records capabilities in `note_server_capabilities` (`crates/jcode-tui/src/tui/backend.rs:869-876`) and sends runtime commands through `runtime_command` (`backend.rs:683`). | VERIFIED |
| E7 | `jcode-protocol` does not depend on `jcode-background-types`. Its dependencies are batch, config, message, plan, provider-core, selfdev, session, side-panel and applet types (`crates/jcode-protocol/Cargo.toml`). `jcode-harness-api` depends on session, usage, side-panel, applet types and todo-policy, and re-exports DTOs from `jcode_session_types` (`crates/jcode-harness-api/src/lib.rs:34`). | VERIFIED |
| E8 | `Request::RuntimeCommand` is handled at `client_lifecycle.rs:2655`. `background_cancel` is special-cased before the Agent lock (`:2674-2677`). | VERIFIED |
| E9 | `client_lifecycle.rs` is 3987 lines. Its extraction decision is a `bounded-exception` with `max_lines: 3973`, a pinned `sha256`, an expiry of `2026-12-08`, and a destination that says to extract the Request match into per-family dispatch modules (`architecture/extraction-decisions.json`, key `crates/jcode-app-core/src/server/client_lifecycle.rs`). Any edit to this file must renew or follow that decision. Phase 05 integrates the file and phase 00 G2 renews the decision before the first change (K35). | VERIFIED |
| E10 | The protocol's serde tests are included from `crates/jcode-protocol/src/protocol_tests.rs:173` onward (`include!("protocol_tests/core_events.rs")` and others). | VERIFIED |

### 2.2 Runtime command owner check

| ID | Evidence | Tag |
| --- | --- | --- |
| E11 | `background_cancel` (`crates/jcode-app-core/src/server/runtime_commands.rs:27-57`) accepts only a plain file-name task id (`:34-37`) and reads the status file raw so that it does not settle another session's task (`:39-46`). It bails with "No background task {task_id} in this session" unless `status.session_id == session_id` (`:47-49`). Tests are at `:933` and `:960`. | VERIFIED |
| E12 | The `bg` tool's `cancel` (`crates/jcode-app-core/src/tool/bg.rs:693-707`) resolves an explicit `task_id` with no session check (`resolve_task_ids`, `bg.rs:390-411`), then calls `manager.cancel_with_grace` (`:698`). An agent can therefore cancel another session's task by id. Only the implicit "latest" path filters by session (`filtered_tasks`, `bg.rs:375-388`). | VERIFIED |

### 2.3 Harness API and SDKs

| ID | Evidence | Tag |
| --- | --- | --- |
| E13 | `ApiRequest` is `#[serde(tag = "req")]` with `#[serde(other)] Unknown` (`crates/jcode-harness-api/src/requests.rs:31-34`, `:362-365`). `ApiEvent` is `#[serde(tag = "ev")]` with `Unknown` (`crates/jcode-harness-api/src/events.rs:5-8`, `:476-479`). `HelloOk.capabilities` is at `events.rs:10-16`. | VERIFIED |
| E14 | `API_VERSION_MAJOR = 1` and `API_VERSION_MINOR = 13` (`crates/jcode-harness-api/src/lib.rs:55-58`). The Rust client skips `ApiEvent::Unknown` (`crates/jcode-harness-api/src/client.rs:195-202`). | VERIFIED |
| E15 | The bridge advertises capabilities by chaining flags derived from the daemon (`crates/jcode-harness-api-server/src/lib.rs:400-418`). Its subscribe frame is built at `crates/jcode-harness-api-server/src/translate.rs:578-587`. `REQUIRES_ATTACH` is at `translate.rs:38`. Submodules live in `translate/` (`rewind.rs` is 51 lines, `session_files.rs` 283). | VERIFIED |
| E16 | `background_progress.rs` scrapes markdown. `parse_background_notification` (`crates/jcode-harness-api-server/src/background_progress.rs:42`) parses two `**Background task...` header shapes. `translate.rs:2499-2507` drops any `notification` that does not parse, so process notification markdown never reaches API clients today. | VERIFIED |
| E17 | The capability coverage ledger diffs what the TUI sends against the API surface (`crates/jcode-harness-api/src/harness_api_tests/capability_coverage.rs:1-39`; `BackgroundTool` is `Covered` at `:50`). The schema snapshot tests pin wire shapes (`harness_api_tests/schema_snapshot.rs:294`). | VERIFIED |
| E18 | Rust SDK: `background_tool_result` (`crates/jcode-sdk/src/client.rs:1559-1577`). The parity test reads `client.rs`, `client/rewind.rs` and `structured.rs` (`crates/jcode-sdk/src/sdk_tests/parity.rs:217-227`), scans `impl JcodeClient {` blocks (`:237-255`), and reads TypeScript only from `sdk/typescript/src/client.ts` (`:230-234`). The capability table is at `:27-91`. The precedent for a separate impl file is `crates/jcode-sdk/src/client/rewind.rs` (40 lines, `mod rewind;` at `client.rs:29`). | VERIFIED |
| E19 | `.github/workflows/ci.yml:184` runs `cargo test --locked -p jcode-sdk parity -- --nocapture`. `sdk/typescript/test/schema-parity.test.ts:48-81` compares `KNOWN_REQUEST_KINDS`, `KNOWN_EVENT_KINDS` and the version constants in `sdk/typescript/src/protocol.ts` with the Rust enums. | VERIFIED |

### 2.4 TUI

| ID | Evidence | Tag |
| --- | --- | --- |
| E20 | `/tasks` is registered at `crates/jcode-protocol/src/command/native/entries.rs:150-153`. It is handled locally at `crates/jcode-tui/src/tui/app/state_ui.rs:1726-1729` and remotely at `crates/jcode-tui/src/tui/app/remote/key_handling.rs:500-503`. | VERIFIED |
| E21 | The registry test (`crates/jcode-protocol/src/command/native/tests.rs:14-20`) asserts 141 commands against `docs/audits/slashcommands/jcode-evidence/registry.json` and checks 124 non-hidden entries (119 public plus 5 remote) and 141 total names (`tests.rs:50-51`). `/tasks` is listed in `docs/audits/slashcommands/harmonizationplan/command-ownership.json:19`. | VERIFIED |
| E22 | Help and autocomplete are generated from the registry (`crates/jcode-tui/src/tui/ui_overlays.rs:544`, `app/completion_candidates.rs:55`). | VERIFIED |
| E23 | Tasks dialog: `ShellTask` and `TasksSnapshot` (`crates/jcode-tui/src/tui/dialog_tasks.rs:16-33`), `tasks_key` with `x` to stop (`:190-215`), `tasks_list_view` (`:235`). `Route` is at `crates/jcode-tui/src/tui/dialog.rs:47` and `DialogKey` at `:215` (`StopTask` at `:230`). Width-safe rows: `right_aligned = view.route == Route::Tasks` with `truncate_line_with_ellipsis_to_width` (`dialog.rs:1118-1131`). The footer hints are at `:837-841`. | VERIFIED |
| E24 | App glue: `tasks_snapshot` reads status files locally (`crates/jcode-tui/src/tui/app/tasks_dialog.rs:16-63`). `stop_task_offline` is at `:135` and `stop_task_remote` at `:157-174`, using `background_cancel`. Routing goes through `app/dialog_actions.rs:52`. | VERIFIED |
| E25 | Info widget: `BackgroundInfo` (`crates/jcode-tui/src/tui/info_widget.rs:308-334`), `render_background_widget` (`crates/jcode-tui/src/tui/info_widget_swarm_background.rs:71`), `background_task_row_line` (`:281`). | VERIFIED |
| E26 | Session picker: the badges are spans on line 1 (`crates/jcode-tui/src/tui/session_picker/render.rs:281-300`). Picker-level state such as `crashed_session_ids` is at `crates/jcode-tui/src/tui/session_picker.rs:293-297`. | VERIFIED |
| E27 | Remote notification rendering (`crates/jcode-tui/src/tui/app/remote/server_events.rs:3072-3140`): the `background_task` scope is handled at `:3083-3089`. The runtime activity scopes `auth_activity`, `catalog_activity` and `background_activity` are at `:3091-3100`. Everything else falls through to `present_swarm_notification` (`crates/jcode-tui/src/tui/app/remote_notifications.rs:458`). | VERIFIED |
| E28 | TUI tests render into a ratatui `TestBackend` and assert on buffer text and width. Example: `rows_and_output_never_exceed_the_width` (`crates/jcode-tui/src/tui/dialog_tasks_tests.rs:228-231`). There is no insta. | VERIFIED |
| E29 | Display-cell helpers: `truncate_line_with_ellipsis_to_width` (`crates/jcode-tui-render/src/lib.rs:112`) and `clip` (`crates/jcode-tui/src/tui/info_widget_text.rs:7`). `truncate_chars` in `dialog.rs:1288` counts chars, so new code must not use it. | VERIFIED |
| E30 | A search for accessibility, screen reader, a11y and NO_COLOR handling found no mode in the TUI. | VERIFIED (sub-agent grep, spot-checked) |

### 2.5 CLI, `bg` and daemon access

| ID | Evidence | Tag |
| --- | --- | --- |
| E31 | `Command` enum: `src/cli/args.rs:205`. A subcommand can keep its args in its own module (`Plugin(plugin::PluginArgs)`, `args.rs:207`), dispatched at `src/cli/dispatch.rs:131`. `Telemetry` is dispatched at `dispatch.rs:422`. Modules are declared in `src/cli/mod.rs` (35 lines). | VERIFIED |
| E32 | `--json` convention: each subcommand has its own `#[arg(long)] json: bool` with the doc "Emit JSON instead of human-readable text" (`args.rs:904-906`). | VERIFIED |
| E33 | Daemon access: `Client::connect` (`crates/jcode-app-core/src/server/client_api.rs:16`), `has_live_listener` (`crates/jcode-app-core/src/server/socket.rs:216`), `socket_path` (`socket.rs:7`), `jcode_dir` (`crates/jcode-storage/src/lib.rs:163`). | VERIFIED |
| E34 | The `bg` schema's action enum is at `crates/jcode-app-core/src/tool/bg.rs:552`. `execute` is at `:576`. The tests are inline at `:965-1168`. The file is 1168 lines with a plain `//!` line. | VERIFIED |
| E35 | `BackgroundTaskManager::list` reads every status file (`crates/jcode-base/src/background.rs:1082`). `TaskStatusFile.session_id` is at `crates/jcode-base/src/background/model.rs:62`. | VERIFIED (sub-agent, line checked) |

### 2.6 Notifications, config, telemetry and docs

| ID | Evidence | Tag |
| --- | --- | --- |
| E36 | Background notifications are `ServerEvent::Notification` with `NotificationType::Message { scope }`, sent through `fanout_session_event` (`crates/jcode-app-core/src/server/background_tasks.rs:95-104`, `:452-460`). The fan-out helpers are `fanout_session_event` (`crates/jcode-app-core/src/server/state.rs:509`) and `fanout_live_client_event` (`:552`). The server-wide `broadcast::Sender<ServerEvent>` reaches `handle_client` as the unused `_global_event_tx` (`client_lifecycle.rs:243`), so there is no live broadcast path. | VERIFIED |
| E37 | Mobile push: `PushKind` is `TurnDone | TurnError | NeedsInput | Wake` (`crates/jcode-app-core/src/mobile_push.rs:91-97`). `build_payload_with` turns a `NeedsInput` body into a summary through `trailing_question` or `summarize_answer` (`mobile_push.rs:292-317`). Pushes are sent by `notify` (`:615`). | VERIFIED |
| E38 | Config UX: `/config` prints `config().display_string()` (`crates/jcode-tui/src/tui/app/commands.rs:3420-3431`). `display_string` is at `crates/jcode-base/src/config/display_summary.rs:4` (429 lines). `RESTART_REQUIRED_SECTIONS` is section-granular (`crates/jcode-base/src/config/change_report.rs:40-48`, read by `liveness_for_key` at `:51-58`). There is no interactive config dialog. | VERIFIED |
| E39 | Telemetry: payloads are sent through `send_payload` (`crates/jcode-telemetry-core/src/lib.rs:1364`). The env opt-out is `opt_out_forced_by_env` (`lib.rs:517`). The state file helper is `telemetry_state_path(name)` (`crates/jcode-telemetry-core/src/state_support.rs:29`). The worker accepts only event names in `CLI_EVENTS` (`telemetry-worker/src/worker.js:48-64`). `TELEMETRY.md` has one `###` per event under `## What We Collect` (`TELEMETRY.md:51`). | VERIFIED |
| E40 | Docs: `docs/MEMORY_INCIDENT_RUNBOOK.md` has the sections triage `:13`, timeline `:35`, severity `:66`, decision tree `:78`, escalation `:170`, incident record `:181` and resolution `:193`. `docs/README.md:13-22` lists the key entry points. The changelog is written during `/cut-release` and describes user-visible effects only (`changelog/README.md:3-5`, `:50-59`). | VERIFIED |
| E41 | Telemetry worker storage: `insertEvent` (`telemetry-worker/src/worker.js:1202-1583`) writes rows only through per-event branches, for example `session_concurrency` (`:1218-1223`) and `todo_session` (`:1225-1239`), which call `insertEventRow` (`:1585-1592`) and a details insert such as `insertConcurrencyDetails` (`:1186-1200`). An event in `CLI_EVENTS` with no branch passes the allowlist and stores nothing (K32). Retention is driven by `RETENTION_DAYS` (`:1022-1043`) in `pruneOldEvents` (`:1063-1184`), which deletes detail children first, for example `desktop_update_details` (`:1124-1134`). `npm test` runs `node --test test/*.test.mjs` (`telemetry-worker/package.json`); `test/concurrency.test.mjs` loads `schema.sql` into `node:sqlite`, posts events through `worker.fetch`, reads the details table back, and runs retention through `worker.scheduled` (`:327-338`). | VERIFIED |
| E42 | Server stop: `Request::Reload` is at `crates/jcode-protocol/src/wire.rs:319` and is dispatched at `client_lifecycle.rs:2060`. `ServerEvent::Done { id }` is at `wire/events.rs:595`. `jcode server stop --json` prints `ServerStopReport { socket, had_listener, signaled_pid, stopped, reaped_socket, detail }` (`src/cli/commands.rs:2533-2541`, printed at `:2635`). The harness API capability ledger scans only `crates/jcode-tui/src` for reference-client requests (`crates/jcode-harness-api/src/harness_api_tests/capability_coverage.rs:115-120`), so a request sent only by the CLI needs no ledger entry. | VERIFIED |
| E43 | `AGENTS.md:88-93` says "`jcode run` and interactive sessions are served by the long-lived daemon". `run_single_message_command` is documented as "a standalone, in-process agent" that a daemon "does not own" (`src/cli/commands.rs:2657-2661`). K36 cites the same contradiction. | VERIFIED |

Entry conditions (from README sections 3 and 9 and the phase 03 file):
- O1 provides `OwnedProcessSummary`, `ProcessOwner`, `ProcessLifetime`, `ProcessRole`, `ProcessState`, `ReapReason` and `ReapOutcome` in `crates/jcode-background-types/src/process.rs`. `ReapReason`, `ProcessState` and `ProcessRole` carry `#[serde(other)] Unknown` (K10).
- O5 provides `ProcessSupervisionConfig`, including the public duration parser `parse_config_duration` for values such as `"24h"`, `"7d"` and `"30s"` (phase 03 L03-16).
- O3 provides the supervisor service with the section 9.2 API, including `release`, `subscribe`, `counters` and `sweep_expired`, terminal records kept for `CLOSED_RECORD_KEEP` (K09), and `Ledger::open_offline` (K14).
- B4 provides tree-kill cancel and the residual and retained task records.
- R1 and R2 provide hot detection and caps; R3 provides port attribution.

## 3. Proposed modules and owners

All new files carry the version-1 header and stay at or under their budget. The owner of every row is `phase10-process-surfaces`, and new records go only into `architecture/process-supervision-ownership.json` (phase 00 section 3, K33).

```
crates/jcode-background-types/src/
└── process_control.rs            130  ProcessScope, ProcessTarget, ProcessControlAction, ProcessControlOutcome, ProcessActivity, HotAction, ServerStopCleanup
crates/jcode-protocol/src/
├── wire.rs                        +20  Request::ProcessList, Request::ProcessControl, Request::ShutdownServer
├── wire/events.rs                 +22  ServerEvent::ProcessList, ProcessControlResult, ProcessActivity
├── lib.rs                          +3  OWNED_PROCESSES_CAPABILITY, PROCESS_ACTIVITY_SCOPE
└── protocol_tests/processes.rs   220  golden JSON and compatibility tests
crates/jcode-app-core/src/
├── owned_processes.rs             300  shared list and control logic over ProcessSupervisor (server, CLI offline, bg)
├── owned_processes_tests.rs       350
├── process_notification_text.rs   200  ProcessActivity -> markdown and push body
├── server/process_requests.rs     240  wire dispatch, watcher registry, owner rules
├── server/process_requests_tests.rs 300
├── server/process_notifications.rs 300 the one process notifier (K44): subscription -> watchers, Notification, mobile push, pending queue
├── server/process_notifications_tests.rs 300
└── tool/bg/                        (extraction of bg.rs, section 9)
    ├── input.rs                   160
    ├── format.rs                  240
    ├── select.rs                   90
    ├── wait.rs                    290
    └── processes.rs               220
crates/jcode-app-core/src/tool/bg_tests.rs  320  (moved inline tests plus new ones)
crates/jcode-harness-api/src/
├── requests.rs                    +22  ListProcesses, ControlProcess
├── events.rs                      +20  Processes, ProcessControlResult, ProcessActivity
└── lib.rs                          +2  minor 14, pub use of process DTOs
crates/jcode-harness-api-server/src/translate/processes.rs  180
crates/jcode-sdk/src/client/processes.rs                    110
sdk/typescript/src/processes.ts                             160
sdk/typescript/test/processes.test.ts                       200
crates/jcode-tui/src/tui/
├── dialog_processes.rs            420  list, detail page, keys
├── dialog_processes_tests.rs      380
├── backend_processes.rs            90  RemoteConnection::list_processes, control_process
├── app/processes_dialog.rs        260  snapshot (offline ledger or remote), actions, activity refresh
├── info_widget_processes.rs       110  one summary row for the background widget
└── session_picker/process_badge.rs 80  per-session owned count from the ledger
src/cli/
├── processes.rs                   380  ProcessesArgs, online and offline run
├── processes_render.rs            260  table and JSON output
└── processes_tests.rs             300
tests/cli_processes.rs             260  binary tests with a private JCODE_HOME
crates/jcode-telemetry-core/src/process_supervision.rs 180  daily counter event
telemetry-worker/migrations/0033_process_supervision.sql 30
telemetry-worker/test/process_supervision.test.mjs        200
docs/PROCESS_SUPERVISION.md, docs/PROCESS_INCIDENT_RUNBOOK.md (docs, no line budget)
```

### 3.1 Wire DTOs (`process_control.rs`, serde snake_case)

| Type | Shape |
| --- | --- |
| `ProcessScope` | `Session { session_id }`, `Retained`, `Legacy`, `All` |
| `ProcessTarget` | `Record { record_id }`, `AllLegacy` |
| `ProcessControlAction` | `Terminate`; `Retain { ttl_secs: Option<u64> }`, where `None` means `retained_default_ttl` and retaining an already retained record extends it from now, capped at `retained_max_ttl`; `Release` |
| `ProcessControlOutcome` | `{ record_id, result: Applied { state, expires_at } \| NotFound \| Refused { reason } \| Failed { reason }, termination: Option<ReapOutcome> }` |
| `HotAction` | `Notified`, `Terminated` |
| `ProcessActivity` | Tagged on `kind`.<br>`ResidualAdopted { session_id, task_id, record_id, processes, ports }`<br>`Reaped { owner, reason: ReapReason, records, processes, survivors }`<br>`Hot { record_id, session_id, label, cpu_percent, window_secs, action: HotAction }`<br>`RetentionExpired { record_id, origin_session_id, label }`<br>`LegacyDiscovered { records, processes }`<br>`CapReached { session_id, processes, limit }` (phase 09: the process cap was passed after spawn by forks)<br>`#[serde(other)] Unknown` (K10): a variant added by a newer daemon decodes as `Unknown`, and the rest of the frame survives. Every client ignores an `Unknown` activity: it raises no notification, no error and no dialog change, and the connection keeps reading (K10, K44). |
| `ServerStopCleanup` | `Daemon` (`"daemon"`), `FallbackSweep` (`"fallback_sweep"`), `Nothing` (`#[serde(rename = "none")]`). The value of the `cleanup` field in `jcode server stop --json` (K31, L10-17). |

### 3.2 Interfaces

| Surface | Request | Reply or event | Rule |
| --- | --- | --- | --- |
| Daemon wire | `process_list { id, scope, watch }` | `process_list { id, supervision_enabled, processes: Vec<OwnedProcessSummary>, lineage: Option<LineageStatsSummary> }` | `lineage` is the daemon's `LineageTracker::stats()` (K42, phase 02), mirrored into a DTO with the same eight fields; it is `None` when supervision is off or the tracker has not started. It is `#[serde(default, skip_serializing_if = "Option::is_none")]`, so older clients ignore it. This is the operator's lineage readout; there is no separate `doctor` subcommand.  `watch: true` registers this connection for `process_activity` events. A connection that never sends it never receives one. |
| Daemon wire | `process_control { id, target, action }` | `process_control_result { id, outcomes }` | Same trust boundary as the socket: an attached user client may act on any record of this daemon instance. |
| Daemon wire | none | `process_activity { activity }` | Sent only to watchers. |
| Daemon wire | `shutdown_server { id, budget_ms? }` | `done { id }` | K31. Accepted only on the main socket; phase 05 L05-06 handles it and clamps `budget_ms` to `[1000, 30000]`. Not part of the harness API (E42). |
| CLI JSON | `jcode processes list --json` | One JSON object on one line: `{ "supervision_enabled": bool, "lineage": LineageStatsSummary or null, "processes": [OwnedProcessSummary, ...] }`, the DTO `ProcessListJson` (L10-01) | The object has the fields of the `process_list` reply without `id`, so `supervision_enabled` is always present (D14, phase 14 I6 and D4). Online it is the daemon's value. Offline it is the configured `processes.supervision`, and `lineage` is `null`. It is not a bare array, and the lineage stats are the `lineage` key, not a separate last line. `show`, `kill`, `retain`, `release` and `reap` keep their own JSON. Frozen with the other goldens of the `process-wire` contract (phase 11 L11-02). |
| CLI JSON | `jcode server stop --json` | `ServerStopReport` gains `cleanup: ServerStopCleanup` and `terminated_records: Vec<String>` (record ids) | K31. Phase 05's `server_stop.rs` fills both (L05-07); this phase defines them (L10-17). |
| Daemon wire | none | `notification` with `NotificationType::Message { scope: "process_activity" }` | Sent to the live clients of the target session, or to all live clients (L10-12), only through `fanout_live_client_event` (K29). Old clients render it through `present_swarm_notification` (E27). |
| Pong | none | `capabilities` gains `"owned_processes"` | New clients send process requests only when this capability is present. |
| Harness API | `list_processes { session_id?, scope, watch }`, `control_process { target, action }` | `processes`, `process_control_result`, `process_activity` | Minor version 14. `HelloOk.capabilities` gains `owned_processes` when the daemon's Pong has it. The `processes` event carries `supervision_enabled`, `lineage` and the records, as the daemon reply does (D14). |
| Rust SDK | `list_processes(scope, watch)`, `control_process(target, action)` | typed | `client/processes.rs` |
| TS SDK | `listProcesses(scope, watch)`, `controlProcess(target, action)` | typed | `processes.ts`, with thin methods on `JcodeClient` |
| `bg` tool | actions `processes`, `retain` (`task_id`, `ttl`), `release` (`task_id`); `cancel` reports the termination | text plus metadata | The agent may act only on records owned by its own session, or retained records whose origin is its own session. Legacy records are read-only for agents. |
| CLI | `jcode processes list [--scope <session:ID\|retained\|legacy\|all>]`, `show <id>`, `kill <id>`, `retain <id> [--ttl <dur>]`, `release <id>`, `reap [--legacy] [--dry-run]`, each with `--json` | stdout | Online over the socket when `has_live_listener`, offline otherwise. `<id>` is a record id or a task id. |
| TUI | `/processes` | dialog page | `x` stop, `r` retain or extend by the default TTL, `u` release, `R` twice to reap all legacy records |

`OwnedProcessSummary` fields this phase reads (contract request to phase 03; see section 10):
- `record_id`, `task_id`, `owner`, `lifetime` with `expires_at`, `role`, `state`, `label`;
- the redacted `command_summary`, `cwd`, `root_pid`, `member_count`;
- `member_pids` (every live member PID, at most 1024; phase 14 census check C1 excludes record members with it), `members_preview` (at most 16 entries of `{pid, name}`), `ports`, `ports_partial`;
- `cpu_percent` and `rss_bytes` from the last sample, `hot`, `created_at`, `daemon_instance`, `held_here`, and `outcome` for terminal records (K09).

## 4. Tasks and sequencing

Each task lists the files it touches with their line budgets after the change. A task ends when its acceptance check passes in CI on macOS and Linux, and on Windows and in the FreeBSD 15.1 VM where it says so.

### U1: typed contracts

**L10-01 DTOs** (U1).
- Files: `crates/jcode-background-types/src/process_control.rs` (new, 130 lines); `crates/jcode-background-types/src/lib.rs` (203 + 1 lines).
- `ProcessActivity` ends with `#[serde(other)] Unknown` (K10).
- `LineageStatsSummary { tracked_records, members, events_dropped, unattributed_alive, unattributed_zombies, reaped, sweep_ms_p99, scan_ms_last }`, all `u64`, mirrors phase 02's `LineageStats`. A golden JSON case covers it, and a frame without `lineage` decodes with `None`.
- `ProcessListJson { supervision_enabled: bool, lineage: Option<LineageStatsSummary>, processes: Vec<OwnedProcessSummary> }`, the output of `jcode processes list --json`. `lineage` is always written (`null` when absent). A golden JSON case covers it, with `supervision_enabled` true and false.
- Acceptance: `cargo test -p jcode-background-types process_control` round-trips every variant against golden JSON strings. A compatibility test, `growable_enums_decode_unknown_variants`, decodes JSON that a newer daemon could send and asserts each value lands in `Unknown` while the rest of the value decodes:
  - a `ProcessActivity` with `"kind": "future_kind"` and extra fields;
  - a `Reaped` activity whose `reason` is `"future_reason"` (`ReapReason::Unknown`);
  - an `OwnedProcessSummary` whose `state` is `"future_state"` and whose `role` is `"future_role"` (`ProcessState::Unknown`, `ProcessRole::Unknown`), with every other field intact.

  The same JSON wrapped in a `process_activity` and a `process_list` frame decodes as `ServerEvent` in `cargo test -p jcode-protocol processes` (L10-02). Each client that consumes `ProcessActivity` keeps a test that an `Unknown` activity is ignored without an error: the bridge (L10-04), both SDKs (L10-05), the TUI dialog (L10-08) and the notice module (L10-12).

**L10-02 Daemon wire** (U1).
- Files:
  - `crates/jcode-protocol/Cargo.toml`: dependency on `jcode-background-types`;
  - `wire.rs` (1120 + 14 lines), `wire/events.rs` (1207 + 22 lines), `lib.rs` (161 + 3 lines);
  - `protocol_tests/processes.rs` (new, 220 lines), included from `protocol_tests.rs` (317 + 1 lines).
- Acceptance: `cargo test -p jcode-protocol processes`:
  - golden JSON for both requests and all three events;
  - the K10 frames of L10-01 decode with `Unknown` in place and no frame error;
  - a `notification` with scope `process_activity` parses as the existing `NotificationType::Message`;
  - `OWNED_PROCESSES_CAPABILITY == "owned_processes"`.

**L10-03 Harness API types** (U1).
- Files:
  - `crates/jcode-harness-api/Cargo.toml`: dependency on `jcode-background-types`;
  - `requests.rs` (408 + 22 lines), `events.rs` (689 + 20 lines);
  - `lib.rs` (110 + 2 lines): `API_VERSION_MINOR = 14` and `pub use jcode_background_types::{process::*, process_control::*}`;
  - `harness_api_tests/schema_snapshot.rs`: 3 snapshot tests;
  - `harness_api_tests/capability_coverage.rs`: ledger entries `ProcessList` and `ProcessControl` as `Covered`.
- Acceptance:
  - `cargo test -p jcode-harness-api` passes;
  - an `ev` that a 1.13 client does not know decodes as `ApiEvent::Unknown`, tested by decoding the new event JSON through a copy of the 1.13 tag list.

**L10-04 Bridge translation** (U1).
- Files:
  - `crates/jcode-harness-api-server/src/translate/processes.rs` (new, 180 lines);
  - `translate.rs` (3474 + 8 lines): `mod processes;`, two request arms, one event arm. `list_processes` with scope `All`, `Retained` or `Legacy` is not added to `REQUIRES_ATTACH`;
  - `lib.rs` (967 + 1 line): capability chain;
  - `background_progress_tests.rs` (118 + 25 lines).
- Acceptance: `cargo test -p jcode-harness-api-server processes`:
  - requests translate to the daemon frames and back;
  - `HelloOk` lists `owned_processes` only when the fake daemon's Pong has it;
  - `parse_background_notification` returns `None` for every process notification body that L10-12 renders;
  - a daemon `process_activity` frame whose activity is `Unknown` is dropped by the bridge, with no `ApiEvent` and no error, and the next frame is still translated (K10).

**L10-05 SDKs and parity** (U1).
- Rust files:
  - `crates/jcode-sdk/src/client/processes.rs` (new, 110 lines), declared with `mod processes;` in `client.rs` (1752 + 1 lines);
  - `sdk_tests/parity.rs` (288 + 3 lines): add `client/processes.rs` to `rust_client_source` and two `cap` rows.
- TypeScript files:
  - `sdk/typescript/src/processes.ts` (new, 160 lines): types and request builders;
  - `client.ts` (1551 + 16 lines): two methods that delegate to `processes.ts`, because the parity test reads TS methods only from `client.ts` (E18);
  - `protocol.ts` (616 + 12 lines): request and event kinds and `API_VERSION_MINOR = 14`;
  - `index.ts` (48 + 1 lines);
  - `test/processes.test.ts` (new, 200 lines) using `mock-harness.ts`.
- Acceptance:
  - `cargo test --locked -p jcode-sdk parity -- --nocapture` passes;
  - `npm run check` in `sdk/typescript` passes, including `schema-parity.test.ts`;
  - `cargo test -p jcode-sdk processes` drives a mock server;
  - the Rust SDK and `processes.test.ts` each receive a `process_activity` with `"kind": "future_kind"` followed by a known one: the unknown one reaches no listener and raises no error, and the known one is delivered (K10). The TS SDK treats any `kind` missing from its known list the same way.

### U2: interactive surfaces

**L10-06 Daemon handler and owner rules** (U2).
- Files:
  - `crates/jcode-app-core/src/owned_processes.rs` (new, 300 lines) and its tests (350 lines);
  - `server/process_requests.rs` (new, 240 lines) and its tests (300 lines);
  - `client_lifecycle.rs` (3987 + 4 lines): one arm `Request::ProcessList { .. } | Request::ProcessControl { .. } => process_requests::dispatch(...)`, delivered as a patch to phase 05, which integrates the file and applies the arm to its per-family dispatch extraction (K35). Phase 00 G2 renews the file's extraction decision before the first change (E9);
  - `server/session_connections.rs` (105 + 1 lines): the capability;
  - `server/runtime_commands.rs` (1160 + 2 lines): `#[path]` for the new `runtime_commands_process_tests.rs` (120 lines).
- `owned_processes.rs` is the one implementation of list and control. The server, the offline CLI and `bg` all call it with a backend, `Online(&ProcessSupervisor)` or `Offline(&OfflineLedger)` (K14), and an `Actor` value:
  - `User { session_id: Option<String> }`;
  - `Agent { session_id }`.
- The `process_list` reply carries `lineage` from the supervisor's tracker (`LineageTracker::stats()`, K42). It is filled on every online reply while supervision is on and the tracker has started; it is `None` offline, when supervision is off, or before the tracker starts.
- Reasons (K10): `Terminate` of a record uses `ReapReason::UserCancel`, and `AllLegacy` uses `LegacyReap` and skips records whose `evidence` is weak (K48 CR-2).
- Acceptance:
  - A user connection lists `All`, controls a record of another session and reaps `AllLegacy`; a weak legacy record is listed and `AllLegacy` does not stop it.
  - An agent actor is refused for a foreign record, with an error that names `/processes`.
  - A `watch: false` connection receives no `process_activity`.
  - Records whose `daemon_instance` is another live daemon are `Refused` (F39).
  - `background_cancel` still stops only the session's own residual task, and still works after phase 05 renames the owner on resume (D9).

**L10-07 `/processes` registration** (U2).
- Files:
  - `entries.rs` (253 + 4 lines): `D::public("/processes", "List, retain and stop processes jcode started")`, placed after `/tasks`;
  - `native/tests.rs` (129 lines, counts 141 to 142 and 124 to 125, test renamed);
  - `docs/audits/slashcommands/jcode-evidence/registry.json`: entry and counts;
  - `docs/audits/slashcommands/harmonizationplan/command-ownership.json:19`: `/processes` next to `/tasks`;
  - `state_ui.rs` (2182 + 4 lines) and `remote/key_handling.rs` (2071 + 4 lines): `if trimmed == "/processes" { app.open_processes_dialog(); ... }`.
- Acceptance:
  - `cargo test -p jcode-protocol native` passes;
  - `cargo test -p jcode-tui command_registry` passes;
  - `node docs/audits/slashcommands/harmonizationplan/validate-plan.mjs` passes;
  - `/help` lists `/processes` (E22).

**L10-08 Processes dialog** (U2).
- Files:
  - `dialog_processes.rs` (new, 420 lines) and its tests (380 lines);
  - `dialog.rs` (1332 + 14 lines): `Route::Processes`, `Route::ProcessDetail(String)`, `DialogKey::ProcessControl(ProcessTarget, ProcessControlAction)`, the right-aligned truncation for `Route::Processes`, and footer hints;
  - `app/processes_dialog.rs` (new, 260 lines);
  - `backend_processes.rs` (new, 90 lines);
  - `app/dialog_actions.rs` (228 + 10 lines);
  - `app.rs` (2799 + 1 lines).
- Layout:
  - Groups are `This session`, `Other sessions`, `Retained` and `Legacy`.
  - The row label is the record label. Its meta is the process count, ports, then either `retained 3h 20m left`, `legacy` or `hot 95%`. All of it is text, so no state depends on color.
  - The detail page lists the owner, state, lifetime, redacted command, cwd, members preview, ports, CPU and RSS.
- Data:
  - In remote mode, the dialog sends `process_list { scope: All, watch: true }` when it opens and refreshes on each `process_activity`.
  - With no daemon, it uses the offline path from L10-11 through `owned_processes.rs`.
  - An `Unknown` activity (K10) causes no refresh and no error.
  - Against a server without `owned_processes`, it shows "This jcode server does not report processes. Run `jcode server reload` to update it."
- Acceptance: `cargo test -p jcode-tui dialog_processes`:
  - `TestBackend` at widths 12, 24, 40 and 80 asserts every row's display width is no more than the width, with `…` on truncation and wide-glyph labels (the E28 style);
  - every key path emits the expected `DialogKey`;
  - a `process_activity` frame with an unknown `kind` leaves the dialog unchanged and logs nothing at error level;
  - `R` asks for a second press, shown in the status line, before reaping;
  - the kill-switch notice is a single row.

**L10-09 Tasks dialog, info widget and picker** (U2).
- Files:
  - `dialog_tasks.rs` (381 + 18 lines): one `Processes · N owned · M retained · K legacy` row that opens `Route::Processes`, and a process count and ports on shell rows that have a record;
  - `app/tasks_dialog.rs` (258 + 12 lines);
  - `info_widget_processes.rs` (new, 110 lines);
  - `info_widget.rs` (2272 + 3 lines): field `process_summary: Option<String>`, counted in `has_content`;
  - `info_widget_swarm_background.rs` (744 + 4 lines);
  - `session_picker/process_badge.rs` (new, 80 lines);
  - `session_picker.rs` (2315 + 3 lines): `process_counts: HashMap<String, usize>`, loaded from the ledger when the picker opens and on refresh;
  - `session_picker/render.rs` (968 + 4 lines): a `  ⚙N` badge span, then the same `truncate_line_with_ellipsis_to_width` fit (E26).
- Acceptance:
  - The `dialog_tasks_tests.rs` width test extends to the processes row.
  - An `info_widget_tests.rs` case asserts the summary row is clipped to the inner width.
  - A `session_picker_tests.rs` case renders a session with `⚙3` at width 40 and asserts one visual row per logical row.

**L10-10 `bg` actions and extraction** (U2).
- Files: `bg.rs` (1168 lines, reduced to 430) split into `tool/bg/{input,format,select,wait,processes}.rs` plus `bg_tests.rs` (section 9).
- Changes:
  - Schema enum: `processes`, `retain` and `release` are added, plus a `ttl` property described as "retain: e.g. 2h, 3d. Default and maximum come from [processes]".
  - `cancel` refuses a task whose `session_id` is not `ctx.session_id` (closes E12 and F41). On success it reports the termination: members terminated and survivors, from `ReapOutcome`.
  - `processes` lists the session's records with ports and CPU.
- Acceptance: `cargo test -p jcode-app-core tool::bg`:
  - schema tests `schema_advertises_only_parameters_the_input_accepts` (moved) and a new `bg_retain_rejects_ttl_above_max`;
  - a fixture-supervisor test for each action;
  - the cross-session cancel refusal test `bg_cancel_refuses_other_sessions_task` (created by phase 04 L04-17 with the `cancel_owned` check; moved to `bg_tests.rs` and extended here): a task registered for session A, cancelled by `bg` from session B with an explicit `task_id`, stays running and the error names `/processes` (closes F41);
  - a Unix test that `cancel` of a task whose shell ran `sleep 300 &` leaves no member alive, which needs B4.

**L10-11 CLI `jcode processes`** (U2).
- Files:
  - `src/cli/processes.rs` (new, 380 lines), `processes_render.rs` (new, 260 lines), `processes_tests.rs` (new, 300 lines);
  - `args.rs` (1243 + 2 lines): `Processes(processes::ProcessesArgs)`;
  - `dispatch.rs` (1622 + 1 line);
  - `mod.rs` (35 + 1 lines);
  - `tests/cli_processes.rs` (new, 260 lines).
- Online mode: when `has_live_listener(socket_path())`, typed requests go over `Client::connect`.
- Offline mode:
  - Opens the ledger with `Ledger::open_offline(jcode_dir())` (K14), which takes the same per-record locks as a daemon, and calls `owned_processes.rs` with the `Offline` backend as `Actor::User`.
  - Uses only the offline operations of phase 03 section 5.6: `list`, `instances`, `history` and `terminate`. `kill` and `reap` therefore work offline; `retain` and `release` need a daemon and say so ("start jcode, or run this while the daemon is up"), with exit code 1.
  - Acts only on records whose `daemon_instance` is dead and never touches records of a live instance (K14). When a live daemon owns the records it says so.
- `reap` without `--legacy` terminates, with `ReapReason::UserCancel`, every record no live session can still claim: online, the `OrphanPending` records, through `terminate_record`; offline, every open record of a dead instance except an unexpired `Retained` one, through `OfflineLedger::terminate`. It lets the user skip the `orphan_grace` wait of K17 rule 5. With `--legacy` it targets `AllLegacy`. `--dry-run` lists without acting.
- `show <id>` reads the record while it exists, terminal records included (K09), and otherwise the audit log through `Ledger::history` online or `OfflineLedger::history` offline.
- Output: plain text has a header row and no ANSI when stdout is not a terminal. `--json` uses `write_json_line` (E32).
- Lineage readout (phase 02's `LineageStats`): `list --scope all` online prints a last line `lineage: members N, unattributed_alive N, unattributed_zombies N, events_dropped N, reaped N, sweep_p99_ms N`, and a warning line when `unattributed_zombies` is above 0 that says they are reaped at the next reload or when the daemon exits (K42). Offline it prints `lineage: unavailable (no daemon)`. `list --json` writes one `ProcessListJson` object (`supervision_enabled`, `lineage`, `processes`): `lineage` is the reply's lineage stats online and `null` offline, and `supervision_enabled` is the daemon's value online and the configured `processes.supervision` offline. This is the operator's one-command check for escaped processes. Help text of `list`: "With --scope all and a running daemon, also prints the daemon's lineage counters (escaped and unattributed processes)."
- Exit codes:
  - 0 on success;
  - 1 when any outcome is `Failed`;
  - 2 for a usage error, the clap default.
- Acceptance: `cargo test --test cli_processes`, which runs on macOS, Linux and Windows in the phase 00 job and in the FreeBSD 15.1 VM (D15, phase 13's workflow), with a private `JCODE_HOME` and `JCODE_TEST_SESSION=1`:
  - `list --json` on a fixture ledger parses as one `ProcessListJson` object whose `processes` holds the fixture records and whose `supervision_enabled` is `true`, and is `false` with `processes.supervision = false` in the fixture config (`cli_processes::list_json_reports_supervision_enabled`);
  - `list --scope all --json` against a private-socket daemon has `lineage.members` equal to the sum of the records' `member_count`, `supervision_enabled` equal to the daemon's value (also with the switch off), and offline `lineage` is `null`; `jcode processes list --help` contains the lineage help sentence;
  - offline `kill` of a real `sleep` child registered by a helper process that then exits, so its daemon instance is dead (K14): the process is gone, and `show <id> --json` right after reports state `Reaped`, because a terminal record stays in the store for `CLOSED_RECORD_KEEP` (one hour, K09);
  - `show <id>` of a fixture record closed more than one hour earlier, after `sweep_expired` has deleted it from the store, reports its outcome from the audit log (K09);
  - `reap --legacy --dry-run` leaves the process running, and `reap --legacy` skips a weak fixture record;
  - `retain --ttl 8d` fails with the max-TTL message;
  - offline `retain` and `release` exit 1 with the needs-a-daemon message and change nothing;
  - online mode against a private-socket daemon.

### U3: notifications, config UX, docs and telemetry

**L10-12 Notifications** (U3).
- This is the one process notification pipeline (README K44). Phases 03, 04, 07 and 09 only emit typed `ProcessActivity` events through `ProcessSupervisor::subscribe()`; none of them builds a notifier, and phase 09's former forwarder and its tests live here.
- Files:
  - `crates/jcode-app-core/src/process_notification_text.rs` (new, 200 lines);
  - `server/process_notifications.rs` (new, 300 lines) and `server/process_notifications_tests.rs` (new, 300 lines), started from `Server::run` by a one-line patch delivered to phase 05 (`server.rs`);
  - `crates/jcode-tui/src/tui/app/remote/server_events.rs` (3499 + 3 lines): `"process_activity"` joins the runtime activity scopes at `:3095-3097`, and one arm forwards `ServerEvent::ProcessActivity` to `app/processes_dialog.rs`.
- Rules:
  - The module holds one `subscribe()` receiver. On `RecvError::Lagged(n)` it logs `n` once and keeps reading. An `Unknown` activity (K10) is dropped with no notification and no error.
  - Every activity goes to the watchers registered by `process_list { watch: true }` (L10-06).
  - Human `Notification`s, with `from_session: "process_supervisor"`, `from_name: Some("processes")` and `NotificationType::Message { scope: Some("process_activity"), channel: None, tldr: Some(<first sentence>) }`, come from:
    - `Hot`;
    - `RetentionExpired` (D4);
    - `LegacyDiscovered`;
    - `CapReached`;
    - `Reaped` whose reason is `OrphanGraceExpired` (D7), one per session.
  - Other `Reaped` events and `ResidualAdopted` go to watchers only: the tool result already carries D3, and a session-end reap has no reader.
  - `Hot` with `HotAction::Notified` also calls `mobile_push::notify(PushKind::NeedsInput, ...)`. Its body ends with a question, so the existing `trailing_question` summary applies with no new summarizer (E37).
  - Texts, golden in the tests (`<label>` is the record label, `<window>` is `window_secs` as `10 min`):
    - `Hot`, notified: "`<label>` has used 13.2 CPU cores on average for the last `<window>` while this session was idle. Stop it from /processes?"
    - `Hot`, terminated: "`<label>` used 13.2 CPU cores on average for the last `<window>` while this session was idle, so it was stopped."
    - `RetentionExpired`: "Retained process `<label>` reached its retention limit and was stopped."
    - `CapReached`: "This session now owns `<processes>` processes, above processes.max_processes_per_session = `<limit>`. New commands are refused until some stop; see /processes."
    - `Reaped` with `OrphanGraceExpired`: "`<processes>` processes left by an earlier run of this session were stopped, because no client resumed it within processes.orphan_grace."
    - `LegacyDiscovered`: "`<processes>` processes started by an older jcode are still running. Review them in /processes or with jcode processes list --scope legacy."
    - When `current_policy().supervision` is false, a text that says a process was stopped instead ends with "Supervision is off, so nothing was stopped."
  - Target: the live clients of the owning or origin session, through `fanout_live_client_event` (K29), never `fanout_session_event`, whose primary-channel fallback reports 1 with no live client. When that call returns 0, every other session's live clients, found by iterating the session keys of `swarm_members` with the same call. An activity with no session (`LegacyDiscovered`) goes to every live client through the same call.
  - Pending: a notification that reached no live client stays in a queue bounded at 256 (the oldest is dropped with one log line). The module retries it when a client attaches and every 30 s, and drops it with a `notice_dropped` log line after 24 h. `LegacyDiscovered` is sent at most once per daemon start, and only when the pass created a new record, so it waits for the first attaching client.
  - `Hot` is sent at most once per record per `hot_window`.
- Acceptance: `cargo test -p jcode-app-core process_notification`:
  - golden text per variant above, and the supervision-off ending;
  - with fake `SwarmMember` entries: a notification reaches every live attachment of its session; a member with only its primary `event_tx` receives nothing on that channel, and the notification stays pending; after a live attachment is added it is delivered within 30 s under paused tokio time; a notification older than 24 h is dropped;
  - target selection with zero, one and two attached sessions;
  - the once-per-start legacy rule;
  - an `Unknown` activity and a `Lagged` receive produce no notification and no error, and the next activity is still handled;
  - a push payload built with `build_payload_with` whose summary is the question.
- TUI test: a `process_activity` notification renders as a status notice and does not go to `present_swarm_notification`.

**L10-13 Config UX** (U3).
- This is a patch delivered to phase 03, which integrates `config/`.
- Files:
  - `display_summary.rs` (429 + 16 lines): a `**Processes:**` block with supervision, grace, retained default and maximum TTL, orphan grace, scan interval, caps, hot threshold and action, legacy handling, scratch settings, and the `browser_idle_timeout` and `mcp_idle_timeout` keys (K30);
  - `change_report.rs` tests (198 lines, unchanged code).
- Liveness decision: `processes` is not in `RESTART_REQUIRED_SECTIONS`, because phase 03 re-reads `SupervisorPolicy` from `config()` on every sample and sweep (section 10). `/processes` takes no arguments, so `completion_arguments_settings.rs` is unchanged.
- Acceptance:
  - `cargo test -p jcode-base config` with a new case `display_summary_lists_processes_section`;
  - `liveness_for_key("processes.hot_action") == Live`;
  - a phase 03 test that changing `hot_cpu_percent` changes the next sample's decision.

**L10-14 Telemetry counters** (U3).
- Files:
  - `crates/jcode-telemetry-core/src/process_supervision.rs` (new, 180 lines), declared in `lib.rs` (2723 + 2 lines);
  - `telemetry-worker/src/worker.js` (2506 + about 45 lines), K32:
    - `"process_supervision"` in `CLI_EVENTS` (`:48-64`);
    - an insert branch in `insertEvent` (E41), modeled on `todo_session`: it writes the `events` row through `insertEventRow`, then `insertProcessSupervisionDetails`, which writes one `process_supervision_details` row through `insertDynamic`, like `insertConcurrencyDetails`;
    - a retention entry `process_supervision: 365` in `RETENTION_DAYS`, and a `process_supervision_details` delete in `pruneOldEvents` before the events delete, like the `desktop_update_details` block;
  - `telemetry-worker/migrations/0033_process_supervision.sql`: `process_supervision_details` with `event_id` as primary key referencing `events(event_id)` `ON DELETE CASCADE`, `window_hours`, `supervision_enabled` and the 13 counters as `INTEGER NOT NULL DEFAULT 0`;
  - `telemetry-worker/schema.sql`: the same table, because the worker tests load this file (E41);
  - `telemetry-worker/package.json`: a `migrate:process-supervision` script, following the existing `migrate:*` entries;
  - `telemetry-worker/test/process_supervision.test.mjs` (new, 200 lines);
  - `TELEMETRY.md`: a new `### Process Supervision Event` under `:51`.
- Event `process_supervision`:
  - Sent by the daemon at most once per 24 hours, tracked through `telemetry_state_path("process_supervision_last_sent")`, and sent even when every counter is zero, because `supervision_enabled = false` installs must be counted by phase 14 alerts A1 and A8 (K50).
  - Respects `is_enabled` and `opt_out_forced_by_env`.
- Fields:
  - Shared metadata: `event_id`, `id`, `version`, `os`, `arch`, `window_hours`, `supervision_enabled`, and the envelope fields `build_channel` and `is_ci` from `telemetry_envelope()` (`crates/jcode-telemetry-core/src/lib.rs:719-728`; K50, phase 14 C1).
  - Counters (`u64`, the type of `ProcessCounters` that phase 03 and the L11-04 API freeze give): `records_registered`, `residuals_adopted`, `terminated_session_end`, `terminated_daemon_stop`, `retained`, `retention_expired`, `hot_notified`, `hot_terminated`, `cap_refused`, `legacy_discovered`, `legacy_reaped`, `identity_lost`, `escape_detected`.
- Never sent: no command, path, label, port, PID, session id or process name.
- Acceptance:
  - `cargo test -p jcode-telemetry-core process_supervision`:
    - the serialized payload's keys equal the documented list exactly;
    - every counter is an integer;
    - `DO_NOT_TRACK=1` sends nothing;
    - an all-zero counter window still produces one event, with `supervision_enabled` set;
    - `build_channel` and `is_ci` are present and equal the values of `telemetry_envelope()`;
    - `os` equals `std::env::consts::OS`, which is `freebsd` in the FreeBSD VM, and the worker test posts a fixture with `os: "freebsd"` and finds it stored (the worker keeps `os` as free text, `worker.js:608`, `:1221`);
    - a doc test greps `TELEMETRY.md` for every field name.
  - `npm test` in `telemetry-worker`, with the new `process_supervision.test.mjs` built like `concurrency.test.mjs` (E41):
    - posting the serialized payload from the Rust test fixture through `worker.fetch` to an in-memory `node:sqlite` database loaded from `schema.sql` returns success, an `events` row with `event = 'process_supervision'` exists, and `SELECT * FROM process_supervision_details WHERE event_id = ?` returns exactly one row whose 13 counters, `window_hours` and `supervision_enabled` equal the payload;
    - posting the same event twice leaves one details row;
    - after `worker.scheduled`, a fixture event aged 366 days and its details row are gone, a fresh one is kept, and `PRAGMA foreign_key_check` is empty.

**L10-15 Docs, AGENTS.md and changelog text** (U3).
- `docs/PROCESS_SUPERVISION.md` is the user guide:
  - ownership and session end;
  - residuals;
  - retention and TTL;
  - `/processes`, `jcode processes`, `bg`;
  - notifications;
  - the `[processes]` keys with defaults and env overrides;
  - the kill switch;
  - legacy cleanup;
  - the managed browser (phase 07 L07-11), scratch isolation (phase 08 L08-07) and resource governance (phase 09 L09-12) sections, written by those phases into this file;
  - platform limits, including the macOS double-fork window (D10) and the FreeBSD limits F-1 to F-9 of phase 13's register, stated in plain words with the same numbers (for example F-1: after a daemon crash, descendants stay under init until the next start finds them).
- `docs/PROCESS_INCIDENT_RUNBOOK.md` follows the `docs/MEMORY_INCIDENT_RUNBOOK.md` sections:
  - one-command triage, `jcode processes list --scope all --json`;
  - an offline timeline from `$JCODE_HOME/processes/audit/*.jsonl`;
  - severity thresholds tied to D12;
  - a decision tree with exactly these eight branch headings, because phase 14's alert headings link to them (K50): hot process, leaked after session end, legacy orphans, retained past need, escape suspected, daemon down, supervision broke something, caps reached;
  - escalation, incident record and resolution.
- `docs/README.md:13-22` gains a `Processes:` line.
- `AGENTS.md:74` (K50, finding 5): the `canary` line is replaced by: "`~/.jcode/builds/canary/jcode` is created only by the debug canary command (`crates/jcode-app-core/src/server/debug_command_exec.rs`), so it is usually absent. It is not a release channel and not a self-dev install path. The self-dev canary state is the `canary`, `canary_session` and `canary_status` fields of `~/.jcode/builds/manifest.json` (`crates/jcode-build-support/src/lib.rs:65-84`)."
- `AGENTS.md:88-93` (K36, E43): the sentence that says `jcode run` is served by the long-lived daemon is replaced by: "Interactive sessions are served by the long-lived daemon at `~/.jcode/builds/shared-server/jcode`, which is a symlink into `~/.jcode/builds/versions/<version>/`. Until that symlink is repointed and the daemon restarted (`jcode self-dev --build`), a freshly built binary is inert for them, and every runtime check through them silently measures the old code. `jcode run` is different: it runs its agent inside the CLI process you start, and a daemon it starts on demand for swarm tools does not own that agent or receive its turns (`src/cli/commands.rs:2657-2661`), so `./target/selfdev/jcode run` exercises the fresh build."
- The changelog entry text is handed to phase 14 for `/cut-release` (E40). The highlight is: "Processes started by agents now stop when their session ends; see and keep them with /processes or jcode processes".
- Files: `docs/PROCESS_SUPERVISION.md`, `docs/PROCESS_INCIDENT_RUNBOOK.md`, `docs/README.md`, `AGENTS.md`; doc-sync tests inside existing budgets: `src/cli/processes_tests.rs`, `crates/jcode-tui/src/tui/dialog_processes_tests.rs`, `crates/jcode-app-core/src/tool/bg_tests.rs`.
- Acceptance, each runnable in CI:
  - `cargo test -p jcode --lib documented_processes_commands_parse`: the test reads both docs with `include_str!`, takes every line inside a fenced code block that starts with `jcode processes`, splits it as shell words, and parses it with the clap parser of `ProcessesArgs`; every line parses, and the set of subcommands found equals `list`, `show`, `kill`, `retain`, `release` and `reap`;
  - `cargo test -p jcode-tui documented_processes_keys_match`: every row of the user guide's `/processes` key table (`x`, `r`, `u`, `R`, `Esc`) produces the documented `DialogKey` in `dialog_processes`, and the dialog has no key the table omits;
  - `cargo test -p jcode-app-core documented_bg_actions_exist`: every `bg` action the user guide names (`processes`, `retain`, `release`, `cancel`) is in the schema's action enum;
  - the phase 03 L03-19 test that compares the guide's `[processes]` key table with `ProcessSupervisionConfig` passes;
  - `grep -n 'jcode run. and interactive' AGENTS.md` prints nothing (it matches line 88 at the baseline), and `grep -n 'commands.rs:2657-2661' AGENTS.md` prints the new sentence;
  - `grep -n 'still exists for canary' AGENTS.md` prints nothing (it matches line 74 at the baseline), and `grep -n 'debug_command_exec.rs' AGENTS.md` prints the corrected canary line;
  - `python3 -m scripts.architecture.check --changed-from <base>` covers the doc links;
  - `grep -nE 'TO[D]O|TB[D]|FIXM[E]|XX[X]' docs/PROCESS_SUPERVISION.md docs/PROCESS_INCIDENT_RUNBOOK.md` prints nothing.

**L10-16 Headers, ownership and extraction records** (closes with U3; run per task).
- Every new or changed file gets a rendered version-1 header. Every new file gets a record only in `architecture/process-supervision-ownership.json`, owner `phase10-process-surfaces`, never in a harmonization fragment (K33). A changed file that already has a record keeps that record and its owner (for example `protocol-ownership.json`, `kernel-ownership.json`, `daemon-dispatch-ownership.json`, `tui-ownership.json`, `config-ownership.json`, and `application-server` for `client_lifecycle.rs`).
- Every touched file over 500 lines has its decision from section 9 in `architecture/extraction-decisions.json`, delivered through phase 00 (G2).
- Acceptance: `python3 -m scripts.architecture.check --changed-from 314c250d67` reports no errors for the files this phase touches.

**L10-17 Server stop request and CLI JSON fields** (U1, K31).
- Files:
  - `crates/jcode-protocol/src/wire.rs` (inside the +20 of section 3): `#[serde(rename = "shutdown_server")] ShutdownServer { id: u64, #[serde(default, skip_serializing_if = "Option::is_none")] budget_ms: Option<u64> }`, placed after `Reload` (`wire.rs:319`);
  - `crates/jcode-background-types/src/process_control.rs` (inside its budget): `ServerStopCleanup`;
  - `protocol_tests/processes.rs` (inside its budget): golden tests;
  - a patch to phase 05's `src/cli/commands/server_stop.rs` (L05-07): `ServerStopReport` (today `src/cli/commands.rs:2533-2541`) gains `cleanup: ServerStopCleanup` and `terminated_records: Vec<String>` after `detail`, so existing keys keep their order and meaning.
- The reply is the existing `ServerEvent::Done { id }` (`wire/events.rs:595`). No harness API, SDK or capability change: only the CLI sends the request (E42).
- Acceptance:
  - `cargo test -p jcode-protocol shutdown_server`: `{"type":"shutdown_server","id":7,"budget_ms":5000}` and `{"type":"shutdown_server","id":7}` round-trip, the second with `budget_ms: None`; `ServerStopCleanup` serializes as `"daemon"`, `"fallback_sweep"` and `"none"`;
  - `cargo test -p jcode-harness-api` still passes, which proves the capability ledger needs no entry;
  - phase 05's L05-07 end-to-end checks read `cleanup` and `terminated_records` from `jcode server stop --force --json` and pass.

Sequencing:
1. L10-01, then L10-02, L10-03 and L10-17 in parallel, then L10-04 and L10-05. That completes U1.
2. L10-06, then L10-07 to L10-11 in parallel, completing U2.
3. L10-12 to L10-15 in parallel after U1, completing U3.
4. L10-16 runs with each task.

## 5. Parallel lanes, dependencies and locks

| Lane | Tasks | Exclusive files |
| --- | --- | --- |
| Contracts | L10-01 to L10-05, L10-17 | `crates/jcode-protocol/**`, `crates/jcode-harness-api*/**`, `crates/jcode-sdk/**`, `sdk/typescript/**`, `process_control.rs` in background types |
| Daemon | L10-06, L10-12 | `owned_processes.rs`, `server/process_*.rs`, `process_notification_text.rs`; the one arm in `client_lifecycle.rs`, delivered to phase 05 as integrator (K35) |
| TUI | L10-07 to L10-09 | `crates/jcode-tui/**` files listed above, the registry and command ownership JSON |
| Agent and CLI | L10-10, L10-11 | `tool/bg*`, `src/cli/processes*`, `tests/cli_processes.rs`, single lines in `args.rs`, `dispatch.rs` and `mod.rs` |
| Docs and telemetry | L10-13 to L10-15 | `docs/PROCESS_*.md`, `TELEMETRY.md`, the `AGENTS.md` sentence of L10-15, telemetry crate and worker files; the `display_summary.rs` patch goes through phase 03 |

Locks:
- `jcode-protocol` wire types are owned here; phases 04, 05 and 09 send their wire needs as patches to this lane. `Request::ShutdownServer` is added here for phase 05 (K31, L10-17).
- `server.rs` and `config/` changes are patches to phases 05 and 03.
- `client_lifecycle.rs` is integrated by phase 05 (K35); this phase delivers its one dispatch arm as a patch against phase 05's extraction.
- `src/cli/commands/server_stop.rs` is phase 05's file; this phase delivers the two `ServerStopReport` fields as a patch (L10-17).

## 6. Configuration, migration, rollback and data scope

- Config: this phase reads `[processes]` and adds no key.
  - `retained_default_ttl` and `retained_max_ttl` bound `Retain`.
  - `hot_window` bounds how often hot notifications repeat.
  - `legacy_orphans = "ignore"` suppresses the legacy notification. The records still list under `Legacy`.
  - `supervision = false` (D14) sets `supervision_enabled: false` in every reply and shows one notice row. User actions still work, and the ledger keeps being written.
- Wire migration:
  - Everything is additive.
  - New clients gate on the `owned_processes` capability.
  - Old clients never receive `process_*` events, because they never send `watch`.
  - Old clients do receive the `process_activity` notification, as a `Message` they already understand (E3, E27).
  - A client built from this phase ignores a `ProcessActivity` variant it does not know: it decodes as `Unknown`, raises nothing and fails nothing (K10, K44).
  - The growable enums `ProcessActivity`, `ReapReason`, `ProcessState` and `ProcessRole` carry `#[serde(other)] Unknown` (K10), so a variant added later reaches a client built from this phase as `Unknown` instead of failing the whole frame.
  - `shutdown_server` sent to a daemon older than this phase fails to parse there; phase 05's CLI treats that as "unsupported" and falls back to signalling (L05-06, L05-07).
  - Harness API clients at minor version 13 or lower skip unknown events (E13, E14).
- Rollback:
  - Reverting the phase removes the surfaces only. The ledger and the supervisor are untouched.
  - A downgraded daemon stops advertising `owned_processes`, and new clients fall back to the message in L10-08.
  - Telemetry rollback means removing the event name from `CLI_EVENTS`. The migration only adds a table, so it stays.
- Data scope:
  - The surfaces read ledger records and live samples.
  - They write only through the supervisor's `terminate_record`, `retain` and `release`. `transfer_owner` stays with phase 05's continuity code (K15).
  - The CLI's offline mode writes the ledger through `Ledger::open_offline`, under the same per-record locks a daemon takes, and only for records of dead instances (K14).

## 7. Failures, races, cancellation and security

- **Stale row.** A user may act on a row that has already exited, or whose PID was reused. The supervisor's identity check returns `NotFound` or `Lost`. The UI shows "already stopped" and refreshes; it never signals by PID.
- **Concurrent controls.**
  - `Retain` racing `Terminate`: the supervisor serializes per record, and the loser gets `Refused { reason: "terminating" }`.
  - Two `R` presses from two clients: the second gets `NotFound` per record.
- **Offline against a live daemon.** The CLI refuses records whose daemon instance is alive, and says which socket owns them (F39). A daemon that starts during an offline command finds the record lock held and retries; that is the K14 per-record lock contract.
- **Watcher leaks.** Watchers are keyed by connection id and pruned when their sender is closed, the same `retain(|_, tx| !tx.is_closed())` pattern as `state.rs:532`. An event burst is bounded because the supervisor coalesces each session-end reap into one `Reaped` event.
- **Old client disconnects.** No new event type ever reaches a client that did not opt in, so the stray budget is never spent (E5).
- **Authorization.**
  - The socket and the harness bridge already define the user trust boundary. A connected user client may control any record of its daemon instance.
  - Agents act only through `bg`, which is limited to their own session (closes E12), and cannot reap legacy records.
  - A bash command that runs `jcode processes kill` is the user's own authority by construction (same uid). The docs say so.
- **Privacy.**
  - Every surface shows the redacted `command_summary` from phase 03 and the process names from the members preview, never the full argv.
  - Telemetry carries counters only.
  - The mobile push body carries a label and a CPU percentage, never a command.
- **FreeBSD (D15).**
  - Port attribution shows `n/a` for a record whose `ports_partial` is set, as on macOS.
  - A descendant that changed uid cannot be signalled; the record's outcome shows `Unattributed`, never `Failed`.
  - `jcode processes kill` of a record with a subtree uses the same offline termination path as the other OSes; no FreeBSD-specific text appears in the UI.
- **Windows.**
  - Offline `kill` uses the job-based termination from `jcode-process`.
  - Port attribution may be empty where phase 09 cannot attribute; every surface then shows `n/a`.
  - Signals are not named in the UI text.

## 8. Surface contracts and acceptance

| Surface | Contract | Acceptance (task) |
| --- | --- | --- |
| Daemon wire | Additive requests and events; capability gate; watcher-only events; `Unknown` for growable enums (K10); `shutdown_server` (K31) | L10-01, L10-02, L10-06, L10-17 |
| Harness API | Minor 14, `Unknown` safe, `owned_processes` capability, no markdown scraping for processes | L10-03, L10-04 |
| Rust and TS SDK | Parity table, schema parity, mock tests | L10-05 |
| TUI | `/processes`; dialog rows fit the width in display cells and never wrap; keyboard only; state as words; no animation | L10-07 to L10-09 |
| `bg` tool | Owner-scoped processes, retain, release and cancel | L10-10 |
| CLI | Works with and without a daemon; `--json`; exit codes | L10-11 |
| Notifications and push | The one process notifier (K44); five human kinds; delivery only to live clients (K29); at-most-once-per-start legacy notice, only for new records; `NeedsInput` push for hot processes; unknown activities ignored (K10) | L10-12 |
| Config UX | `/config` shows `[processes]`; liveness documented | L10-13 |
| Telemetry | Counters only, documented, opt-out honoured; the worker stores each event in `process_supervision_details` and prunes it after 365 days (K32) | L10-14 |
| macOS, Linux | All tests above in `ci.yml` build matrix | each task |
| FreeBSD | `tests/cli_processes.rs`, `owned_processes_tests.rs` and the protocol tests in the FreeBSD 15.1 VM; the `os` field test of L10-14 | L10-11, L10-14 |
| Windows | `tests/cli_processes.rs`, `owned_processes_tests.rs` and the protocol tests run in the executing Windows job from phase 00 (F36) | L10-06, L10-11 |

### 8.1 Accessibility

- Every action has a key, and the footer hint names it, for example `x stop · r retain · u release · Esc back`. No action needs a mouse.
- State is always spelled out (`retained 2h left`, `legacy`, `hot 95%`) next to any glyph, so the text is understandable without color and when read linearly.
- Rows keep one logical row per visual row at any width (AGENTS.md TUI rule). They truncate with `…` by display cells through `truncate_line_with_ellipsis_to_width` and never through `truncate_chars` (E29).
- The CLI is the screen-reader path: plain columns with a header, no ANSI when not on a terminal, and `--json` for tools.

## 9. Header policy and extraction ledger

New files: version-1 header rendered by `scripts/architecture/render_headers.py`. Reusable modules (`owned_processes.rs`, `process_control.rs` in background types, `backend_processes.rs`, `processes.ts`) carry an inbound consuming tree.

| Existing file | Lines | Decision | Owner |
| --- | ---: | --- | --- |
| `crates/jcode-app-core/src/tool/bg.rs` | 1168 | Extract. `bg/input.rs` takes `:16-154`. `bg/format.rs` takes `:156-373`. `bg/select.rs` takes `:375-436`. `bg/wait.rs` takes `:438-525` plus the wait arm `:772-955`. The new `bg/processes.rs`. Tests `:965-1168` move to `bg_tests.rs`. `bg.rs` keeps the Tool impl, at no more than 430 lines. | phase 10 |
| `crates/jcode-protocol/src/wire.rs` | 1120 | Bounded exception. One serde-tagged enum must stay one type. Payloads live in `jcode-background-types`, so this adds 14 lines for the process requests (L10-02) and 6 for `ShutdownServer` (L10-17). Re-review trigger: any variant over 10 lines. | phase 10 |
| `crates/jcode-protocol/src/wire/events.rs` | 1207 | Bounded exception, same reason, adds 22 lines. | phase 10 |
| `crates/jcode-harness-api/src/events.rs` | 689 | Bounded exception, same reason, adds 20 lines; `schema-parity.test.ts` needs the enum in this file (E19). | phase 10 |
| `crates/jcode-app-core/src/server/client_lifecycle.rs` | 3987 | Follow the existing destination (E9). Process requests are a new per-family dispatch module, and only one arm is added. Phase 05 integrates the file (K35) and applies this phase's arm against its extraction; phase 00 G2 renews the bounded exception's `max_lines` and `sha256` before the first change. | application-server |
| `crates/jcode-app-core/src/server/runtime_commands.rs` | 1160 | Touch only: one `#[path]` test module. Exception recorded with the reason "test inclusion only". | phase 10 |
| `crates/jcode-tui/src/tui/dialog.rs` | 1332 | Bounded exception for 14 lines of route, key and truncation plumbing. The page logic lives in `dialog_processes.rs`. | TUI owner |
| `crates/jcode-tui/src/tui/app/state_ui.rs` | 2182 | 4-line route; exception, re-review on the next command added. | TUI owner |
| `crates/jcode-tui/src/tui/app/remote/key_handling.rs` | 2071 | Same as `state_ui.rs`. | TUI owner |
| `crates/jcode-tui/src/tui/app/remote/server_events.rs` | 3499 | 3 lines; handling goes to `app/processes_dialog.rs`. | TUI owner |
| `crates/jcode-tui/src/tui/app.rs` | 2799 | One `mod` line. | TUI owner |
| `crates/jcode-tui/src/tui/info_widget.rs` | 2272 | Field plus `has_content`, 3 lines. | TUI owner |
| `crates/jcode-tui/src/tui/info_widget_swarm_background.rs` | 744 | 4 lines; the row comes from `info_widget_processes.rs`. | TUI owner |
| `crates/jcode-tui/src/tui/session_picker.rs` | 2315 | 3 lines; loading in `process_badge.rs`. | TUI owner |
| `crates/jcode-tui/src/tui/session_picker/render.rs` | 968 | 4 lines; badge text from `process_badge.rs`. | TUI owner |
| `src/cli/args.rs` | 1243 | 2 lines; args live in `src/cli/processes.rs` (`plugin.rs` precedent, E31). | CLI owner |
| `src/cli/dispatch.rs` | 1622 | 1 line. | CLI owner |
| `crates/jcode-sdk/src/client.rs` | 1752 | 1 `mod` line; methods in `client/processes.rs` (`rewind.rs` precedent). | phase 10 |
| `sdk/typescript/src/client.ts` | 1551 | 16 lines of delegating methods, required by the parity reader (E18); logic in `processes.ts`. | phase 10 |
| `sdk/typescript/src/protocol.ts` | 616 | 12 lines of kind lists and the version, required by `schema-parity.test.ts`; types in `processes.ts`. | phase 10 |
| `crates/jcode-harness-api-server/src/translate.rs` | 3474 | 8 lines; logic in `translate/processes.rs`. | phase 10 |
| `crates/jcode-harness-api-server/src/lib.rs` | 967 | 1 capability line. | phase 10 |
| `crates/jcode-telemetry-core/src/lib.rs` | 2723 | 2 lines; event in `process_supervision.rs`. | telemetry owner |
| `telemetry-worker/src/worker.js` | 2506 | About 45 lines: the allowlist line, the insert branch and details helper, the retention entry and the details prune (K32). Bounded exception with the reason "one worker module owns every event's ingest and retention"; re-review trigger: the next event family added. | telemetry owner |
| `crates/jcode-app-core/src/server.rs` | 2192 | 1 line, delivered to phase 05. | phase 05 |

`AGENTS.md` (L10-15) and `src/cli/commands/server_stop.rs` (phase 05's new file, patched by L10-17) are touched without an extraction decision: the first is documentation, and the second is under 500 lines by phase 05's budget.

Files under 500 lines that this phase touches: `entries.rs` (253), `native/tests.rs` (129), `jcode-protocol/src/lib.rs` (161), `session_connections.rs` (105), `requests.rs` (408), `jcode-harness-api/src/lib.rs` (110), `dialog_tasks.rs` (381), `app/tasks_dialog.rs` (258), `app/dialog_actions.rs` (228), `display_summary.rs` (429), `background_progress_tests.rs` (118), `parity.rs` (288), `index.ts` (48), `src/cli/mod.rs` (35). Each gets a header and an ownership record.

## 10. Handoffs and completion gates

Completion gates:
- **U1** is done when L10-01 to L10-05 and L10-17 pass, including the CI parity step at `ci.yml:184` and `npm run check`. Phase 05 S2 depends on U1 (K31).
- **U2** is done when L10-06 to L10-11 pass on macOS and Linux, and `tests/cli_processes.rs` passes on Windows and in the FreeBSD VM.
- **U3** is done when L10-12 to L10-15 pass and L10-16's touched-scope gate is clean.
- F31 is closed at U2. Phase 13 traces it to `tests/cli_processes.rs` and `dialog_processes_tests.rs`.
- F41 is closed at U2 by L10-10. Phase 13 traces it to `bg_cancel_refuses_other_sessions_task` in `bg_tests.rs`.

Handoffs out:
- To phase 03:
  - the `OwnedProcessSummary` field list (section 3.2);
  - `ProcessSupervisor::release(record)`;
  - `ProcessSupervisor::subscribe() -> broadcast::Receiver<ProcessActivity>` behind the `tokio` feature;
  - `ProcessSupervisor::counters() -> ProcessCounters`, monotonic, with the L10-14 field names;
  - the offline ledger `Ledger::open_offline` (settled by K14);
  - a public duration parser;
  - live re-reading of `SupervisorPolicy`;
  - the `display_summary.rs` patch.
- To phase 04: residual records carry `task_id`, and `TaskStatusFile.session_id` follows ownership transfer, so that `background_cancel` (E11) keeps working.
- To phase 05:
  - the one-line `Server::run` start of `process_notifications`;
  - the `client_lifecycle.rs` dispatch arm of L10-06, applied by phase 05 as the file's integrator (K35);
  - `Request::ShutdownServer` and `ServerStopCleanup` (L10-17, U1), and the two `ServerStopReport` fields as a patch to `server_stop.rs` (K31).
- To phase 09: emit `ProcessActivity::Hot`, `RetentionExpired` and `CapReached` on `subscribe()` and build no notifier of its own (K44); fill `hot`, `cpu_percent` and `ports` in the summary.
- To phase 03 and phase 12: discovered legacy processes become `Legacy` records and raise `LegacyDiscovered` at most once per daemon start, only when the pass created a new record (phase 03 section 5.4; the pass runs at every start); phase 12 proves it on upgraded installs.
- To phase 13: the acceptance tests above, plus a soak check that no client disconnects over the stray-line budget while process events flow.
- To phase 14: the changelog text from L10-15, and the runbook.
- To phase 00: the section 9 decisions for `architecture/extraction-decisions.json`, and Windows execution of the listed tests.

README contract changes this phase requested, and their status:
1. Section 3.1 adds `crates/jcode-background-types/src/process_control.rs`, owned by phase 10. `jcode-protocol` and `jcode-harness-api` gain a dependency on `jcode-background-types`, which they lack today (E7). Settled by K37.
2. Section 3.3 adds `release`, `subscribe` and `counters` to the `ProcessSupervisor` API, plus an offline ledger constructor. Settled by section 9.2 and K14 (`Ledger::open_offline`).
3. Section 6 names an integrator for `crates/jcode-app-core/src/server/client_lifecycle.rs`. Settled by K35: phase 05 integrates, and phase 00 G2 renews the extraction decision.
4. `milestone-graph.json` adds O3 to U3's `depends_on`. Settled by section 9.6.

Milestone outputs: the U1, U2 and U3 Produces lines at the top of this file are the single source (K51, phase 11 L11-16).
