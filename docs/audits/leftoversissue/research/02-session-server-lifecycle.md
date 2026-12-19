# Leftovers audit, track 02: session, swarm and server lifecycle

## 1. Scope and baseline

- Repo: `/Users/siavash/Projects/jcode`. Baseline commit `314c250d6759342795fa56bbe8b95acb54931278`, "Merge pull request #19 from SiavZ/merge/harmonization-into-fork", 2026-12-01 12:16 +0200. The main checkout has someone else's uncommitted changes under `tool/policy/` and `extension_runtime/`. None of the files cited below are among them.
- Scope: session states and close paths, swarm spawn and stop, daemon start, reload, shutdown and crash, the existing pid and turn registries, scratch directories, and persistence. The bash tool and the background manager internals belong to a separate track. This report cites them only where a lifecycle path calls into them.
- Method: four read-only sub-agents swept the areas. I then re-read every load-bearing path myself, and I checked `~/.jcode` state, logs and `ps` read-only. I changed no code and signalled no process.
- Marking:
  - **VERIFIED** means I read the cited code, or saw the state or log line, myself.
  - **INFERRED** means a sub-agent reported it and I did not re-read it, or it is a conclusion drawn from the code.
- Unless a path says otherwise, paths are relative to `crates/`.

### Incident evidence gathered on this track (VERIFIED, read-only)

- **Session files.**
  - Workers `session_giraffe_1795877864418_…` and `session_eagle_1795877848976_…` both have `parent_id = session_palmtree_1795803715092_…`, `is_debug = true`, `last_pid = 59566` and `status = Closed`.
  - The coordinator `palmtree` has `status = Active` and `last_pid = 59566`.
  - PID 59566 no longer exists. `~/.jcode/active_pids/session_palmtree_…` now holds 43423, a different `jcode serve` started 2026-12-01 05:56 on an amq-mcp socket.
- **How the workers closed.**
  - giraffe was closed by the idle reaper. The daemon log `~/.jcode/logs/jcode-2026-11-27.log` has `Reaped idle spawned swarm worker session_giraffe_… (idle > 1800s)` at 17:52:55 local time, which is 15:52:55Z and matches its `updated_at`.
  - eagle was removed from the swarm at 16:19:01Z. No "Reaped" line exists for it, so it was probably a coordinator `stop`/`cleanup` (INFERRED).
- **Background-task status files.** `$TMPDIR/jcode-bg-tasks/*.status.json` holds 30 files for the two workers.
  - All are `detached=false` with `owner_pid=59566`.
  - All but one are `completed` within seconds, and the remaining one `failed` with exit code 1.
  - So the task layer recorded every Chrome-launching shell as finished, while Chrome lived on for days.
- **Detached wrappers.** Five `bash -lc eval "$JCODE_RELOAD_DETACH_COMMAND"` wrappers are alive with PPID 1, aged 1d1h to 7d23h.
  - The shared daemon on `/var/folders/…/T/jcode.sock` is PID 48734. It has PPID 1 and has been up 11h58m, so it is a fresh process and not an exec'd one.
  - The wrappers therefore outlived the previous daemon process.
  - `ps eww` shows no environment for these processes on macOS, so env-based attribution (`JCODE_SESSION_ID`) cannot be read back that way.
- **Scratch directory.**
  - `~/.jcode/scratch` has 336 entries.
  - Seven Chrome profiles there hold a `SingletonLock` symlink whose PID is now dead: `chrome-profile`, `chrome-profile3`, `chrome-rea-io`, `chrome-rea3`, `rea-chrome-w3`, `rea-chrome` and `rea-profile`.
  - `scratch-prune.stamp` was last written 2026-12-01 11:08.

## 2. Verified mechanics per question

### Q1. Session lifecycle

**States.** `SessionStatus` has seven variants: `Active` (default), `Closed`, `Crashed{message}`, `Reloaded`, `Compacted`, `RateLimited` and `Error{message}`. Source: `jcode-session-types/src/lib.rs:158-172`. VERIFIED.

**Primitives.**
- `Session::mark_closed` and `mark_crashed` (`jcode-base/src/session.rs:1175-1184`) set the status and call `unregister_active_pid`. VERIFIED.
- `mark_error` (`:1187`) only sets the status. VERIFIED.
- `mark_active` and `mark_active_with_pid` (`:1198-1230`) set `last_pid` and write the `active_pids` and `internal_pids` markers. VERIFIED.
- `Agent::mark_closed` (`jcode-app-core/src/agent.rs:1249`) calls `mark_closed_with_reason` (`:1277-1297`). That function does the following, and nothing else (VERIFIED):
  - finishes concurrency tracking
  - persists the soft-interrupt snapshot
  - calls `session.mark_closed()` and saves when there are messages
  - uploads transcript telemetry and ends the telemetry session
  - fires the user-configurable `session_end` observer hook (`:1300-1311`)
- `Agent::mark_crashed` (`:1313`) mirrors it. VERIFIED.
- `mark_closed_for_replacement` (`:1258`) is used when an Agent adopts another session on resume. VERIFIED.
- `Agent` has no `Drop` impl (grep for `impl Drop for Agent` returned nothing). Dropping an agent cleans nothing. VERIFIED.

**No close path cancels the session's background tasks or kills its processes.** This is VERIFIED for every server path below. The only bulk background kill is the reload path (Q3).

`BackgroundTaskManager` (`jcode-base/src/background.rs:141`, singleton `global()` at `:1855`) stores `session_id` on every `RunningTask` (`background/model.rs:242-246`) and every status file (`model.rs:62`). Its public cancel API is per task id only, `cancel` / `cancel_with_grace` at `background.rs:1472-1480`. No per-session cancel exists. The only per-session query is read-only: `persisted_detached_running_tasks_for_session` (`:1767`). VERIFIED.

**Close paths.**

- **Server, client disconnect.** `cleanup_client_connection` (`jcode-app-core/src/server/client_disconnect_cleanup.rs:114`) is the shared end of TUI, ACP, SDK and gateway connections; all of them go through `handle_client`, which is INFERRED from the sub-agent (`client_lifecycle.rs:3691,3799`). In order, it:
  - returns early when `continue_on_disconnect` is set (`:174-184`). Only transport state is released and the session stays live. This is VERIFIED. SDK mobile clients set it (`jcode-harness-api-server/src/translate.rs:589-596`, INFERRED).
  - keeps an empty, unsaved session for a 30 s reconnect grace (`:186-257`). VERIFIED.
  - aborts the processing `JoinHandle` (`:265-266`). This drops the in-flight tool future; whether that kills a running foreground bash depends on the bash track's kill-on-drop handling (INFERRED).
  - calls `remove_session_entry` (`:270`) and then `mark_closed` or `mark_crashed` (`:284-298`).
  - starts final memory extraction, updates and removes the swarm member, and calls `remove_session_from_swarm` (`:397`).
  - drops subscriptions and file-touch state, removes the shutdown signal, and calls `remove_background_tool_signal` (`:420`).
  - `remove_background_tool_signal` (`server/state.rs:74-81`) only removes two map entries: `SESSION_PROVIDERS` and the Ctrl+B "move to background" signal. It does not touch background tasks. VERIFIED.
- **`remove_session_entry`** (`server.rs:191-202`) cancels the session's turn (`swarm::cancel_session_turn`), removes the agent from the map, unregisters the active pid and drops the per-session env. VERIFIED. Its callers are:
  - disconnect cleanup
  - `handle_comm_stop`
  - the idle reaper
  - `debug_session_admin.rs:115` (`destroy_session:`)

  The `client_session.rs` paths use a separate function, `remove_detached_source_if_unclaimed` (`client_session.rs:1194`). VERIFIED.
- **`/clear`, resume and detached-source retirement** (`client_session.rs:232`, `:1154`, `:1783`): `mark_closed` on the old session if no other client claims it. On resume the server renames per-session state from the old id to the new id (`:1784-1790`, `state.rs:57`). No process cleanup. VERIFIED.
- **Idle hibernation** (`server/idle_hibernation.rs` → `agent/idle_hibernation.rs`) frees caches only and does not end sessions (INFERRED, sub-agent). There is no idle eviction of sessions.
- **Swarm stop and the idle reaper:** see Q2.
- **Headless `jcode run`** runs in-process (`src/cli/dispatch.rs:296`, INFERRED). `run_single_message_with_agent` calls `agent.mark_closed()` (`src/cli/commands.rs:2784`, and `:2708` on a failed restore). VERIFIED. Its processes die only if the process exit kills them. Bash children are setsid'd, so they survive that exit (INFERRED).
- **Ambient and schedule** call `agent.mark_closed()` after a cycle or delivery (`ambient/runner_cycle.rs:132,153,175`; `ambient/runner_delivery.rs:94,160`). VERIFIED. The sub-agent reports that a `?` early return on error skips the close, leaving the session `Active` (INFERRED).
- **Overnight:** `overnight.rs` contains no `mark_closed` or `mark_crashed` call (VERIFIED by grep). The coordinator session stays `Active` until a crash scan relabels it. Completion only updates the manifest (`mark_completed`, INFERRED).
- **TUI client:**
  - The panic hook and termination-signal handler load the session from disk and `mark_crashed` it (`src/cli/terminal.rs:200`, `:218`). VERIFIED.
  - The quit paths are `handle_quit_request` (`jcode-tui/src/tui/app/conversation_state.rs:588-604`) and `/quit` in remote mode (`remote/key_handling.rs:566-575`). Both are INFERRED from the sub-agent. In remote mode the server closes the session through disconnect cleanup.
- **ACP** `session/close` → `handle_session_close` (`src/cli/acp/session_endpoints.rs:213`) cancels and then drops the session socket, which ends in server disconnect cleanup. INFERRED.
- **SDK.** `detach_session` sends `prepare_disconnect`, which does not close the session. `JcodeClient::drop` (`jcode-sdk/src/client.rs:381`) closes the transport, which leads to disconnect cleanup. The protocol field `crash_on_disconnect` is ignored by the server (`client_lifecycle.rs:1679`). All INFERRED.
- **Crash relabel after the fact.**
  - `find_crashed_via_pid_files` (`jcode-base/src/session/crash.rs:318-394`) marks sessions whose `active_pids` PID is dead as `Crashed` when a `streaming_pids` marker exists, otherwise as `Closed`.
  - Its callers are client-side only: `restart_snapshot.rs:83` and the startup hint at `src/cli/terminal.rs:235`.
  - The daemon never runs it. It only prunes markers carrying its own PID (`server.rs:2050`).
  - All three points VERIFIED.

### Q2. Swarm

- **Spawn.** The `swarm` tool is `CommunicateTool` (`tool/communicate.rs`); its `spawn` action sends `Request::CommSpawn`. INFERRED from the sub-agent (`communicate.rs:631`, `:1200-1265`).
  - The server calls `handle_comm_spawn` → `spawn_swarm_agent` (`server/comm_session.rs:676`, `:377`), INFERRED.
  - **Headless and Inline workers run in-process in the shared daemon** (`comm_session.rs:455-460`, VERIFIED), created by `create_headless_session` (`server/headless.rs:37`).
  - Visible and Auto modes open a terminal window running `jcode --resume`, with the env vars `JCODE_SPAWN_SWARM_ID` and `JCODE_SPAWN_COORDINATOR_SESSION_ID` (INFERRED).
  - In the incident, the workers were in-daemon headless workers (`is_debug=true`, `last_pid` = daemon PID). VERIFIED from the session JSON.
- **Parent records.**
  - `Session.parent_id` (`jcode-base/src/session.rs:85`, VERIFIED) is set for headless workers. The incident workers carry the coordinator's id.
  - The swarm member field `report_back_to_session_id` is in memory as `SwarmMember` and durable as `SwarmMemberRecord` (`jcode-swarm-core/src/lib.rs:204-219`, VERIFIED). It is persisted to `~/.jcode/state/swarm/<swarm_id>.json` together with `coordinator_session_id` (INFERRED, `swarm_persistence.rs:113,152`).
  - No coordinator-to-workers list is stored. Descendants are derived with `swarm_descendants` (`server/swarm.rs:80`). VERIFIED.
- **Stop.** `handle_comm_stop` (`comm_session.rs:841`), VERIFIED:
  - It sends `SessionCloseRequested` and calls `cancel_active_turns` (`:947`).
  - It then calls `remove_session_entry` (`:949`), drops the interrupt queue and `remove_background_tool_signal`, and calls `mark_closed`.
  - If the agent lock is busy, it loads the session from disk instead, marks it Closed and calls `save_prepared` (`:976-985`).
  - Last, it calls `remove_session_from_swarm` (`:1010`).
  - It cancels no background tasks and kills no processes.
- **Idle reaper.** `reap_idle_spawned_workers` (`server.rs:301-380`) handles spawned non-coordinator members that are `ready` or terminal and have been idle past `JCODE_SWARM_IDLE_WORKER_REAP_SECS` (`server/swarm.rs:477`; default 1800 s per the incident log). VERIFIED.
  - It sends `SessionCloseRequested` and calls `remove_session_entry`, then calls `mark_closed` only if `try_lock` succeeds (`:350-355`). On a busy lock the Closed status is never persisted.
  - It kills nothing. This is the path that closed giraffe.
- **Worker finishes a task.** The member status changes to `ready` or `failed` (`server/live_turn.rs:448-500`, INFERRED). The session stays live until the reaper or a stop.
- **Coordinator interrupted.** `cancel_spawned_descendant_turns` (`server/swarm.rs:119`) cancels the running turns of descendants. Idle workers and their processes are untouched. VERIFIED (signature); call site INFERRED (`client_processing.rs:637`).
- **Coordinator leaves.** `remove_session_from_swarm` (`server/swarm.rs:1307`) moves the departing member's children to a live grandparent or the coordinator, or leaves their edge dangling (`:1429-1477`). The children are not stopped. VERIFIED.
- **After a restart.** The swarm JSON is reloaded, `running` members become `crashed` (`swarm_persistence.rs:385-400`, VERIFIED), and headless members with a pending reload intent are restored (`headless_recovery.rs:9`, INFERRED).
- **Usable ownership record:** yes, but partial. Each worker's `Session.parent_id` (durable, in the session JSON) and `report_back_to_session_id` (durable, in the swarm JSON) give child-to-parent edges a cleanup could walk. Neither record holds the OS processes a worker started.

### Q3. Server lifecycle

- **Start.**
  - `Command::Serve` (`src/cli/dispatch.rs:133`) → `Server::new_with_name` (`server.rs:636`), which loads persisted swarm state (INFERRED, `:674`).
  - `Server::run` (`server.rs:1970`) then (VERIFIED):
    - calls `inherited_children::start()` (`:1986`). This SIGKILLs leftover MCP children after an exec (`jcode-base/src/inherited_children.rs`, INFERRED for details).
    - starts the 6-hourly `jcode-disk-cleanup` thread (`:2017-2030`).
    - runs reload-recovery GC (`:2031`).
    - prunes this PID's `active_pids` markers (`:2050`).
  - `spawn_background_tasks` (`:855`) runs `reconcile_orphaned_tasks` (`:884`; body at `background.rs:427-450`). This finalizes non-detached `Running` status files from a dead owner. It does not kill anything and skips detached tasks. VERIFIED.
- **Reload** (`server/reload.rs`):
  - It writes the reload marker and the `~/.jcode/reload-recovery/<session>.json` intents, then calls `graceful_shutdown_sessions` (bounded wait, INFERRED).
  - It calls `abort_live_tasks_for_reload()` (`reload.rs:217`; `background.rs:1660-1700`). This drains **all** in-process background tasks, aborts them so their kill-on-drop children die, and writes `Failed` status. VERIFIED.
  - It then execs `<binary> serve --socket` in place (`reload.rs:255-272`, VERIFIED), so the PID is kept.
  - Self-dev writes `~/.jcode/reload-context-<session>.json` (`tool/selfdev/reload.rs`), and every step is traced to `~/.jcode/reload-traces/<id>.jsonl` (INFERRED).
  - Sessions are not closed by a reload. Clients reconnect, and headless workers are restored.
- **What survives a reload:**
  - Every process outside the daemon's in-process task futures.
  - In particular, every setsid'd bash child that already finished its shell, such as Chrome left behind by `&`.
  - The detached `JCODE_RELOAD_DETACH_COMMAND` wrappers. `build_detached_shell_wrapper` is at `tool/bash.rs:749-758` and `spawn_detached` (which calls `setsid`) at `jcode-base/src/platform.rs:409-420`; both VERIFIED. The wrappers are recorded as detached tasks so the next process can settle them by pid liveness (INFERRED, `bash.rs:1229-1262`).
  - Nothing is "re-adopted" except detached task status files (read for reminders) and swarm and headless state. No process ownership is re-adopted.
- **Packaged upgrade.** `runtime_upgrade.rs:213` refuses to run while turns or background tools are active, then execs (INFERRED).
- **Restart snapshot.** `~/.jcode/restart-snapshot.json` is written by `jcode restart save`, and a plain `jcode` launch reopens terminal windows from it (`restart_snapshot.rs`, `src/cli/commands/restart.rs`). The daemon does not read it. INFERRED.
- **Graceful shutdown.**
  - SIGTERM is the only signal the daemon handles (`server.rs:910-922`). It unregisters the server, drains session saves (`server/lifecycle.rs:17`) and calls `process::exit(0)`. It does not close sessions, cancel tasks or kill children. VERIFIED.
  - The shared daemon's idle exit after 300 s with no clients (`server.rs:552`, `:1484-1490`) does the same minus the drain. VERIFIED.
  - The temporary server exits when its owner PID dies (`lifecycle.rs:152-229`, INFERRED).
  - `jcode server stop --force` signals the daemon's process group (INFERRED, `src/cli/commands.rs:2507-2610`). Setsid'd children are in other groups, so they are not reached.
- **Crash.** There are no daemon-side hooks. A dead daemon leaves `active_pids` markers that are relabelled only by a later client-side crash scan (Q1). Its children reparent to launchd (PID 1). The live wrappers with PPID 1 and an uptime longer than the current daemon's show this. VERIFIED.

### Q4. Existing pid and process bookkeeping

| Store | What it tracks | Writers / readers | Lifetime | Reusable as a process ledger? |
|---|---|---|---|---|
| `jcode-storage/src/active_pids.rs` (`~/.jcode/active_pids/<sid>`) | The owner PID of a session; in server mode this is the daemon PID. | Written by `register_active_pid` (`:60`) from `Session::mark_active*`. Removed by `unregister_active_pid` (`:68`) from `mark_closed`/`mark_crashed`/`remove_session_entry`. Pruned by `prune_active_pids_owned_by` (`:89`). Read by `crash.rs`, presence UIs and others (INFERRED list). | Durable files. | No. It holds one owner PID per session, not the session's children. The layout (`~/.jcode/<dir>/<sid>`) can be copied. VERIFIED. |
| `streaming_pids` (`active_pids.rs:28,126-146`) | Turn-in-progress marker (pid, mtime = turn start), RAII `StreamingGuard`. | Turn loops (INFERRED). Read by `crash.rs` to choose Crashed or Closed. | Durable files. | No. |
| `internal_pids` (`active_pids.rs:37-57`) | Flag for debug and child sessions, to hide them from presence UIs. | `Session::sync_internal_presence_flag`. | Durable files. | No. |
| `jcode-app-core/src/session_active_pids.rs` | A duplicate of storage helpers. | **Dead code.** No `mod` declaration and no reference anywhere in `crates/` or `src/` (grep). | Not compiled. | No. Delete candidate. VERIFIED. |
| `jcode-base/src/session/crash.rs` | No store of its own. Scans `active_pids` plus `streaming_pids`, and rebuilds recovery sessions. | Client-side callers only (`restart_snapshot.rs:83`, `src/cli/terminal.rs:235`). | n/a | No, but it is the natural place to reconcile a ledger after a crash. VERIFIED. |
| `running_tool_registry.rs` | session → current tool call (`call_id`, name), in memory. | `agent/turn_streaming_mpsc.rs:1867`; read by the swarm watchdog and client processing (INFERRED). | Process memory. | No. It holds no PIDs. |
| `turn_cancel_registry.rs` | session → cancel signals of running turns, with rename support. | Used by `cancel_session_turn` / `cancel_active_turns` (`server/swarm.rs:104`) and `has_active_turn`. | Process memory. | No PIDs. Its rename handling is a model to copy. |
| `wait_registry.rs` | session → waits (`bg` wait), with a notifier. | `tool/bg.rs` writes; swarm reads (INFERRED). | Process memory. | No. |
| `BackgroundTaskManager` + `TaskStatusFile` (`background/model.rs:57-92`, dir `temp_dir()/jcode-bg-tasks` per `model.rs:23`) | Per task: `session_id`, `pid`, `owner_pid`, `owner_instance`, `detached`, `status`. | The bash and `bg` tools write; `bg` and reload read. | Status files in the OS temp dir, which the OS can purge. The in-memory map dies with the process. | Closest existing schema. But it records the **shell**, not its descendants, and marks the task `completed` when the shell exits even though children live on (incident: 30 such files). VERIFIED. |
| `ToolHandoff.pids` / `HandoffProcess` (`background.rs:36-58`) | Process groups of a running tool call. | bash tool. | Memory; the entry is forgotten on drop. | Hook point for recording a pgid; the bash track owns it. |
| `session_env.rs` | Per-session env overrides for tool subprocesses. Holds credentials, never persisted (`:1-5`). | `remove_session_entry` clears it. | Memory. | No. However, the bash tool exports `JCODE_SESSION_ID` to every child (`tool/bash.rs:980,1149,1320`, VERIFIED), which tags descendants. On macOS the env of other processes is not readable through `ps eww` (observed), so this tag cannot drive discovery there without `sysctl KERN_PROCARGS2` (INFERRED). |

### Q5. Scratch directories

- **Shared, not per session.** VERIFIED.
  - `tool_scratch_dir()` (`tool/bash.rs:619-631`) takes no session argument. It returns `$JCODE_SCRATCH_DIR` from the jcode process's own env, or `~/.jcode/scratch`.
  - `configure_tool_env` (`:666-670`) sets `TMPDIR` and `JCODE_SCRATCH_DIR` on every child to that one directory.
  - In the incident, every worker therefore wrote Chrome profiles into the same `~/.jcode/scratch/<name>`.
- **Prune policy** (`jcode-base/src/scratch_maintenance.rs`, VERIFIED):
  - It removes top-level entries of the **default** directory when nothing beneath them changed within `JCODE_SCRATCH_RETENTION_DAYS` (default 7; `0` disables pruning). Source: `:17-41`.
  - Freshness is a recursive mtime walk that does not follow symlinks (`:138-157`).
  - It runs at most once a day machine-wide via `~/.jcode/scratch-prune.stamp` (`:23-26,83`), driven by the daemon thread (`server.rs:2017-2030`).
  - There is no size cap and no ownership by session.
- **Live-use safety:**
  - The only "in use" check is `busy_process_dirs()`, which reads `/proc/*/cwd` on Linux only. On macOS it returns an empty list (`:160-181`), so nothing in scratch counts as busy.
  - It never looks at open files, `SingletonLock` or PIDs.
  - A **running** Chrome keeps touching its profile, so its mtime stays fresh and pruning is unlikely while it runs (INFERRED).
  - An idle but alive process, or a profile in use by a process whose files have not changed for 7 days, can be deleted from under it on macOS.
  - Pruning also never frees a stale `SingletonLock` from a dead owner (the seven dead locks above). Chrome itself handles a stale lock from a dead PID on the same host (INFERRED).

### Q6. Persistence

- **Session transcript:** `~/.jcode/sessions/<id>.json` plus `<id>.journal.jsonl`, written by `Session::save*` (`jcode-base/src/session/persistence.rs`, `session/storage_paths.rs`). Fields relevant here: `status`, `last_pid`, `parent_id`. No child-process field exists. VERIFIED (struct fields at `session.rs:84-176`, plus the incident JSON keys).
- **Metadata index:** `~/.jcode/session-metadata-v1.sqlite3` (`jcode-base/src/recent_session_index.rs:64`).
  - It has the table `recent_sessions` (`:87`) and uses WAL with one shared connection.
  - Additive column migrations already exist; `upsert_session` is at `:162`.
  - `jcode-harness-api-server/src/translate.rs` opens the same file with its own DDL (INFERRED).
  - VERIFIED for the open and the table.
- **Swarm state:** `~/.jcode/state/swarm/<swarm_id>.json` (57 files present). Reload recovery: `~/.jcode/reload-recovery/`. Background tasks: OS temp dir.
- **Right home for a durable process ledger:**
  - Something under `~/.jcode/`, not `temp_dir()`, written atomically, and keyed by session id with the owning daemon's `owner_pid` and `owner_instance`. Those two fields exist today on `TaskStatusFile`, so liveness can be judged after a crash.
  - Two options fit existing patterns:
    - (a) one file per session, the `active_pids` layout, for example `~/.jcode/session_procs/<sid>.json`;
    - (b) a new table in `session-metadata-v1.sqlite3`, using its migration pattern.
  - Option (a) matches how the crash scan already works (directory scan, no DB needed in the client) and survives SQLite lock contention. This is INFERRED and is a recommendation, not existing support.

### Q7. Files cited: line counts and `//!` header

| File | Lines | `//!` header |
|---|---|---|
| jcode-session-types/src/lib.rs | 1170 | no |
| jcode-base/src/session.rs | 1828 | yes |
| jcode-base/src/session/crash.rs | 737 | no |
| jcode-base/src/session/persistence.rs | 1093 | no |
| jcode-base/src/session/storage_paths.rs | 49 | no |
| jcode-base/src/recent_session_index.rs | 454 | yes |
| jcode-base/src/background.rs | 1863 | yes |
| jcode-base/src/background/model.rs | 287 | no |
| jcode-base/src/scratch_maintenance.rs | 276 | yes |
| jcode-base/src/inherited_children.rs | 196 | yes |
| jcode-base/src/platform.rs | 522 | no |
| jcode-storage/src/active_pids.rs | 550 | yes |
| jcode-storage/src/lib.rs | 858 | no |
| jcode-app-core/src/session_active_pids.rs | 47 | no (dead) |
| jcode-app-core/src/running_tool_registry.rs | 96 | yes |
| jcode-app-core/src/turn_cancel_registry.rs | 331 | yes |
| jcode-app-core/src/wait_registry.rs | 161 | yes |
| jcode-app-core/src/session_env.rs | 252 | yes |
| jcode-app-core/src/agent.rs | 1413 | no |
| jcode-app-core/src/agent/idle_hibernation.rs | 379 | no |
| jcode-app-core/src/server.rs | 2192 | no |
| jcode-app-core/src/server/client_disconnect_cleanup.rs | 513 | no |
| jcode-app-core/src/server/client_lifecycle.rs | 3987 | yes |
| jcode-app-core/src/server/client_session.rs | 2074 | no |
| jcode-app-core/src/server/comm_session.rs | 1256 | no |
| jcode-app-core/src/server/headless.rs | 414 | no |
| jcode-app-core/src/server/headless_recovery.rs | 385 | yes |
| jcode-app-core/src/server/swarm.rs | 2303 | no |
| jcode-app-core/src/server/swarm_persistence.rs | 762 | no |
| jcode-app-core/src/server/swarm_watchdog.rs | 276 | not checked |
| jcode-app-core/src/server/state.rs | 1144 | no |
| jcode-app-core/src/server/reload.rs | 680 | no |
| jcode-app-core/src/server/reload_recovery.rs | 690 | no |
| jcode-app-core/src/server/reload_trace.rs | 219 | no |
| jcode-app-core/src/server/lifecycle.rs | 376 | no |
| jcode-app-core/src/server/live_turn.rs | 921 | yes |
| jcode-app-core/src/server/idle_hibernation.rs | 304 | yes |
| jcode-app-core/src/server/debug_session_admin.rs | 223 | no |
| jcode-app-core/src/server/runtime_upgrade.rs | 391 | yes |
| jcode-app-core/src/tool/communicate.rs | 1791 | no |
| jcode-app-core/src/tool/bash.rs | 1486 | no |
| jcode-app-core/src/tool/selfdev/reload.rs | 580 | no |
| jcode-app-core/src/restart_snapshot.rs | 241 | no |
| jcode-app-core/src/overnight.rs | 1276 | no |
| jcode-app-core/src/ambient/runner_cycle.rs | 250 | yes |
| jcode-app-core/src/ambient/runner_delivery.rs | 298 | yes |
| jcode-swarm-core/src/lib.rs | 764 | no |
| jcode-harness-api-server/src/translate.rs | 3474 | yes |
| jcode-sdk/src/client.rs | 1752 | yes |
| src/cli/commands.rs | 3482 | no |
| src/cli/terminal.rs | 1027 | no |
| src/cli/dispatch.rs | 1622 | no |
| src/cli/commands/restart.rs | 258 | no |
| src/cli/acp/session_endpoints.rs | 234 | yes |
| jcode-tui/src/tui/app/conversation_state.rs | 980 | no |

How the header was checked: the first line, and a search for any `//!` line. "no" means the file has no `//!` line at all.

## 3. Lifecycle events table

| Event | Function `path:line` | Current cleanup | Missing for owned processes |
|---|---|---|---|
| Client disconnect (TUI, ACP, SDK, gateway) | `cleanup_client_connection` `server/client_disconnect_cleanup.rs:114` | Aborts the processing task, `remove_session_entry`, mark Closed/Crashed, swarm removal, signal and queue removal. | No per-session cancel of bg tasks, no kill of live descendants. `continue_on_disconnect` (`:174`) intentionally keeps the session alive. |
| Coordinator `stop` / `cleanup` of a worker | `handle_comm_stop` `server/comm_session.rs:841` | Close request, `cancel_active_turns`, `remove_session_entry`, mark Closed (or disk fallback `:976`), swarm removal. | Same as above. Likely eagle's path. |
| Idle spawned-worker reap | `reap_idle_spawned_workers` `server.rs:301` | Close request, `remove_session_entry`, `mark_closed` only on `try_lock`. | Same. Busy-lock status not persisted. **Incident path for giraffe.** |
| Worker task completes | `complete_live_turn` `server/live_turn.rs:448` (INFERRED) | Member status `ready`/`failed`. | Nothing ends; processes keep running until reap. |
| Coordinator interrupted | `cancel_spawned_descendant_turns` `server/swarm.rs:119` | Cancels descendants' running turns. | Idle descendants and their processes untouched. |
| Coordinator leaves | `remove_session_from_swarm` `server/swarm.rs:1307` | Reparents children (`:1429-1477`). | Workers not stopped; their processes not killed. |
| `/clear`, resume, retire detached source | `client_session.rs:232`, `:1154`, `:1783` | `mark_closed` on the old session; resume renames per-session maps. | Ledger must follow the rename (resume) and decide what `/clear` means. |
| Debug `destroy_session:` | `server/debug_session_admin.rs:115-120` | `remove_session_entry`, `mark_closed`. | Same. |
| Headless `jcode run` | `run_single_message_with_agent` `src/cli/commands.rs:2784` | `mark_closed`, then process exit. | Setsid'd children outlive the exit. |
| Ambient / schedule cycle | `ambient/runner_cycle.rs:132,153,175`; `runner_delivery.rs:94,160` | `mark_closed` (skipped on early `?` error, INFERRED). | Same. |
| Overnight run end | `overnight.rs` (no close call) | Manifest update only. | Session never closed, so no hook would fire. |
| TUI panic / termination signal | `src/cli/terminal.rs:200`, `:218` | Load from disk, `mark_crashed`. | In remote mode the server agent is cleaned up by disconnect cleanup; in local mode, nothing. |
| Server reload (exec) | `await_reload_signal` → `abort_live_tasks_for_reload` `server/reload.rs:217`, `background.rs:1660` | All in-process task futures aborted (kill-on-drop), status Failed; sessions survive. | Finished-shell descendants and detached wrappers survive (by design for wrappers). |
| Packaged upgrade | `runtime_upgrade.rs:213` (INFERRED) | Refuses while work active; exec. | Same as reload. |
| SIGTERM / `server stop` | `server.rs:910-922`; `src/cli/commands.rs:2507` (INFERRED) | Unregister, drain saves, exit. | Sessions not closed, nothing killed, no ledger flush. |
| Idle daemon exit | `server.rs:1484-1490` | Unregister, exit. | Same. |
| Daemon crash / SIGKILL | none | Markers left behind; children reparent to PID 1. | Needs startup reconciliation against a durable ledger. |
| Daemon startup | `Server::run` `server.rs:1970` (`:1986`, `:2031`, `:2050`); `reconcile_orphaned_tasks` `server.rs:884` | Kills inherited MCP children, prunes own markers, finalizes orphaned task statuses. | No sweep of processes owned by sessions that are Closed or whose owner daemon is dead. |
| Client-side crash scan | `find_crashed_via_pid_files` `session/crash.rs:318` | Relabels dead-owner sessions Crashed or Closed. | Not run by the daemon; no process sweep. |
| Scratch prune | `prune_stale_scratch` `scratch_maintenance.rs:48` | Age-based delete. | No liveness check on macOS; no ownership. |

## 4. Recommended hook points and reusable infrastructure

1. **One server-side "session ended" choke point.** `remove_session_entry` (`server.rs:191`) is already called by disconnect cleanup, `stop`, the reaper and debug destroy. It already does per-session teardown: it cancels the turn, unregisters the pid and drops the session env. A per-session process cleanup belongs next to those calls.
   - It must also be wired into `remove_detached_source_if_unclaimed` (`client_session.rs:1194`), which removes sessions without going through it.
   - Placing it in `Agent::mark_closed_with_reason` instead would miss the paths that close a session from disk (`comm_session.rs:976`, `terminal.rs:218`, the crash scan) and the reaper's busy-lock branch. It would also fire on `mark_closed_for_replacement`.
2. **Per-session cancel in `BackgroundTaskManager`.**
   - `RunningTask` already stores `session_id` (`background/model.rs:246`), and `cancel_with_grace` (`background.rs:1479`) already kills process groups.
   - A `cancel_session(session_id)` that filters the map and reuses `cancel_with_grace` plus `terminate_detached_groups` (`:1597`) is a small addition. The bash track owns the internals.
3. **Durable per-session process ledger.**
   - Reuse the `TaskStatusFile` atomic-write pattern (`background.rs:69-90`) and its `owner_pid`/`owner_instance` liveness fields, but store the ledger under `~/.jcode/`.
   - Record pgid or sid, the leader pid with its start time (against PID reuse) and the session id at spawn (`bash.rs` setsid point `:652-662`, `HandoffProcess`).
   - Do not reuse `active_pids`: its semantics are one owner per session.
4. **Startup reconciliation** in `Server::run` beside `prune_active_pids_owned_by` (`server.rs:2050`) and `reconcile_orphaned_tasks` (`:884`). For every ledger entry, kill the entry if its session is `Closed` or `Crashed`, or if its owner daemon instance is gone and the session is not being restored. `inherited_children::start()` (`:1986`) is a precedent for killing leftovers at startup.
5. **SIGTERM and idle-exit handlers** (`server.rs:916`, `:1484`). Flush the ledger and terminate owned groups, except intentionally detached ones (see constraints).
6. **Swarm ownership.** Walk `swarm_descendants` (`server/swarm.rs:80`) or `Session.parent_id` when a coordinator ends, if the policy says workers die with their coordinator. Today, by design, they are reparented, not stopped.
7. **Session id tag.** `JCODE_SESSION_ID` is already exported to every bash child (`bash.rs:980,1149,1320`). It helps on Linux (`/proc/<pid>/environ`) but is not readable through `ps` on macOS, so the ledger must not depend on it.
8. **Scratch.**
   - Scope paths per session, for example `~/.jcode/scratch/<session_id>/`, by giving `tool_scratch_dir()` the `ToolContext` session id.
   - Before pruning, consult the ledger rather than Linux-only `/proc` (`scratch_maintenance.rs:160-181`).
   - Make the busy check cross-platform, for example through the ledger, or through `libproc` cwd queries on macOS (INFERRED approach).

## 5. Constraints

- **Reload persistence is deliberate.** The detached wrapper exists so a foreground bash survives a self-dev reload (`bash.rs:749-758`, `spawn_detached`), and the next process settles it by pid. Process cleanup on reload must exclude these, and must kill only on a real session end. The ledger must survive an `exec` (same PID, new `owner_instance`) as well as a fresh daemon (new PID).
- **Sessions outlive reloads and reconnects.** Disconnect with `continue_on_disconnect` keeps a session alive. Resume renames session ids (`client_session.rs:1783-1790`, `state.rs:57`), so the ledger key must be renamed too, as `turn_cancel_registry` and `BACKGROUND_TOOL_SIGNALS` already are.
- **Swarm semantics.**
  - Workers are reparented, not killed, when a coordinator leaves (`swarm.rs:1429-1477`).
  - Idle workers are reaped only after 30 minutes. A coordinator may also still be Active days later (palmtree).
  - Killing processes "when the coordinator closes" would change today's policy. Killing them "when the worker session ends" fits it.
- **Intentional long-lived servers.** Users and agents start dev servers on purpose (`bg`, trailing `&`, `nohup`). A blanket kill at session end would break workflows that hand a server to a later session or to the user. An opt-out is needed, for example an explicit "detach/keep" flag recorded in the ledger. This is a product decision.
- **Multi-client sessions.** Several clients can attach to one server session. Disconnect cleanup kills nothing while the session survives in the map or under `continue_on_disconnect`. Process cleanup must key on the session ending, not on a client leaving.
- **macOS.** There is no `/proc`, no `PR_SET_PDEATHSIG` and no `PR_SET_CHILD_SUBREAPER` (Linux `prctl(2)`, https://man7.org/linux/man-pages/man2/prctl.2.html, background knowledge, not fetched this session). Descendants that call `setsid` again or double-fork escape a pgid kill. A durable ledger plus process-tree walking at spawn time is needed for completeness. The bash track owns the details.
- **Shared daemon.** In server mode every session's `last_pid` and `active_pids` entry is the daemon PID (`active_pids.rs:4-7`, INFERRED). Owner liveness therefore says nothing about an individual session.

## 6. Open questions

1. How was eagle closed? It was removed from the swarm at 16:19:01Z without a reap log line. Most likely a coordinator `stop`/`cleanup`, but no explicit log of `handle_comm_stop` was found.
2. Why do three of the five surviving detached wrappers have a pgid different from their own pid (8554/8512, 52315/52311, 85637/85626)? `spawn_detached` calls `setsid`, so pid should equal pgid. They may be nested invocations. This question is for the bash track.
3. Does aborting the processing task or cancelling a turn kill a running foreground bash process group, or only drop the future? (Bash track.)
4. Does a visible (terminal-window) swarm worker run its agent in the daemon or in its own process? This matters for which PID owns its children.
5. Should workers' processes die when the coordinator ends, or only when the worker session ends? Product policy.
6. Which processes count as intentionally persistent (dev servers via `bg`, `nohup`)? How should the user opt out of cleanup?
7. `overnight.rs` never closes its coordinator session, and ambient early-error returns skip `mark_closed`. Should these be fixed as part of the same hook, since otherwise the session-end trigger never fires?
8. `crash_on_disconnect` is accepted by the protocol but ignored (`client_lifecycle.rs:1679`, INFERRED). Is that intended?
9. The palmtree coordinator now has an `active_pids` marker pointing at PID 43423, a different daemon on an amq-mcp socket. How did a second daemon adopt it? This was not traced.
10. Can scratch pruning delete a profile used by a live but idle process on macOS? The mechanism allows it; it has not been observed.
