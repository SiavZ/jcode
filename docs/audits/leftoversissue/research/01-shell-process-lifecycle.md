# 01: Shell process lifecycle in the bash tool and the background task manager

Track of the "leftovers" audit: processes started by agent sessions outlive their session. This is an evidence report only. It holds no fix plan and changes no code.

## 1. Scope and baseline

- Repo: `/Users/siavash/Projects/jcode`. Baseline commit is `314c250d6759342795fa56bbe8b95acb54931278` (HEAD).
- The running stable daemon resolves to `~/.jcode/builds/versions/314c250d67-…/jcode`, so the daemon runs this commit.
- The main checkout has unrelated uncommitted changes under `tool/policy/` and `extension_runtime/`. None of them touch the files traced here.
- Method:
  - Three sub-agents (two `coder`, one `helper`) read, in parallel: `background.rs`; the other shell tools plus `platform.rs`; and the test inventory.
  - I then re-read every load-bearing path myself. That covers `bash.rs` 860-1435, `background.rs` 37-138, 350-520, 1030-1100, 1470-1720, `platform.rs` 285-483, `agent/tool_handoff.rs`, `turn_streaming_mpsc.rs` 1825-2060, `server/reload.rs` 190-240 and 496-600, `server.rs` 185-202, 875-925 and 1478-1492, `swarm_turn_cancel.rs`, `swarm.rs` 255-290, and `comm_control_assigned.rs` 262-270.
- Experiments:
  - One local experiment (section 2.1.6). It killed every process it started.
  - Read-only `ps` and status-file inspection of the live machine (section 2.3.4).
  - No daemon was started or signalled, and `~/.jcode` was not read.
- Online reference: tokio `Command::kill_on_drop`, https://docs.rs/tokio/latest/tokio/process/struct.Command.html#method.kill_on_drop. On drop, tokio calls `Child::start_kill`, which sends SIGKILL to the child pid only, and then reaps it in the background on a best-effort basis. It never targets the process group.

Every claim below is marked VERIFIED (I read the path end to end) or INFERRED.

## 2. Verified mechanics

### 2.0 Which bash path runs when

- `BashTool::execute` (`bash.rs:871`):
  1. Runs the destructive gate (`:876`) and cargo wrapping (`:885`).
  2. If `run_in_background` is set, calls `execute_background` (`:890-891`).
  3. Otherwise applies the browser-command rewrite (`:898-909`) and calls `execute_foreground` (`:913`).

  VERIFIED.
- `execute_foreground` (`:961`) branches on `supports_reload_persistence(ctx)` (`:967`, Unix only). That function is true when all of these hold (`:1124-1130`):
  - `execution_mode == AgentTurn`
  - `stdin_request_tx` is None
  - `graceful_shutdown_signal` is Some

  VERIFIED.
- Server agent turns always set `graceful_shutdown_signal: Some(...)`: `turn_streaming_mpsc.rs:1226,1818`, `turn_loops.rs:920,1458`, `turn_execution.rs:1403`. VERIFIED by grep.
  - So **every foreground bash call from a server agent session, swarm workers included, takes the reload-persistable path** (`execute_reload_persistable_foreground`, `:1133`).
  - The plain tokio path (`:973-1120`) runs only where the signal is None: TUI-local turns (`jcode-tui/src/tui/app/turn.rs:1167,1463`), manual subagents (`commands_manual_subagent.rs:69`), the remote_exec worker (`remote_exec.rs:405`) and tests.
- Every agent-turn tool call runs inside `runtime_activity::spawn_session(... handoff.scope(registry.execute(...)))`, a separate tokio task (`turn_streaming_mpsc.rs:1841-1853`, `tool_handoff.rs:60-65`).
  - The default `tools.auto_background_timeout_ms` is **3000 ms** (`config.rs:923`, `config/default_file.rs:479`).
  - When it elapses, or on Alt+B, the turn calls `background::global().adopt_handoff(Some(handoff), …, tool_handle)` (`turn_streaming_mpsc.rs:2027-2037`, `tool_handoff.rs:67-74`).
  - So any bash call that runs longer than 3 s becomes an in-memory "adopted" background task. VERIFIED.

### 2.1 Q1: foreground bash path

#### 2.1.1 Process group and session setup

- **Plain tokio path:** `build_shell_command` (`bash.rs:699-725`) runs `bash -c <cmd>`. `configure_non_interactive` sets `setsid()` in `pre_exec` and ignores its result (`:651-664`), so bash is a session leader and PGID equals its pid. The caller adds `.kill_on_drop(true)` (`:981`). VERIFIED.
- **Reload-persistable path:** `build_detached_shell_wrapper` (`:749-760`) builds `bash -lc 'eval "$JCODE_RELOAD_DETACH_COMMAND"; status=$?; printf …; exit "$status"'` and puts the user command in the environment variable.
  - It is spawned with `platform::spawn_detached` (`:1160`; `platform.rs:409-433`): a `std::process::Command` with `setsid()` in `pre_exec`.
  - This child has no `kill_on_drop`, because std `Child::drop` never kills.
  - Its stdout and stderr go to the reserved output file (`:1150-1155`), not to a pipe. VERIFIED.

#### 2.1.2 Guards on the foreground paths

| Guard | Where | What its Drop does |
|---|---|---|
| `kill_on_drop(true)` (plain path only) | `bash.rs:981` | SIGKILL to the bash pid only (tokio docs) |
| `HandoffProcess` from `ToolHandoff::track_current_process` | `bash.rs:990-992` (plain), `:1163` (reload) | Removes the pid from `ToolHandoff.pids` only (`background.rs:52-57`). It never signals. VERIFIED |
| `promotion` handoff + `promoted_process` (plain path) | `bash.rs:995-996` | Same: untracks only |
| `AbortOnDropHandle` on the work task (plain path) | `bash.rs:1054` | Aborts the inner task. That drops `child`, and `kill_on_drop` kills the bash pid only |
| `ProcessGroupKillGuard` | `bash.rs:675-697` | SIGKILL to `-pid`. **It is never constructed on either foreground path.** Its only use is `execute_background` (`:1332`). VERIFIED by reading every use |

#### 2.1.3 (a) Normal exit

- **Plain path:** the work task awaits `child.wait()`, then the stdout and stderr collectors (`:1035-1038`). Those collectors finish only at pipe EOF.
  - A `cmd &` grandchild that did not redirect its output keeps the pipe open, so the call does not finish. After 3 s it is adopted (2.0), and later it is timeout-promoted.
  - A grandchild that redirected its output lets the call finish at once.
  - When the call finishes, nothing signals the group. VERIFIED.
- **Reload path:** the loop polls `child.try_wait()` every 100 ms (`:1166-1180`, `:1287`). When the wrapper exits, it drops `process`, reads the output file, and deletes both the output and status files (`:1168-1173`).
  - **Nothing signals the group `-pid`.** Any `cmd &` grandchild, which is still in the wrapper's process group, is reparented to PID 1 the moment the wrapper exits. No record of it remains.
  - The output redirection does not matter here, because the grandchild holds the file, not a pipe. VERIFIED.
- This is the Chrome case from the incident. `"…/Google Chrome" --headless=new … &` in a foreground call makes the wrapper exit at once. Chrome becomes PPID 1 within ~100 ms, no status file is ever written, and the agent's next "start Chrome" uses a new port. INFERRED from code plus the experiment; the original Chrome processes are no longer present to inspect (`ps` shows zero headless Chromes now).

#### 2.1.4 (b) Timeout promotion

- **Plain path** (`:1056-1114`): on `tokio::time::timeout` expiry, `adopt_handoff(Some(promotion), …, work_handle.detach())` is called. The detached work task keeps the child. The handoff's pid set holds the bash pid until the work task ends. Nothing kills anything. VERIFIED.
- **Reload path** (`:1184-1241`): if the call has not been handed off yet, `register_detached_task(&info, …, pid, …)` writes a status file with `detached: true, pid: Some(pid), owner_pid: None` (`background.rs:467-510`). The loop returns, and `child` (std) is dropped without a kill. VERIFIED.
  - From then on the only thing that can stop it is `bg cancel` (2.2.3).
  - The detached record is never reconciled by owner, by design: "Detached processes outlive this server, so no in-process owner" (`background.rs:490-492`).
- In agent turns, the 3 s auto-handoff almost always comes first, which sets `handed_off`. The reload-path timeout branch is then skipped (`:1185`), and the call stays an in-memory adopted task until the wrapper exits. VERIFIED (`:1060`, `:1184-1186`).

#### 2.1.5 (c) Cancel, Alt+B handoff, and (d) dropping the tool future

- **Alt+B or auto handoff:** the tool task is moved into `adopt_handoff`. Nothing is signalled. VERIFIED (`turn_streaming_mpsc.rs:2019-2037`).
- **Turn cancel, including session close and swarm stop:**
  - `remove_session_entry` calls `swarm::cancel_session_turn` (`server.rs:191-202`). That fires the signals in `turn_cancel_registry` (`swarm_turn_cancel.rs:13-27`).
  - For assigned swarm turns and client turns, the registered signal **is the agent's `graceful_shutdown` signal** (`comm_control_assigned.rs:266`, `client_processing.rs:350`, `swarm.rs:271-285`). VERIFIED.
  - The bash reload loop watches that same signal (`bash.rs:1162`, `:1243-1285`). So **cancelling a worker's turn makes a running foreground bash register itself as a detached task**, with the message "Command continued in background due to reload". It does not kill the bash. VERIFIED.
  - This branch does not check `current_handed_off()`, so an already-adopted call also writes a second, detached record (`:1243`). VERIFIED.
  - In the turn loop, `wait_for_tool_handoff` returns on the shutdown signal. The loop then waits up to 750 ms for bash (`turn_streaming_mpsc.rs:1874-1893`), and calls `tool_handle.abort()` only if bash has not returned (`:1977`). VERIFIED.
- **Tool future dropped (aborted):** the tool runs in its own spawned task, so dropping the turn's JoinHandle does not abort it (tokio JoinHandle semantics).
  - When it is aborted (`turn_streaming_mpsc.rs:1977`, `cancel_with_grace`, `abort_live_tasks_for_reload`):
    - Reload path: `child` (std) is dropped with no kill, and `HandoffProcess` only untracks. The wrapper group runs on with no record. VERIFIED.
    - Plain path: `AbortOnDropHandle` drops the inner task and `kill_on_drop` SIGKILLs the bash pid only. Grandchildren survive. VERIFIED.
  - The only abort that also signals the group is `cancel_with_grace`. It reads `handoff.pids()` **before** the abort (`background.rs:1488-1499`), then calls `terminate_detached_groups`. VERIFIED.
- **Does anything signal the group after a normal shell exit?** No, on any foreground path. VERIFIED.

#### 2.1.6 Experiment: what group signals reach

Run on this Mac:

```
bash -c '<three grandchildren>'
```

started with `os.setsid`. The three grandchildren were:

- a plain `sleep &`
- a TERM-ignoring `sleep &`
- a `python os.setsid(); sleep &`

All output was redirected.

| After | plain `&` | TERM-ignoring | self-setsid |
|---|---|---|---|
| shell exit 0 | alive, PPID 1, PGID = leader | alive, PPID 1, PGID = leader | alive, PPID 1, own PGID |
| SIGTERM to `-leader` | dead | alive | alive |
| SIGKILL to `-leader` | dead | dead | **alive** |

The group still exists after the leader exits, so `kill(-leader_pid, …)` keeps working as long as one member lives.

- SIGTERM alone does not stop a TERM-ignoring member. SIGKILL does.
- A self-setsid or setpgid descendant cannot be reached by any group signal. On the live machine, `dev-runner.ts` children (PGIDs 10454, 52365, 86025) are such descendants.

#### 2.1.7 Double-fork and setsid descendants

- A descendant that calls `setsid` or `setpgid` (Chrome helper zygotes are a candidate, vite-plus `dev-runner` is a proven case) leaves the group. VERIFIED by experiment.
- No code in the repo tracks descendants by session id, by a process-tree walk, or by a kernel container. VERIFIED by grep: no `proc_listchildpids`, cgroup or `PR_SET_CHILD_SUBREAPER` use in shell paths.

### 2.2 Q2: background path (`run_in_background`)

#### 2.2.1 Spawn and adopt

- **`execute_background`** (`bash.rs:1292-1435`) calls `spawn_with_notify` (`background.rs:532`). The manager stores a `RunningTask` with a JoinHandle and no pid (`background.rs:602`, `model.rs` `RunningTask`). The status file gets `pid: None, detached: false, owner_pid: Some(server pid)` (`background.rs:566-569`). VERIFIED.
- Inside the task:
  - `bash -c` with setsid (via `build_shell_command`).
  - `kill_on_drop(true)` (`:1323`).
  - Piped stdout and stderr (`:727-732`).
  - **`ProcessGroupKillGuard::new(child.id())`** (`:1332`). VERIFIED.
- The read loop ends when **both pipes reach EOF** or the optional timeout fires (`:1352-1402`). Then `child.wait()` runs and **`process_group_guard.disarm()`** (`:1414-1416`; timeout branch `:1405-1407`). VERIFIED.
  - Consequence 1: if a grandchild holds a pipe (`chrome &` with no redirect), the task stays Running and the guard stays armed. The group dies only if the task future is dropped.
  - Consequence 2: if the grandchildren redirected their output, the task completes and the guard is disarmed. The group is orphaned with no record. VERIFIED.
  - Consequence 3: if the command is Chrome itself (`bash -c` with a single command execs it), the task is Running for Chrome's lifetime. INFERRED (bash exec optimisation).
- **`adopt` / `adopt_with_options` / `adopt_handoff`** (`background.rs:742,756,784`) wrap an existing JoinHandle in `AbortAdoptedTask` (`:799`; `model.rs:15-18`, whose Drop aborts it). The `ToolHandoff` (pids in memory) is kept on the `RunningTask`. The status file has `pid: None` (`:832`). Sub-agent report; I verified `:784-800` in passing.
- **`register_detached_task`** (`:467-510`): writes the status file only, with `detached: true, pid: Some(pid), owner_pid: None, owner_instance: None`. It spawns nothing and holds no handle. VERIFIED.

#### 2.2.2 What is persisted

- Directory: `std::env::temp_dir()/jcode-bg-tasks` (`model.rs:22-24`). On this Mac that is `/var/folders/cz/…/T/jcode-bg-tasks`, holding 1432 files and 719 status files.
- Per task:
  - `<id>.output`
  - `<id>.status.json`, a `TaskStatusFile`: `task_id, tool_name, display_name, session_id, status, exit_code, error, started_at, completed_at, duration_secs, pid, owner_pid, owner_instance, detached, notify, wake, progress, event_history, stall_wake_seconds`. Sub-agent read of `model.rs:57-100`; I spot-checked the fields through `background.rs:478-500`.
- **Session id is persisted. PGID is not persisted as its own field.**
  - For detached tasks, `pid` doubles as the PGID because of setsid.
  - For spawned and adopted tasks, **no pid at all** is persisted. The group id lives only in the in-memory `ProcessGroupKillGuard` or `ToolHandoff.pids`. VERIFIED.

#### 2.2.3 Cancel, terminate, sweep, reconcile

- **`cancel`** (`:1472`) calls `cancel_with_grace(400 ms)`. VERIFIED.
- **`cancel_with_grace`** (`:1479-1594`):
  - Live task:
    1. Reads the handoff pids, then calls `handle.abort()`. The future's drop fires `ProcessGroupKillGuard` (SIGKILL to the group) when it is still armed, and `kill_on_drop`.
    2. Calls `terminate_detached_groups(pids)`, then `try_reap_child_process`.
    3. Writes a status of Failed "Cancelled by user".
  - Detached task: if the status is Running and a pid exists, calls `terminate_detached_groups(&[pid])` and marks the task Failed.

  VERIFIED.
- **`terminate_detached_groups`** (`:1597-1616`):
  - Unix: SIGTERM to each `-pid`, a sleep of the grace period (the name `_grace` is misleading; it **is** used), a signal-0 probe of the group, then SIGKILL to the group.
  - Windows: `signal_detached_process_group(pid, 0)`, which runs `taskkill /T /F`.

  VERIFIED.
- **Who cancels:** the `bg` tool `cancel` (`bg.rs:698`), `background_cancel` (`runtime_commands.rs:26`, owner-checked at `:46`), the TUI tasks dialog (`tasks_dialog.rs:139`), and the selfdev build queue (`build_queue.rs:1046`). Sub-agent, grep-verified. **No session, turn or server lifecycle code calls cancel.**
- **`sweep`** (`:1037-1079`): only re-reads status files and calls `finalize_detached_status_if_needed` / `finalize_orphaned_status_if_needed`, which rewrite status. It **never signals**. Its only caller is `server/runtime_memory_sampling.rs`. VERIFIED.
- **`reconcile_orphaned_tasks`** (`:427-450`) and `status_is_reconcilable_orphan` (`:361-378`): these mark non-detached Running files whose owner is dead or replaced as Failed "Task orphaned". They **skip detached tasks**, never signal, and are called once at startup (`server.rs:884`). VERIFIED.

#### 2.2.4 Lifecycle events

| Event | What happens to running background processes |
|---|---|
| Owning session closes | `remove_session_entry` (`server.rs:191-202`) only cancels the turn, removes the agent, and clears pid and env. **No call into `background::global()`** (sub-agent grep of all close paths: `server.rs:350`, `client_disconnect_cleanup.rs:270`, `comm_session.rs:949`, `debug_session_admin.rs:115`). The turn cancel converts a running foreground bash into a detached task (2.1.5). Tasks keep running indefinitely. VERIFIED |
| Server reload (exec) | `abort_live_tasks_for_reload` (`background.rs:1660-1720`; called from `reload.rs:218`) aborts every in-memory task and waits up to 2 s. Spawned tasks: an armed guard SIGKILLs the group. **Adopted (handed-off) tasks: the handoff pids are not passed to `terminate_detached_groups`.** A reload-path bash is a std child, so the wrapper and its group survive the exec with no record; the status is overwritten as Failed "Interrupted by server reload". Detached tasks are skipped on purpose. VERIFIED |
| Which sessions get the reload signal | Only swarm members with status `running` (`reload.rs:525-539`). An idle session whose bash was auto-handed-off never sees the shutdown flag, so its call cannot register itself as detached before the abort. VERIFIED |
| Server SIGTERM, idle exit, temp-server exit | SIGTERM: `std::process::exit(0)` after draining session saves (`server.rs:910-922`). Idle exit: `exit(EXIT_IDLE_TIMEOUT)` (`server.rs:1490`). Temp server: `lifecycle.rs:229`. **No destructors and no abort pass**: every guard is skipped and every child is reparented to PID 1. The next startup's reconcile marks non-detached files Failed and signals nothing. VERIFIED |
| Server crash or SIGKILL | Same as above. INFERRED (no code runs) |
| Background timeout | Opt-in: `background_timeout_ms` returns the request unchanged (`bash.rs:85-94`), so an omitted `timeout` means none. When it fires: SIGKILL to the group (`:1363-1364`), then disarm. The 5-minute elapsed review only publishes "stalled" (`background/elapsed_review.rs`, sub-agent). VERIFIED for `bash.rs` |

### 2.3 Q3: reload-persistable wrappers with PPID 1 for days

#### 2.3.1 How the wrapper is born

It is born in `execute_reload_persistable_foreground` (`bash.rs:1146-1160`), which is the default foreground path for agent turns (2.0). It is a setsid leader whose parent is the daemon. VERIFIED.

#### 2.3.2 How it gets PPID 1

- The PID stays the same across an exec reload, so a reload alone does not reparent anything.
- PPID 1 therefore means one of two things:
  - (i) the daemon process ended (SIGTERM restart, idle exit, crash), which matches the restart about 12 h ago; or
  - (ii) the parent was the wrapper itself, and it exited (2.3.4).

  INFERRED from POSIX semantics and VERIFIED against live data below.

#### 2.3.3 Who re-adopts it after a reload

- **Nobody re-adopts it as a process.**
  - A detached record (`detached: true`) is only re-read by `list`, `status` and `sweep`.
  - `finalize_detached_status_if_needed` marks it Completed when the leader pid is dead. That probe is `is_process_running(pid)`, not a group probe (sub-agent; I did not re-read `:290-310`).
  - Live grandchildren of a dead leader are never noticed.
- **Nothing ever terminates it** except an explicit `bg cancel` or a TUI cancel. No age limit, no session-close hook and no startup kill exist. VERIFIED.
- An untracked wrapper has no record at all: adopted and then aborted at reload, or normally finished with grandchildren left behind.

#### 2.3.4 Live evidence (read-only `ps` plus the status-file dir, 2026-12-01 11:09 UTC)

**Wrappers 8554, 52315 and 85637 are not group leaders.** Their PGIDs are 8512, 52311 and 85626, and those leaders no longer exist. Each wrapper's child is `vp run dev` or `pnpm run dev`.

- This is the fingerprint of a compound background job such as `cd X && vp run dev > log 2>&1 &` inside the `eval`. Bash forks a subshell that keeps the wrapper's argv and runs the list. The real wrapper (the leader, for example 52311) then exits with 0.
- Matching status files exist for `session_penguin_1796024490325_1103760d4a93412b`:
  - "Start dev server with correc…" (08:59:38)
  - "Start the dev server to veri…" (09:07:11)
  - "Start dev server in the work…" (09:13:43)
- All three are `tool_name: bash`, `status: completed`, `exit_code: 0`, `detached: false`, `pid: null`, `owner_pid: 38967`. All three completed 12-17 s after start.
- The 09:07 output file even contains `ps` lines naming 52318 and 52342, which are still running.

So the call finished normally and its group was orphaned with no record. That is root cause R1.

**Wrappers 14317 and 72108 (7d23h old) are real leaders** (PGID equals PID). Each still runs a foreground `ssh savage-pi …`. They predate the oldest status file (2026-11-28), so their records are gone, either cleaned up or never written. They fit R2, R3 or R4: a foreground command that never ends, then auto-handed-off or detached, then a daemon exit.

### 2.4 Q4: other shell-like tools and Windows

| Surface | Lifecycle (sub-agent findings; I verified `batch` and `bg` routing through `Registry::execute` and `cancel_with_grace`) |
|---|---|
| `tool/batch.rs:274-282` | Each subcall goes through `registry.execute`, so it inherits `bash.rs` behaviour. Several shells share one `ToolHandoff` (`background.rs:43`). No cleanup of its own |
| `tool/remote_exec.rs:135-143` | Worker `sh -c $JCODE_EXEC_WORKER` with `kill_on_drop`, no setsid and no timeout. `run_in_background` is rewritten to foreground with 600 s and adopted (`:258-289`). Calls inside the worker run without a shutdown signal (`:405`), so they take the plain tokio path: `kill_on_drop` hits the bash pid only. If the worker is SIGKILLed, its setsid'd shells are orphaned (INFERRED) |
| `tool/bg.rs:552,698` | Actions are `list, status, output, tail, cancel, cleanup, delivery, wait`. `cancel` calls `cancel_with_grace`, which signals the whole group on Unix and runs `taskkill /T /F` on Windows. The agent can only kill what still has a record |
| `tool/codemode.rs` | Embedded QuickJS. Spawns no process. Host calls go through `registry.execute` under `AbortOnDrop` |
| Server `!cmd` (`server/client_actions.rs:216-225`, `input_shell_output.rs:13`) and TUI `!cmd` (`jcode-tui/src/tui/app/input/shell_commands.rs:13,49-61`) | `bash -c` (`cmd.exe /C` on Windows) via `.output()`: no group, no kill, no timeout. Background children always leak (user-initiated) |
| Plugin hooks (`hooks/process.rs:21-63`) and MCP stdio servers (`mcp/client.rs:378-382,815-823`) | `process_group(0)`, with SIGKILL to the group on drop or timeout. This is the pattern the bash foreground lacks |
| Browser bridge daemon (`jcode-base/src/browser_session.rs:221-254`) | Plain spawn, stopped only by `reset_browser_session_for`, which sends SIGTERM to the pid only (`:148-163`). Reached from bash itself: `bash.rs:898-908` calls `ensure_browser_session_for_async` for browser commands. Nothing stops it on session close (INFERRED). **This belongs to another track**, but it is a second Chrome source |

**Windows** (sub-agent, with `platform.rs:290-346` read by me):

- No Job Object exists anywhere in the repo: no `CreateJobObject`, `AssignProcessToJobObject` or `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`.
- `bash.rs` Windows builds `cmd.exe /D /S /C` with no creation flags (`:700-716`).
- There is no `ProcessGroupKillGuard` (Unix only) and no reload-persistable path (Unix only).
- The background timeout and `kill_on_drop` kill cmd.exe only (`:1369-1372`).
- `signal_detached_process_group` ignores the signal and runs `taskkill /PID p /T /F`, falling back to `TerminateProcess` on the leader. `/T` walks live parent links only, so grandchildren whose parent already exited are missed. INFERRED (Windows semantics).
- `terminate_detached_groups` passes signal 0 on Windows, which kills there instead of probing.

Sibling functions in `platform.rs`, all VERIFIED:

- `is_process_running` (`:250-284`)
- `try_reap_child_process` (`:353-382`): Unix `waitpid` WNOHANG, no-op on Windows
- `spawn_detached` (`:409-433`): setsid, or `CREATE_NEW_PROCESS_GROUP|DETACHED_PROCESS`
- `spawn_detached_without_console_window` (`:446-463`)
- `reap_detached` (`:466-483`): a wait thread, or a handle drop

### 2.5 Q5: tests and what they assert about cleanup

Helper inventory; I spot-checked the test names and lines.

| Test | Asserts |
|---|---|
| `bash_tests.rs:940 process_group_kill_guard_terminates_descendants` | Dropping the guard kills the shell and its `sleep &` descendant. The only direct guard test |
| `bash_tests.rs:1254 cancelling_a_handed_off_call_stops_all_of_its_shells` | `cancel_with_grace` kills every handed-off shell pid |
| `bash_tests.rs:1403 cancelling_a_timeout_promoted_shell_stops_its_children` | `#[cfg(target_os = "linux")]`, **so it does not run on macOS**. Cancel after promotion kills the `sleep &` child |
| `background/tests.rs:1232 cancelling_an_adopted_call_stops_its_detached_child` | Cancel kills a single detached child (no grandchild) |
| `background/tests.rs:1131 detached_cancel_publishes_once_even_after_sweep` | Event count. Whether it asserts the process is dead was not confirmed |
| `platform_tests.rs:43 spawn_detached_creates_new_session` | The new session id differs from the parent's |
| `platform_tests.rs:118 signal_detached_process_group_terminates_descendant_tree` | A group signal kills the descendants |
| `bash_tests.rs:374, 407, 464, 519, 805, 875`; `bash_promoted_tests.rs:8, 67` | Promotion, reload persistence and timeout **output and status only**. No process-death assertion (`:805` checks exit code 124 but not that `sleep` died) |
| `background/tests.rs:66, 103, 698, 727, 755, 799, 829, 874` | Owner-future drop and status-file reconciliation. No process checks |

**Untested scenarios:**

- a `cmd &` grandchild after a normal foreground exit, on both paths
- a descendant that calls setsid
- a background task, or a foreground call, when its owning session closes or its turn is cancelled, including the turn-cancel-to-detached conversion
- reload-wrapper survival or termination, including an adopted call aborted at reload
- production SIGTERM-to-SIGKILL escalation against a TERM-ignoring child
- daemon SIGTERM or idle exit with live children
- every Windows tree-kill path

### 2.6 Q6: file sizes and headers

See section 4.

## 3. Root causes, ranked

- **R1. No group kill after a normal foreground exit.** VERIFIED, and proven live by the `session_penguin` dev servers.
  - The reload-persistable path (`bash.rs:1166-1180`) and the plain path (`:1035-1050`) both return as soon as the leader exits.
  - Neither ever signals `-pid`, and the reload path deletes its files.
  - Every `cmd &` grandchild becomes PPID 1 with no record. The agent has no task id to cancel.
  - This is the main source of both the Chrome and the dev-server leftovers.
- **R2. Nothing is tied to session lifetime.** VERIFIED.
  - Session close and swarm stop (`remove_session_entry`, `server.rs:191-202`) never touch the background manager, although every record carries `session_id`.
  - Worse, the turn-cancel signal *is* `graceful_shutdown` (`comm_control_assigned.rs:266`, `client_processing.rs:350`). Cancelling or closing a worker therefore turns its running foreground bash into a `detached: true` record (`bash.rs:1243-1261`) that is excluded from every reconcile path.
- **R3. Daemon exits skip all cleanup.** VERIFIED.
  - SIGTERM, idle and temp exits call `std::process::exit` (`server.rs:920,1490`, `lifecycle.rs:229`) with no `abort_live_tasks_for_reload` and no group kill.
  - In-memory guards and handoff pid sets vanish. Startup reconcile only rewrites status.
  - This is why survivors from before the restart about 12 h ago show PPID 1.
- **R4. The reload abort does not kill handed-off groups.** VERIFIED.
  - `abort_live_tasks_for_reload` (`background.rs:1660-1690`) aborts adopted tasks without `terminate_detached_groups(handoff.pids())`, unlike `cancel_with_grace` (`:1488-1499`).
  - The reload-path child is a std child with no kill on drop.
  - Only `running` swarm members get the shutdown signal (`reload.rs:525-539`), so an auto-handed-off bash in an idle session is aborted, not detached. Its wrapper survives the exec with no record.
- **R5. Group ids are not persisted for spawned or adopted tasks.** VERIFIED.
  - `pid: None` (`background.rs:566-569, 832`).
  - After any daemon replacement, even a cleanup pass could not find those groups.
- **R6. Detached records never expire and are not group-aware.** VERIFIED for "never killed"; the leader-only probe is a sub-agent finding.
  - No age limit and no owner check exist.
  - Completion is judged by leader liveness, so grandchildren of a dead leader are invisible.
- **R7. Contributing factors:**
  - The 3 s auto-handoff (`config.rs:923`) makes nearly every long command an in-memory adopted task, the kind R3, R4 and R5 lose.
  - The background timeout is unbounded by default (`bash.rs:92-94`).
  - SIGTERM-ignoring processes need the SIGKILL that only `terminate_detached_groups` and the guard send.
  - Self-setsid descendants escape every group signal, as the experiment showed.
  - Windows has no Job Object, so every Windows tree kill is best-effort `taskkill /T`.
  - The browser bridge daemon has its own unmanaged lifecycle (other track).

## 4. Where a fix must reach

| Location | Item | Lines | `//!` header |
|---|---|---|---|
| `crates/jcode-app-core/src/tool/bash.rs` | `execute_foreground` (`:961`), `execute_reload_persistable_foreground` (`:1133`; normal-exit `:1167`, timeout `:1184`, shutdown `:1243`), `execute_background` (`:1292`; disarm `:1407,1416`), `ProcessGroupKillGuard` (`:675`), `build_shell_command` (`:699`, Windows `:700-716`), `build_detached_shell_wrapper` (`:749`), `background_timeout_ms` (`:92`) | 1486 | no |
| `crates/jcode-base/src/background.rs` | `ToolHandoff` / `HandoffProcess` (`:37-138`), `register_detached_task` (`:467`), `spawn_with_notify` (`:532`), `adopt_handoff` (`:784`), `sweep` (`:1037`), `cancel_with_grace` (`:1479`), `terminate_detached_groups` (`:1597`), `abort_live_tasks_for_reload` (`:1660`), `reconcile_orphaned_tasks` (`:427`), `status_is_reconcilable_orphan` (`:361`) | 1863 | yes |
| `crates/jcode-base/src/background/model.rs` | `TaskStatusFile` (persisted schema, pid/PGID field), `RunningTask`, `task_dir` | 287 | no |
| `crates/jcode-base/src/platform.rs` | `signal_detached_process_group`, `spawn_detached`, `is_process_running`, `try_reap_child_process`; a Windows Job Object would go here | 522 | no |
| `crates/jcode-app-core/src/server.rs` | `remove_session_entry` (`:191`), SIGTERM exit (`:910-922`), idle exit (`:1490`), startup reconcile (`:884`) | 2192 | no |
| `crates/jcode-app-core/src/server/lifecycle.rs` | temp-server exit (`:229`) | 376 | no |
| `crates/jcode-app-core/src/server/reload.rs` | `graceful_shutdown_sessions_with_timeout` (`:516`), abort call (`:218`) | 680 | no |
| `crates/jcode-app-core/src/server/swarm_turn_cancel.rs` | `cancel_session_turn` | 39 | yes |
| `crates/jcode-app-core/src/server/comm_control_assigned.rs`, `client_processing.rs` | turn cancel signal equal to `graceful_shutdown` (`:266`, `:350`) | 457 / not counted | no / not checked |
| `crates/jcode-app-core/src/agent/turn_streaming_mpsc.rs` | tool spawn and handoff (`:1841-1893`, `:1977`, `:2027`) | 2122 | no |
| `crates/jcode-app-core/src/agent/tool_handoff.rs` | `execute_with_background_budget` | 155 | no |
| `crates/jcode-app-core/src/server/client_disconnect_cleanup.rs`, `comm_session.rs` | callers of `remove_session_entry` | 513 / 1256 | no / no |
| `crates/jcode-app-core/src/tool/remote_exec.rs` | worker spawn and adoption | 585 | yes |
| `crates/jcode-app-core/src/tool/bg.rs` | `cancel` and `cleanup` surface | 1168 | yes |
| `crates/jcode-app-core/src/tool/batch.rs` | shared handoff for several shells | 368 | no |
| `crates/jcode-app-core/src/server/client_actions.rs`, `jcode-tui/src/tui/app/input/shell_commands.rs` | `!cmd` paths | 1240 / 94 | yes / no |
| Persisted | `$TMPDIR/jcode-bg-tasks/<id>.status.json` and `<id>.output`. The reload path deletes both on normal exit (`bash.rs:1172-1173`) | | |
| Tests | `bash_tests.rs` (1442, no header), `bash_promoted_tests.rs` (136, no), `background/tests.rs` (1473, no), `platform_tests.rs` (198, no). The macOS gap is `bash_tests.rs:1403` (Linux only) | | |

## 5. Constraints a fix must respect

1. **Intentional long-lived processes.** Agents start dev servers (`pnpm run dev &`, `vp run dev`) and Chrome on purpose, then use them across later tool calls in the same session. Killing the group at every normal foreground exit would break that.
   - The safe boundaries are session close, worker stop, explicit cancel, and daemon exit. Doing it at foreground exit needs an opt-out or a conversion of surviving grandchildren into a tracked task.
   - Any change must still give the agent a task id it can cancel.
2. **Reload persistence is a feature.** A command still running at an exec reload must survive it and be reported after the reload (`bash.rs:1243-1285`; tests `bash_tests.rs:464,519`). A fix must keep that behaviour while separating "reload" from "turn cancel", which currently share one signal (R2).
3. **Promotion semantics.**
   - Timeout and Alt+B promotion must not kill the command ("continuing in background (not killed)", `bash.rs:1086`).
   - One shell must not become two tasks (`current_handed_off` checks, `:1060,1185`). The shutdown branch (`:1243`) currently violates this.
   - Promotion progress and live output (`set_current_output_file`, `spawn_detached_progress_follower`) must keep working.
4. **Cancel escalation.** Send SIGTERM, wait the grace period, then SIGKILL the group, as `terminate_detached_groups` does. TERM-ignoring processes such as Chrome need the SIGKILL. The 400 ms default and the `bg cancel` `graceful_timeout_ms` are part of the tool contract.
5. **Owner checks.** `background_cancel` checks the owning session (`runtime_commands.rs:46`). A session-close sweep must kill only that session's tasks, and must not hit tasks that another session or a user `!cmd` started.
6. **Safety of a persisted-pid kill.** Pids are reused. Killing from a status file written by a previous daemon needs a liveness and identity check, such as start time or a command match, before signalling `-pid`.
7. **Daemon exits must stay fast.** SIGTERM exit currently drains session saves only. A cleanup pass must be bounded, as the reload pass is (2 s).
8. **Platform parity.** Windows has no process groups in the POSIX sense. An equivalent needs a Job Object or a recorded tree. `cmd.exe` quoting via `raw_arg` (`bash.rs:709-714`) must stay as it is.
9. **Self-setsid descendants** cannot be reached by group signals. Any claim of "full cleanup" must state this limit or use a different containment mechanism.

## 6. Open questions

1. What exactly did the incident Chrome workers run: `run_in_background` with Chrome as the sole command, or `… &` in a foreground call? The transcripts in `~/.jcode/sessions` were deliberately not read. Without that, R1 versus R2 and R3 cannot be split per Chrome instance.
2. Does headless Chrome on macOS put any helper outside the leader's process group? The root saw SIGTERM ignored. Whether a group SIGKILL would have reached all 54 processes is untested.
3. Why do the 2026-11-23 ssh wrappers (14317, 72108) have no status file? Either cleanup removed records older than about 3 days (the oldest file is 2026-11-28; cleanup policy not read), or they were adopted tasks that a reload abort wiped (R4).
4. Is the session `session_penguin_1796024490325_1103760d4a93412b` closed? This was not checked, to stay out of `~/.jcode`.
5. `finalize_detached_status_if_needed` and the detached liveness probe were read only by a sub-agent. Confirm that it probes the leader pid, not the group.
6. Does `client_processing.rs` (the user-client turn) share the R2 conversion for interactive Esc-cancel, or does the TUI path send a different signal? I verified only that it registers `graceful_shutdown_signal()` (`client_processing.rs:350`).
7. Does `turn_loops.rs` (`execute_with_background`, nonstreaming and SDK turns) have a shutdown branch that aborts the tool? `tool_handoff.rs:67-90` has none, so cancel there leaves the tool task running until it finishes on its own. Its consequences were not traced further.
