# 04 Shell execution ownership

Execution mode: parallel (starts its investigation and fixtures now; effectful work waits on O3 and X2).
Depends on: O3, X2 (B1); B1, T1 and R3 (B2); B1 (B3, B5); B1 and O3 (B4); B2 to B5, G2 and T5 (B6), as in [milestone-graph.json](milestone-graph.json) (README section 9.6 added the R3 and T5 edges).
Produces:
- **B1**: owned shell spawning: every bash path spawns through `OwnedCommand`, status files carry `processes`, and an abort before registration kills the tree.
- **B2**: residual adoption at a normal exit, with ports, on macOS, Linux and Windows.
- **B3**: turn cancel and reload split, the generation-counted reload signal (K19) and the conversion of a foreground run into a reload-persisted task (K18).
- **B4**: session cancel, detached ownership and retention: `cancel_session`, `transfer_session`, `cancel_owned`, `retain`, group-aware detached liveness and the bash tool's `lifetime` parameter.
- **B5**: the other shell surfaces under ownership: `batch`, `remote_exec`, `!cmd` and `bg`.
- **B6**: extraction of `bash.rs`, `background.rs` and their tests, with headers, ownership records, CI cohorts and escape tests, and the FreeBSD work that needs phase 02's FreeBSD reaper (T3, reached through T5): residual adoption and setsid reuse, session cancel and detached cancel (L04-25, L04-26).

Artifacts: the modules in section 4, the tests in section 9, extraction decisions and ownership records in section 10.

This phase is the integrator for `crates/jcode-app-core/src/tool/bash.rs` and `crates/jcode-base/src/background.rs` ([README](README.md) section 6). Other phases deliver patches against the module split in section 4.

## 2. Goal, findings covered and limits

Goal: every process that the bash tool, the background task manager, `batch`, `remote_exec` and `!cmd` start is spawned through `OwnedCommand`, carries a ledger record before it runs, and ends by exactly one of these: its call finishes with no survivors, its survivors are adopted as a residual task of the session (D3), turn cancel terminates it (D5), its session ends (D2, through `cancel_session`), retention expires (D4), or the user cancels it. A reload preserves it (D5).

| Finding | Contract that closes it | Milestone |
| --- | --- | --- |
| F01 normal foreground exit forgets the group | One file-backed foreground runner for every context; after the leader is reaped, `ProcessSupervisor::adopt_residual(record_id, owner)` computes the survivors itself (K12) and `register_residual_task` gives them a task id; status files are deleted only when nothing survives | B2 |
| F03 turn cancel reuses the reload signal | `TurnCancelSignal` and `ServerReloadSignal` are separate types; the turn loop aborts the tool on cancel, and a dropped turn aborts it too (`AbortOnDropHandle`); only reload persists a foreground command | B3 |
| F05 reload abort forgets handed-off groups | Phase 05 calls `ProcessSupervisor::prepare_handoff()` first, which switches every live `ChildControl` to `DropAction::Detach` (K18). Then `prepare_live_tasks_for_reload` rewrites every handed-off task and converts every foreground run into a detached task with process references before any future is aborted; the new instance re-adopts them | B3 |
| F06 no persisted root identity or containment | `TaskStatusFile.processes` (record id, root identity, pgid, sid, job) on every registration path; the ledger record is written by `OwnedCommand` before the child runs | B1 |
| F07 detached records never expire, leader-only liveness | Detached and residual records keep `Session` ownership (ended by `cancel_session`) or `Retained` with `expires_at`; liveness and cancel use `ProcessSupervisor::live_members`, never the leader pid alone | B4 |
| F08 `run_in_background` has no bound | Background runs are bounded by their owner: session end, or retention TTL with `lifetime: "retained"`; a normal leader exit adopts survivors (D3); `timeout` stays opt-in and kills the whole tree | B4 |
| F09 abort before registration orphans the shell | `OwnedCommand` registers before spawn and `OwnedChild` defaults to `DropAction::TerminateTree`; the turn's tool `JoinHandle` becomes an `AbortOnDropHandle` | B1 |
| F25 `!cmd` shells have no timeout, kill or group | Server and TUI `!cmd` use the same runner: contained, session-owned, foreground timeout with promotion, residual adoption, Windows quoting via `raw_arg` | B5 |

Limits:
- Escapes from the group (setsid, double fork) are found by the phase 02 lineage tracker and markers. The macOS double-fork window in D10 remains; phase 13 measures it. On FreeBSD (D15) the reaper subtree reaches setsid and double-forked descendants of a shell that the daemon spawned, so no such window exists; the FreeBSD limits that remain are F-1 (a crashed daemon leaves them under init until the next start finds them by ledger and marker), F-2 (on 14.x and 15.0 one `PROC_REAP_KILL` pass can miss a fork in flight, so termination repeats until `rk_killed` is 0) and F-3 (a descendant that changed uid is unreachable); phase 13 measures each. This phase consumes `LineageTracker` (T1) for residual detection and adds escape tests once T5 lands (L04-22).
- Port attribution is phase 09 (R3). This phase prints the ports it gets from `ProcessSupervisor` in the residual text.
- Session-end triggers, daemon exit and startup reconciliation belong to phase 05. This phase delivers `cancel_session`, `transfer_session` (task re-key only; phase 05 calls `transfer_owner`, K15) and `readopt_persisted_tasks` for phase 05 to call.
- The call order in `reload.rs` belongs to phase 05 (K18, F43): `prepare_handoff()`, then this phase's `prepare_live_tasks_for_reload`, then exec. This phase owns the conversion of a foreground run into a task record (L04-24).
- The `bg retain` action, `/processes` and CLI belong to phase 10. This phase delivers `BackgroundTaskManager::retain` and the bash `lifetime` parameter.
- Legacy status files (written before this plan, with no process references) are never signalled by this phase. Phase 12 discovers and reaps them (D13).

## 3. Evidence and entry conditions

All lines re-read at `314c250d67`. VERIFIED means the function was read end to end and its callers followed; INFERRED means composed from verified pieces or taken from a child agent without a full re-read.

### 3.1 Bash paths

- Dispatch: `crates/jcode-app-core/src/tool/bash.rs:871-919`. Destructive gate `:876`, cargo wrapping `:885`, background `:890-891`, browser rewrite `:898-909`, foreground `:913`. VERIFIED.
- Path selection: `supports_reload_persistence` `:1124-1130` needs `AgentTurn`, `stdin_request_tx.is_none()` and a shutdown signal. VERIFIED.
  - Correction to [research 01](research/01-shell-process-lifecycle.md) 2.0 and README root cause 1: a client-attached session never takes the reload path. Attach sets `stdin_request_tx` (`crates/jcode-app-core/src/server/client_lifecycle.rs:635`, `:1304`, `:2799`) and nothing clears it (grep finds no reset). VERIFIED.
  - The condition is vestigial: commit `c5c6ad890` removed stdin detection and forwarding, and both paths now give the command a null stdin (`bash.rs:653`, `:1033`, `:1155`). VERIFIED (`git log -S stdin_request_tx`).
  - So headless sessions (swarm workers, ambient, schedules) use the detached wrapper; interactive sessions use the piped path. Both leak at a normal exit.
- Plain piped path `bash.rs:973-1121`: `build_shell_command` with setsid (`:699-725`, `:652-664`), `kill_on_drop` `:981`, handoff tracking `:990-996`, work task under `AbortOnDropHandle` `:1054`, timeout promotion through `adopt_handoff` `:1063-1114`, skipped when already handed off `:1060`. Nothing signals the group at exit. VERIFIED.
- Reload-persistable path `bash.rs:1133-1289`: `build_detached_shell_wrapper` `:749-760` (`bash -lc`, exit trailer), `spawn_detached` `:1160`, poll loop `:1166-1288`. Normal exit deletes output and status files `:1167-1179`. Timeout registers a detached task unless handed off `:1184-1241`. The shutdown branch `:1243-1285` registers a detached task without checking `current_handed_off`, so an adopted call gets a second record. VERIFIED.
- Background path `bash.rs:1292-1481`: `spawn_with_notify`, piped output, `ProcessGroupKillGuard` armed at `:1332`, timeout SIGKILLs the group `:1359-1374`, guard disarmed at normal exit `:1414-1416`; `background_timeout_ms` returns the request unchanged `:92-94`. VERIFIED.
- Windows: `cmd.exe /D /S /C` plus `raw_arg(format!("\"{cmd_str}\""))` at `bash.rs:713-714`; no containment, no tool env on Windows `:700-716`. VERIFIED.
- FreeBSD (D15): the shell runner has no FreeBSD branch and needs none. `configure_non_interactive` is `cfg(not(windows))` and its `pre_exec` calls `libc::setsid()` (`bash.rs:649-660`); `build_detached_shell_wrapper` is `cfg(unix)` (`bash.rs:748-760`); group signalling is `libc::kill(-pid, sig)` under `cfg(unix)` in `signal_detached_process_group` (`crates/jcode-base/src/platform.rs:291-298`); `terminate_detached_groups` is `cfg(unix)` (`crates/jcode-base/src/background.rs:1597-1616`). All four compile and run on FreeBSD, where `setsid` makes the child a session and group leader as on Linux. The shell is the daemon's direct child, so its pid is its reaper subtree id and `PROC_REAP_KILL` with `rk_subtree` set to that pid reaches every descendant, including setsid and double-forked ones (research 06 section B.1). Only the survivor detection and the final kill gain a FreeBSD step, both inside `jcode-process` (phase 02). VERIFIED (cfg and calls), VERIFIED in FreeBSD source (reaper rules).

### 3.2 Background manager

- `ToolHandoff` and `HandoffProcess` `crates/jcode-base/src/background.rs:37-58`: the guard only removes a pid from a set. VERIFIED.
- `finalize_detached_status_if_needed` `:277-340` probes the leader only (`:299-301`, `is_process_running` is `kill(pid, 0)` plus a Linux zombie check at `crates/jcode-base/src/platform.rs:250-263`). Same leader-only probe at `background.rs:1838` and `crates/jcode-base/src/background/elapsed_review.rs:104`. VERIFIED.
- `register_detached_task` `:467-511` writes `detached: true, pid: Some, owner_pid: None` and never inserts into the live map. VERIFIED.
- `spawn_with_notify` `:532-736` and `adopt_handoff` `:784-1020` write `pid: None` (`:566-569`, `:832`). INFERRED for the full bodies (child agent); the `pid: None` lines VERIFIED.
- `cancel_with_grace` `:1479-1594`: live path snapshots handoff pids before abort and calls `terminate_detached_groups`; it then writes an empty `event_history` (`:1530`). Detached path runs the leader-only finalizer first (`:1557-1562`), so a dead leader with live children returns `false` and signals nothing. VERIFIED.
- `terminate_detached_groups` `:1597-1616`: on Windows the "probe" `signal_detached_process_group(pid, 0)` runs `taskkill /T /F` (`platform.rs:290-318`). VERIFIED.
- `abort_live_tasks_for_reload` `:1660-1722`: aborts serially with a 2 s wait each, never reads `handoff.pids()`, writes Failed "Interrupted by server reload". VERIFIED.
- Schema: `TaskStatusFile` `crates/jcode-base/src/background/model.rs:56-98`, `RunningTask` `:242-254` (stores `session_id` and `handoff`), `task_dir()` is `temp_dir()/jcode-bg-tasks` `:22-24`, exit trailer prefix `:26`. VERIFIED.
- No per-session cancel, TTL or expiry exists; the stall watchdog and elapsed review only publish. INFERRED (child agent read `stall_watchdog.rs` and `elapsed_review.rs`; I read `elapsed_review.rs:98-108`).

### 3.3 Signal producers and consumers

- Type: `InterruptSignal` `crates/jcode-agent-runtime/src/lib.rs:41-126` (flag, epoch, `Notify`). Agent field `crates/jcode-app-core/src/agent.rs:314`, created `:522`; accessors `crates/jcode-app-core/src/agent/interrupts.rs:220-229`. `ToolContext.graceful_shutdown_signal` `crates/jcode-tool-core/src/lib.rs:106`, cloned for batch subcalls `:133`. VERIFIED.
- Producers (all fire the same signal today):
  - Esc: `cancel_processing_message` `crates/jcode-app-core/src/server/client_processing.rs:575`: registry fire `:613` (via `crates/jcode-app-core/src/server/swarm_turn_cancel.rs:16-35`), descendants `:637`, `request_cancel` `:681` (`crates/jcode-app-core/src/server/state.rs:934-960`), 500 ms wait `:686`, abort of the processing task `:704`. VERIFIED.
  - Swarm stop and coordinator interrupt `crates/jcode-app-core/src/server/swarm.rs:107`, `:152`; session close `crates/jcode-app-core/src/server.rs:195`; debug cancel `crates/jcode-app-core/src/server/debug_command_exec.rs:394`, `:401`; jade relay `crates/jcode-app-core/src/server/jade_relay.rs:24` map. VERIFIED by grep at those lines; the jade relay fire sites (`:504-527`) INFERRED.
  - Reload: `graceful_shutdown_sessions_with_timeout` `crates/jcode-app-core/src/server/reload.rs:516-620` fires only for swarm members with status `running` that have a map entry (`:529`, `:535-539`, `:572`; fire `:579`), waits 2 s, then `abort_live_tasks_for_reload` `:218`, then exec `:272`; exec failure exits 42 `:299`. VERIFIED.
- Registration and maps: per-session map `shutdown_signals` `server.rs:621` (cancel fallback `crates/jcode-app-core/src/server/client_event_control.rs:61`, upkeep in `client_lifecycle.rs:527`, `client_session.rs:251,1158,1784`, `headless_recovery.rs:161`, `worker_revive.rs:112`, `session_reload_signals.rs:14-34`, `client_disconnect_cleanup.rs:417`); turn registry `crates/jcode-app-core/src/turn_cancel_registry.rs:34-35` (`register_active_turn` `:53`), which resets the signal when a turn guard drops `:161`; per-turn registration `comm_control_assigned.rs:266`, `client_processing.rs:350`, `usage_limit_resume.rs:931`, `live_turn.rs:328`. VERIFIED by grep at each line.
- Consumers: streaming tool wait `crates/jcode-app-core/src/agent/turn_streaming_mpsc.rs:1842-1894` (750 ms bash window `:1876-1893`), reload branch with `tool_handle.abort()` `:1970-2015`, handoff `:2030`; `wait_for_tool_handoff` `crates/jcode-app-core/src/agent/tool_handoff.rs:88-99`; `execute_with_background` `tool_handoff.rs:39-85` (budget variant `:48`); loop heads `turn_loops.rs:175`, `turn_execution.rs:296`; tools `ask_user.rs:277`, `applet.rs:393`, `browser_fast.rs:179`; `runtime_ssh_loops.rs:388`; reset `agent/conversation_reset.rs:15`. VERIFIED for the turn loop and tool_handoff; the rest by grep at the cited line.

### 3.4 Other surfaces

- `batch`: subcalls through `registry.execute` with `ctx.for_subcall` `crates/jcode-app-core/src/tool/batch.rs:272-285`, all under the caller's one `ToolHandoff`. VERIFIED.
- `remote_exec`: worker `sh -c` with `kill_on_drop`, no group, no timeout `crates/jcode-app-core/src/tool/remote_exec.rs:135-143`; background rewrite to a 600 s foreground call adopted without a handoff `:258-298`; worker-side context with no signal `:399-407`; `Frame::Cancel` aborts `:448-451`; EOF aborts all `:456-458`. VERIFIED.
- `!cmd`: server `crates/jcode-app-core/src/server/input_shell_output.rs:3-17` and `crates/jcode-app-core/src/server/client_actions.rs:201-253`; TUI `crates/jcode-tui/src/tui/app/input/shell_commands.rs:3-17`, `:49-94` (std thread, blocking `.output()`). Windows uses `cmd.exe /C` with `.arg`, not `raw_arg`. No group, timeout or cancel. VERIFIED.
- `bg`: `cancel` `crates/jcode-app-core/src/tool/bg.rs:693-707` has no owner check because `resolve_task_ids` returns explicit ids unchecked `:397-410`; `cleanup` `:709-729`. `background_cancel` owner check `crates/jcode-app-core/src/server/runtime_commands.rs:47` compares the status file's `session_id` with the connection's session. TUI offline cancel `crates/jcode-tui/src/tui/app/tasks_dialog.rs:135-155` has no check. VERIFIED.

### 3.5 Tests and CI today

- `bash_tests.rs:1403` `cancelling_a_timeout_promoted_shell_stops_its_children` is `#[cfg(unix)]`, not Linux-only. It has been `#[cfg(unix)]` since it was added in `b115288b80` (2026-11-20). The whole module is `#[cfg(all(test, not(windows)))]` (`bash.rs:1484-1486`), guarded by `tests/test_bash_platform_guards.py`. VERIFIED.
- Why it is effectively untested: `.github/workflows/ci.yml:320` only compiles library tests (`--no-run`) on ubuntu and macOS. The executed app-core cohorts are filters at `:330`, `:358`, `:397-398` and `:458`. The `:458` filter `tool::bash::tests::test_stdin_forwarding` matches no test since `c5c6ad890`. So no bash ownership test runs in CI on any OS. The Linux-only test in this area is `crates/jcode-base/src/platform_tests.rs:3-5` (`is_process_running_excludes_unreaped_zombies`). VERIFIED. FINDINGS F12 now states this.
- Reload persistence: `bash_tests.rs:464`, `:519`. Promotion: `:407`, `:1207`, `bash_promoted_tests.rs:8,67`. Group cancel: `:940`, `:1254`, `:1403`, `background/tests.rs:1232`. Owner checks: `runtime_commands.rs:900-985`. VERIFIED by reading the test bodies at 464, 519, 940 and 1403; others by name.

### 3.6 Research 01 open questions, answered

- **Q2 (Chrome outside the leader's group on macOS).** The root experiment ([README](README.md) section 1) found all 12 processes of a default headless Chrome in the leader's PGID, exiting within 3 s of SIGTERM, so a group signal reaches them. The crashpad handler that escaped (own PGID, PPID 1) was observed for the chatgpt-web Brave profile ([research 03](research/03-spawn-inventory-browser-mcp.md) 3.4) and was not seen in the headless run ([research 04](research/04-external-research.md) line 62). Residual detection therefore uses group, session, lineage and the `--user-data-dir` marker, so a crashpad-style escape is adopted when phase 02 or 07 can attribute it. INFERRED for crashpad behaviour across Chrome builds.
- **Q5 (detached liveness probe).** It probes the leader pid, not the group: `background.rs:299-301`, `:1838`, `elapsed_review.rs:104`. VERIFIED. Consequence: a detached cancel after the leader died signals nothing (`background.rs:1557-1562`).
- **Q6 (does Esc in a client turn hit the reload conversion?).** No. Client-attached sessions take the piped path (3.1), which never reads the signal. Esc fires the shared signal (`state.rs:940`), the streaming loop's select wakes and waits up to 750 ms for bash (`turn_streaming_mpsc.rs:1878-1880`), and the server aborts the processing task at 500 ms (`client_processing.rs:686`, `:704`). The turn future is dropped while it awaits `tool_handle`, a plain `tokio::spawn` handle (`crates/jcode-base/src/runtime_activity.rs:413`), so the tool task detaches and keeps running. At its foreground timeout it promotes itself into a background task (`bash.rs:1063-1079`), because `handed_off` is still false. So Esc never kills the command today. INFERRED (each step VERIFIED, not reproduced). In headless sessions the same signal converts the command into a detached record (`bash.rs:1243-1285`). VERIFIED.
- **Q6 corollary (abort before registration).** The turn guard reset (`turn_cancel_registry.rs:161`) can clear the flag before the reload loop's next 100 ms poll, so a headless cancel can also leave the wrapper running with a reserved but unregistered task id. INFERRED.
- **Q7 (`turn_loops.rs` shutdown branch).** There is none. `run_turn_inner` (`turn_loops.rs:140`) executes tools through `execute_with_background` (`:924`, `:1485`), which selects only on completion and the auto-background budget (`tool_handoff.rs:66-84`). Cancel or reload during a non-streaming turn (`run_once`, `run_once_capture`, `turn_execution.rs:56-136`) leaves the tool running until it finishes or is handed off after 3 s; the signal is seen only at the loop head (`turn_loops.rs:175`). VERIFIED.

### 3.7 Entry conditions

- O3: `ProcessSupervisor` with `register`, `adopt_residual(record_id, owner)`, `live_members(record_id)`, `terminate_record`, `terminate_owner`, `retain`, `prepare_handoff`, and the ledger. X2: `OwnedCommand`, `OwnedChild`, `OwnedChild::control() -> ChildControl` (K03), `DropAction`, Windows job containment, TERM then KILL termination. T1: `LineageTracker`. R3: port attribution.
- The contract additions this phase asked for are settled in README section 9: `ChildControl` (K03), Windows jobs and `Detach` (K04), Windows exit codes (K05), `adopt_residual` computing survivors (K12), task-only `transfer_session` (K15), reload quiesce (K18) and the reload signal generation (K19).

## 4. Proposed modules and owners

### 4.1 File tree (owner `phase04-shell-ownership` unless noted)

```
crates/jcode-agent-runtime/src/
├── lib.rs                               re-export only (+4 lines)
└── stop_signals.rs            ≤ 180     TurnCancelSignal, ServerReloadSignal (generation counter), process-wide reload instance
crates/jcode-tool-core/src/lib.rs        ToolContext.stop_signals replaces graceful_shutdown_signal (net +20)
crates/jcode-app-core/src/tool/
├── bash.rs                    ≤ 260     facade: BashTool, BashInput (+lifetime), Tool impl, dispatch
├── bash_command.rs            ≤ 240     ShellSpec -> OwnedCommand: bash -c / cmd.exe raw_arg, env, scratch, cloud env, cargo wrap, exit trailer
├── bash_run.rs                ≤ 360     ShellRun: file-backed spawn, wait/timeout/reload select, handoff registration, outcome
├── bash_foreground.rs         ≤ 300     foreground policy: promotion, reload persistence, residual hand-off
├── bash_background_run.rs     ≤ 260     run_in_background through ShellRun, lifetime, timeout
├── bash_residual.rs           ≤ 200     survivor adoption glue and result metadata
├── bash_output.rs             ≤ 300     output formatting, timeout/promotion/reload/residual result text, file-edit hint
├── bash_progress_parse.rs     ≤ 420     pure progress and checkpoint parsing (moved from bash.rs:96-497, less the removed `handle_background_output_line` `:442-481`)
├── bash_progress_follow.rs    ≤ 200     progress application and output-file follower (moved from bash.rs:498-617)
├── bash_destructive_gate.rs   131       unchanged except the `lifetime` schema field (+12)
├── bash_tests.rs              ≤ 450     shared fixtures, schema and parameter tests
├── bash_tests/foreground.rs   ≤ 500     foreground, promotion, handoff
├── bash_tests/reload.rs       ≤ 400     reload persistence and conversion
├── bash_tests/background.rs   ≤ 450     run_in_background, progress, timeout, lifetime
├── bash_tests/gate.rs         ≤ 200     destructive gate (moved)
├── bash_tests/{session_environment,client_identity,progress_parsing}.rs   154, 86, 79   existing, kept
├── bash_file_edit_hint_tests.rs, bash_utf8_truncation_tests.rs           29, 81        existing, kept
├── bash_tests/ownership.rs    ≤ 500     residual, cancel, session cancel, abort-before-registration, grandchild (Linux and macOS)
├── bash_tests/escapes.rs      ≤ 250     setsid and double-fork residuals (after T5)
├── bash_tests/freebsd.rs      ≤ 250     FreeBSD residual adoption by reaper subtree, session cancel, detached cancel (FreeBSD only, `#[cfg(target_os = "freebsd")]`)
├── bash_windows_tests.rs      ≤ 300     job containment, residual, cancel, raw_arg quoting (Windows only)
├── batch.rs                   368       no logic change; header
├── bg.rs                      1168      cancel and cleanup use the manager's authorization (net -10)
└── remote_exec.rs             585       worker under OwnedCommand; worker-mode run policy (net +15)
crates/jcode-base/src/
├── background.rs              ≤ 260     facade: manager struct, constructors, paths, status IO, publish_completion, global()
└── background/
    ├── handoff.rs             ≤ 130     ToolHandoff with ChildControl list, HandoffChild guard
    ├── register.rs            ≤ 380     reserve, register_detached_task, register_residual_task, spawn, spawn_with_notify
    ├── adopt.rs               ≤ 300     adopt, adopt_with_options, adopt_handoff
    ├── reconcile.rs           ≤ 420     finalizers (supervisor liveness), orphan predicate, reconcile, sweep, readopt_persisted_tasks
    ├── query.rs               ≤ 360     list, status, output (marker filtering), wait, running_snapshot, per-session lookup
    ├── progress.rs            ≤ 200     progress, stall constants, delivery
    ├── stop.rs                ≤ 400     authorize, cancel_owned, cancel_with_grace, cancel_session
    ├── reload_prep.rs         ≤ 300     ForegroundRun registry, prepare_live_tasks_for_reload, foreground-run conversion (K18)
    ├── retention.rs           ≤ 220     retain, transfer_session (task re-key only, K15), settle on supervisor reap outcomes
    ├── model.rs               ≤ 340     TaskStatusFile + processes/lifetime/expires_at/role/exit_code_unknown/reload_notice_pending, RunningTask
    ├── cleanup.rs             ≤ 140     existing (116); ledger-aware cleanup (skips records with live members)
    ├── elapsed_review.rs      129       liveness through the shared helper (net 0)
    ├── stall_watchdog.rs      159       unchanged
    └── tests/
        ├── mod.rs             ≤ 200     fixtures, SignalDrop, drain_completions, running_status_fixture
        ├── lifecycle.rs       ≤ 360     moved from tests.rs:1-310 (activity, adopted owners, spawn, delivery)
        ├── progress_wait.rs   ≤ 400     moved from tests.rs:311-697 (progress, high-water mark, wait, map pruning)
        ├── reconcile.rs       ≤ 400     moved from tests.rs:698-1076 (orphan reconcile, reload finalization, stall watchdog, sweep)
        ├── cancel_delivery.rs ≤ 450     moved from tests.rs:1077-1473 (cancel, held delivery, adopted output)
        ├── ownership.rs       ≤ 450     session cancel, retention, liveness, legacy
        └── reload_handoff.rs  ≤ 400     reload preparation, foreground-run conversion, readoption, Windows unknown exit code
crates/jcode-app-core/src/server/
├── input_shell_output.rs      ≤ 80      `!cmd` through ShellRun (replaces the raw builder)
└── client_actions.rs          1240      handle_input_shell calls the runner (net -5)
crates/jcode-tui/src/tui/app/input/shell_commands.rs  ≤ 110   TUI `!cmd` through ShellRun on the tokio runtime
```

Removed: `ProcessGroupKillGuard` (`bash.rs:674-697`), `build_detached_shell_wrapper` (`:748-760`), the plain piped foreground body (`:973-1121`), the reload poll loop (`:1133-1289`), `collect_output_reporting_progress` and `handle_background_output_line` (pipes are gone), `terminate_detached_groups` (`background.rs:1597-1616`, replaced by `ProcessSupervisor::terminate_record`), `abort_live_tasks_for_reload` (renamed and rewritten).

Module style follows the existing code: `#[path = "bash_x.rs"] mod x;` siblings for the tool, plain `mod x;` children plus `impl BackgroundTaskManager` blocks for the manager. Moved private methods become `pub(super)`.

### 4.2 Interfaces

| Interface | Owner file | Signature and contract | Consumers |
| --- | --- | --- | --- |
| `TurnCancelSignal` | `jcode-agent-runtime/src/stop_signals.rs` | Newtype over `InterruptSignal`: `fire`, `is_set`, `notified`, `reset`, `reset_if_epoch`, `epoch`, `same_instance`. Per agent; reset when a turn guard drops | Esc, swarm stop and interrupt, session close, debug cancel, jade relay, turn loops, ask_user, applet, browser_fast |
| `ServerReloadSignal` | same | Generation counter, not a one-shot flag (K19): `fire() -> u64` increments the generation and wakes waiters; `generation() -> u64`; `fired_since(generation) -> bool`; `notified_after(generation)` resolves only for a newer generation. A consumer captures `generation()` when it starts and reacts only to a newer one. No `reset` exists. `ServerReloadSignal::process()` returns the one process-wide instance; `new()` exists for tests | reload.rs, turn loops, `ShellRun` |
| `StopSignals` | `jcode-tool-core/src/lib.rs` | `{ cancel: TurnCancelSignal, reload: ServerReloadSignal, reload_baseline: u64 }`, where `reload_baseline` is the reload generation captured when the turn started; `stop_requested()`, `reason() -> Option<StopReason>` where `StopReason` is `TurnCancel` or `ServerReload` (a reload counts only when `reload.fired_since(reload_baseline)`) | `ToolContext.stop_signals: Option<StopSignals>` |
| `ShellSpec` / `owned_shell_command` | `bash_command.rs` | `ShellSpec { command, cwd, session_id, env, output_file, label, tool_call_id, task_id }` to `OwnedCommand` with the intent `RegisterRequest { owner: ProcessOwner::Session { session_id }, .. }` and `ContainmentSpec::NewSession`; the Windows job and the Linux cgroup leaf are applied by `OwnedCommand` itself (K02) | bash, `!cmd`, remote_exec worker |
| `ShellRun::start` / `wait` | `bash_run.rs` | Spawns with stdout and stderr appended to `output_file`, registers `ChildControl` on the current `ToolHandoff` and, while in the foreground, a `ForegroundRun` with the manager; then `wait(policy) -> ShellOutcome { Exited { code, output, residual: Option<ResidualTask> }, Promoted(task), ReloadPersisted(task), TimedOut { code: 124 } }` | foreground, background, `!cmd` |
| `adopt_residual` (consumed) | phase 03 | `ProcessSupervisor::adopt_residual(record_id, owner) -> Result<Option<OwnedProcessSummary>>`. The supervisor computes the survivors through `live_members` by the K12 rule (group, session, job, cgroup, lineage and markers, excluding the root and zombies) and returns `None` when nothing survives. This phase never passes survivors in | `bash_residual.rs`, background settle |
| `track_foreground_run` | `background/reload_prep.rs` | `(ForegroundRun { session_id, info: BackgroundTaskInfo, display_name, control: ChildControl, notify, wake }) -> ForegroundRunGuard`; the guard removes the entry on drop and never signals. The task id in `info` is the one `ShellRun::start` reserved | `ShellRun` |
| `ToolHandoff::track_current_child` | `background/handoff.rs` | `(ChildControl) -> HandoffChild`; the guard removes the control on drop and never signals. `children()` snapshots | bash, batch, manager |
| `register_detached_task` | `background/register.rs` | `(info, DetachedTask { tool_name, display_name, session_id, processes, started_at, notify, wake, lifetime })`; writes `detached: true`, `pid` = first root pid, `owner_instance` = current instance token | reload persistence, readoption |
| `register_residual_task` | same | `(session_id, origin_task_id: Option<&str>, ResidualSet, lifetime) -> BackgroundTaskInfo`; role `Residual`, status Running, `detached: true` | `bash_residual.rs`, background settle |
| `cancel_owned` | `background/stop.rs` | `(task_id, CancelAuthority, grace) -> Result<bool>`; `CancelAuthority::Session(id)` must equal the record's `session_id`; `CancelAuthority::User` for local UI | bg, runtime_commands, tasks dialog, build queue |
| `cancel_session` | same | `(session_id, ReapReason, budget) -> SessionCancelReport { stopped, retained, pending }`; skips `Retained`; parallel termination bounded by `budget` | phase 05 `session_ended` |
| `transfer_session` | `background/retention.rs` | `(from, to) -> usize`; rewrites `session_id` in live tasks, tracked foreground runs and status files. It never calls `ProcessSupervisor::transfer_owner`: phase 05's `transfer_session_ownership` calls that once per transfer (K15) | phase 05 resume, `/clear`, detached-source retirement and debug `clear` |
| `retain` | same | `(task_id, ttl: Option<Duration>, CancelAuthority) -> Result<RetainOutcome { expires_at }>`; default and maximum from `[processes]`; extends when called again | bash `lifetime`, phase 10 `bg retain` and `/processes` |
| `prepare_live_tasks_for_reload` | `background/reload_prep.rs` | `() -> ReloadPrepReport { persisted, converted_foreground, aborted }`; bounded 2 s total. Precondition: phase 05 has called `prepare_handoff()`, so every `ChildControl` is already `Detach` (K18); the function re-applies `Detach` idempotently and only then aborts futures | reload.rs |
| `readopt_persisted_tasks` | `background/reconcile.rs` | `() -> ReadoptReport { readopted, reload_notices }`; re-arms followers and elapsed review for reload-persisted records whose ledger record this instance claimed through `consume_handoff` (`HandoffReport.adopted` or `orphan_pending`, phase 03 section 5.5), and posts the K18 notice once for each converted foreground run | phase 05 startup |

## 5. Tasks and sequencing

Line budgets are for the file after the task. Every touched code file gets its header in the same task (section 10).

### B1 Owned spawning on every bash path

- **L04-01 (B1) Shell command spec.**
  - Files: `bash_command.rs` (new, ≤ 240), `bash.rs` (shrinks).
  - Work: move `NON_INTERACTIVE_ENV`, `configure_non_interactive`, `configure_tool_env`, `tool_scratch_dir`, `build_shell_command`, `cloud_command_environment`, `wrap_repo_cargo_commands`, `shell_single_quote` (`bash.rs:37-72`, `:619-747`) and build an `OwnedCommand`. Unix: `bash -c 'eval "$JCODE_SHELL_COMMAND"; status=$?; printf "\n--- Command finished with exit code: %s ---\n" "$status"; exit "$status"'` with the command in `JCODE_SHELL_COMMAND`, so the trailer exists for a re-adopted record (prefix `model.rs:26`). Windows: keep `cmd.exe /D /S /C` plus `raw_arg(format!("\"{cmd_str}\""))` exactly, with no trailer. The exit code comes from the waited child, and the runner writes it into the task status file when it reaps the child. A job does not keep its members' exit codes, so a Windows record whose root exits after a reload, under the successor, settles with `exit_code: None` and `exit_code_unknown: true`, and every surface shows "exit code unknown", never 0 (K05). Containment from `ContainmentSpec` replaces the raw `setsid` in `pre_exec`.
  - Shell flavor: one non-login `bash -c` for every context. The headless `bash -lc` came with `cbb6a0919` with no stated reason, and interactive sessions already use `bash -c`. Section 7 records this change.
  - Acceptance: `bash_tests.rs:343` (no tty, no-prompt env) passes on Linux and macOS; `bash_windows_tests::cmd_quotes_reach_the_child` passes on Windows; `rg -w 'Command::new|TokioCommand::new|StdCommand::new' crates/jcode-app-core/src/tool --glob 'bash*.rs' --glob '!*tests*'` finds nothing (the `-w` keeps `OwnedCommand::new` from matching).
- **L04-02 (B1) One file-backed runner.**
  - Files: `bash_run.rs` (new, ≤ 360), `bash_foreground.rs` (new, ≤ 300), `bash.rs`.
  - Work: `ShellRun::start` reserves the task info, opens the output file, spawns through `owned_shell_command` (record registered before the child runs), and registers the `ChildControl` on the current `ToolHandoff` and the output file via `set_current_output_file`. `wait` selects on child exit, the foreground timeout, and a `ServerReloadSignal` generation newer than the one captured at start (K19) while not handed off. Progress comes from `spawn_detached_progress_follower` on the file for every run, which keeps `PromotedCommandProgress` behaviour.
  - Promotion: at the foreground timeout, if not handed off, the work future is passed to `adopt_handoff` with its own handoff (as `bash.rs:1063-1079` does); the reload path's separate `register_detached_task` promotion is removed, so one shell is one task on every path.
  - Remove the `stdin_request_tx.is_none()` condition: reload persistence applies whenever `ctx.stop_signals` is `Some`.
  - Acceptance: tests 407, 464 and 519 (adapted to `StopSignals`), `bash_promoted_tests.rs:8,67`, `:1207`, `:1331`, `:1367` pass on Linux and macOS.
- **L04-03 (B1) Background runs through the runner.**
  - Files: `bash_background_run.rs` (new, ≤ 260), `background/register.rs`, `background/query.rs`.
  - Work: `execute_background` uses `ShellRun` with the file as output. `spawn_with_notify` creates a `ToolHandoff` for every spawned task and runs the closure inside `handoff.scope`, so reload preparation and cancel see the child. A `timeout` terminates the tree through `ProcessSupervisor::terminate_record(record_id, ReapReason::Timeout, grace)` (TERM, grace, KILL) and returns exit 124 with `timeout_message`. `BackgroundTaskManager::output` and completion previews drop `JCODE_PROGRESS` and `JCODE_CHECKPOINT` lines with `parse_progress_line`.
  - Acceptance: `bash_tests.rs:641` (markers absent from `output()`), `:703`, `:755`, `:805` plus a new assertion that the timed-out `sleep` and a TERM-ignoring child are dead, and `:875`.
- **L04-04 (B1) Close the abort-before-registration window (F09).**
  - Files: `background/handoff.rs` (new, ≤ 130), `background/stop.rs`, `crates/jcode-app-core/src/agent/tool_handoff.rs` (≤ 300), `turn_streaming_mpsc.rs` (net ≤ 0).
  - Work: `ToolHandoff` stores `ChildControl`s instead of pids. `OwnedChild` keeps `DropAction::TerminateTree` until promotion, reload or residual adoption changes it. The turn's `tool_handle` and the `execute_with_background` work handle become `tokio_util::task::AbortOnDropHandle`, detached only when passed to `adopt_handoff`. `cancel_with_grace` terminates each `ChildControl` record through `ProcessSupervisor::terminate_record(record_id, ReapReason::UserCancel, grace)` instead of `terminate_detached_groups`.
  - Acceptance: `bash_tests/ownership.rs::aborting_the_call_before_any_await_kills_the_tree` (abort right after spawn, before the first poll, then assert the group and ledger record are gone) on Linux, macOS and Windows; `:1254` and `background/tests.rs:1232` pass.
- **L04-05 (B1) Persist root identity and containment (F06).**
  - Files: `background/model.rs` (≤ 340), `background/register.rs`, `background/adopt.rs`.
  - Work: add `#[serde(default)]` fields `processes: Vec<TaskProcessRef { record_id, root: ProcessIdentity, pgid, sid, job }>`, `lifetime: ProcessLifetime` (default `Session`), `expires_at: Option<String>`, `role: Option<ProcessRole>`, `exit_code_unknown: bool` (K05, written only by Windows settle of a re-adopted record), `reload_notice_pending: bool` (L04-24). Every writer fills them: spawn, adopt, promotion, detached, residual, cancel and reload paths, which also stop erasing history (`background.rs:1530`). `pid` stays as the first root pid for older readers.
  - Acceptance: `background/tests/ownership.rs::every_registration_path_records_its_processes` checks each path's status file against the ledger record; an old status file without the fields still parses.

### B2 Residual adoption at a normal exit (F01)

- **L04-06 (B2) Detect and adopt survivors.**
  - Files: `bash_residual.rs` (new, ≤ 200), `bash_run.rs`, `bash_output.rs` (new, ≤ 300), `background/register.rs`, `background/reconcile.rs`.
  - Detection, run after the leader is reaped:
    1. Wait `RESIDUAL_SETTLE` (150 ms) so pending lineage fork events drain, then call `ProcessSupervisor::adopt_residual(record_id, owner)`, where `owner` is the session, or `Retained` when the call set `lifetime: "retained"`.
    2. The supervisor computes the survivors itself through `live_members` (K12): processes in the record's group, session (Unix), job (Windows) or cgroup leaf (Linux), live identity-matching descendants that `LineageTracker` reports for the root, and processes carrying the record's markers, excluding the root and zombies. Any fast path for an empty group lives inside the supervisor. This phase never computes or passes survivors.
    3. `None` means nothing survived. `Some(summary)` is a `Residual` record, and `register_residual_task` gives it a task id. Ports come from the supervisor (R3).
  - The same rule applies when a background run's leader exits and when a detached record's root exits during settle, so every path treats survivors one way.
  - Reload-persisted interaction: the runner deletes the output and status files at a normal exit only when there are no survivors. With survivors it keeps the output file and the reserved task id becomes the residual task, so `bg output <id>` shows what the command printed.
  - Tool result appended after the command output (exact text; at most 8 process lines, then `+N more`):
    ```
    Background processes from this command are still running. They were kept as task <task_id> and stop when this session ends.
      pid <pid> <name> (listening on <port>[, <port>])
      pid <pid> <name>
    Stop them now with `bg cancel <task_id>`. To keep them after this session, run the command with `lifetime: "retained"` or use `bg retain <task_id>`.
    ```
    Metadata adds `residual_task_id`, `residual_pids` and `residual_ports`. With `lifetime: "retained"` the first sentence ends with `They are retained until <expires_at>.`
  - Acceptance: section 9 rows S1 to S4 on Linux, macOS and Windows, and row S22 (supervision off).
- **L04-07 (B2) Residual tests.**
  - Files: `bash_tests/ownership.rs` (≤ 500), `bash_windows_tests.rs` (≤ 300).
  - Acceptance: the tests in section 9 marked B2 pass in CI on macOS, Linux and Windows (cohorts handed to phase 00, L04-23). The FreeBSD runs of those rows belong to B6 (L04-25).

### B3 Turn cancel separated from reload (F03, F05)

- **L04-08 (B3) Signal types and context field.**
  - Files: `stop_signals.rs` (new, ≤ 160), `jcode-agent-runtime/src/lib.rs` (≤ 300), `jcode-tool-core/src/lib.rs` (≤ 360), `agent.rs` (net ≤ +4), `agent/interrupts.rs` (net ≤ 0), and the struct-literal sites of `ToolContext`.
  - Work: `Agent` gets `turn_cancel: TurnCancelSignal` and `server_reload: ServerReloadSignal` (a clone of `ServerReloadSignal::process()`). `ServerReloadSignal` holds an `AtomicU64` generation and a `Notify`; each turn and each `ShellRun` captures `generation()` when it starts (K19). Accessors `turn_cancel_signal()`, `request_turn_cancel()`, `stop_requested()`, `stop_reason()` replace the `graceful_shutdown` trio. `ToolContext.graceful_shutdown_signal` becomes `stop_signals: Option<StopSignals>`. The 86 files that name the field change by one mechanical rename in its own commit (`None` stays `None`).
  - Acceptance: `rg graceful_shutdown crates/` returns nothing; `cargo check --workspace --all-targets` on Linux, macOS and Windows; `stop_signals_tests::reload_generation_is_seen_only_by_older_consumers` (a consumer that captured generation 0 sees a fire; one that captured after the fire does not; `notified_after` never resolves for an old generation).
- **L04-09 (B3) Producers.**
  - Files: `reload.rs` (net ≤ 0), `client_processing.rs`, `swarm.rs`, `swarm_turn_cancel.rs`, `debug_command_exec.rs`, `jade_relay.rs`, `client_event_control.rs`, `turn_cancel_registry.rs`, `conversation_reset.rs`, and the map type in `server.rs:621` and its passing sites (patch to phase 05).
  - Work: every cancel producer fires `TurnCancelSignal`. The per-session map holds `TurnCancelSignal` and serves only the cancel fallback. `await_reload_signal` fires `ServerReloadSignal::process()` once, right after `acknowledge_reload_signal` (`reload.rs:159`) and before the test-mode branch (`:161-172`), so idle sessions and sessions outside the swarm map see it, and test-mode reloads exercise the same path. The "unsignalable" partition (`reload.rs:532-557`) and the per-session firing loop (`:568-589`) go away, and the 2 s wait over running members stays. Turn guards and `conversation_reset` reset the cancel signal only. The reload signal is never reset: an aborted reload, or a test-mode reload that keeps serving (`:160-171`), leaves a higher generation that no later turn or run reacts to (K19).
  - Acceptance: `reload_fires_the_process_reload_signal_for_idle_sessions` and `esc_fires_only_turn_cancel` (new, `crates/jcode-app-core/src/server/reload_tests` and `client_processing` tests); `test_mode_reload_leaves_no_set_signal` (with `JCODE_TEST_SESSION=1`, a reload request continues serving; a turn started afterwards runs `bash` with `sleep 1; echo ok` to a normal `Exited` outcome, not `ReloadPersisted`, and its `stop_requested()` stays false); `aborted_reload_leaves_no_set_signal` (fire, then drop the reload without exec, as an aborted reload does; a new `ShellRun` and a new turn see no stop); existing reload trace tests pass.
- **L04-10 (B3) Consumers.**
  - Files: `agent/tool_handoff.rs` (≤ 300), `turn_streaming_mpsc.rs` (net ≤ 0), `turn_loops.rs` (net ≤ +10), `turn_execution.rs`, `ask_user.rs`, `applet.rs`, `browser_fast.rs`, `runtime_ssh_loops.rs`.
  - Work: `wait_for_tool_handoff` returns `HandoffWake { Automatic, User, TurnCancel, ServerReload }`. The tool spawn, wait and wake classification (`turn_streaming_mpsc.rs:1836-1894`) moves into `tool_handoff.rs` as `spawn_and_wait_tool`, shared by both loops.
    - `TurnCancel`: abort the tool at once (no 750 ms window). Remaining calls get `[Skipped - turn cancelled]`.
    - `ServerReload`: keep the 750 ms window for bash (it persists itself), abort other tools, keep the reload texts.
    - `execute_with_background` gains the same two branches, which answers research 01 Q7.
    - Loop heads stop on `stop_requested()`; messages name the real reason.
  - Acceptance: `turn_streaming_mpsc_handoff_tests.rs` gains `turn_cancel_kills_a_running_bash_tree` and `turn_cancel_leaves_an_adopted_task_running`; a `turn_loops` test asserts cancel aborts the tool within 100 ms.
- **L04-11 (B3) Reload preparation and re-adoption (F05).**
  - Files: `background/reload_prep.rs` (new, ≤ 300), `background/reconcile.rs` (≤ 420), `reload.rs:218` call site, `server.rs:884` call site (patches to phase 05, which owns the call order, K18).
  - Work: `prepare_live_tasks_for_reload` replaces `abort_live_tasks_for_reload` and runs after phase 05's `prepare_handoff()`, which has already switched every live `ChildControl` to `Detach` (K18). It first converts every tracked foreground run (L04-24), then drains the map. For each task with `ChildControl`s it re-applies `DropAction::Detach` (idempotent), rewrites the status as detached Running with `processes`, and only then aborts the future, so the processes and their output files survive the exec. Tasks with no child (agentgrep, run_plan) are aborted and marked Failed as today; children of `kill_on_drop` spawns outside the handoff (selfdev build queue) keep today's behaviour until phase 06 moves them. All aborts run concurrently under one 2 s bound. `readopt_persisted_tasks` runs at startup beside `reconcile_orphaned_tasks` and re-arms followers and elapsed review for detached records whose ledger record this instance claimed through `consume_handoff`.
  - Acceptance: `background/tests/reload_handoff.rs::reload_preparation_detaches_adopted_shells` (an adopted bash with a `sleep` grandchild is alive after preparation and its status lists both roots); `readoption_settles_exit_code_from_the_trailer` (a second manager instance over the same directory settles Completed with the trailer's code, Unix); `windows_readoption_reports_unknown_exit_code` (Windows: a re-adopted record whose root exits under the second instance settles with `exit_code: None` and `exit_code_unknown: true`, and `bg status` prints "exit code unknown"); on Windows, `bash_windows_tests::detached_job_survives_handle_close`.

### B4 Session cancel, detached ownership, retention (F07, F08)

- **L04-12 (B4) `cancel_session`, `transfer_session`, authorization.**
  - Files: `background/stop.rs`, `background/retention.rs` (new, ≤ 220), `runtime_commands.rs:26-56` (moves its check into `cancel_owned`, net -15).
  - Work: `transfer_session(from, to)` rewrites `session_id` in live tasks, tracked foreground runs and Running status files under the status lock and returns the count. It never calls `transfer_owner` (K15). `cancel_session` collects live tasks and Running status files with the session id, skips `Retained`, terminates every process record in parallel through `terminate_record` with the given `ReapReason` (grace `termination_grace_ms`, overall `budget`), writes Failed "Stopped: session ended" keeping history, publishes with `wake: false`, and reports records still terminating as `pending` (phase 05 follows with `terminate_owner`). Idempotent under concurrent cancel through the existing status lock. `cancel_owned` keeps the plain-file-name check and the raw status read of `runtime_commands.rs:35-47`.
  - Acceptance: `cancel_session_stops_only_that_sessions_tasks` (two sessions, one retained task), `cancel_session_is_bounded_by_its_budget` (TERM-ignoring child, budget 1 s), `transfer_session_rekeys_tasks_without_touching_the_ledger` (a fake supervisor records no `transfer_owner` call), the moved owner tests (`runtime_commands.rs:900-985`).
- **L04-13 (B4) Detached ownership, expiry and liveness (F07).**
  - Files: `background/reconcile.rs`, `background/query.rs`, `background/elapsed_review.rs`, `background/cleanup.rs` (≤ 140).
  - Work: one helper `task_processes_alive(status)` uses `ProcessSupervisor::live_members` for records with `processes`, replacing the leader probes at `background.rs:299-301`, `:1838` and `elapsed_review.rs:104`. A dead root with live members settles the task and adopts the members (B2). Detached cancel terminates records whether or not the root is alive. The orphan finalizer leaves records with live processes to the supervisor's reconciliation and mirrors its outcome. Legacy records (no `processes`) are never signalled; `cancel_owned` on one answers "legacy task: stop it with `jcode processes reap --legacy`". Cleanup skips any record whose processes are alive. This task delivers the patch of phase 03 L03-14: the unchecked signal at `background.rs:1571-1576` goes away with `terminate_detached_groups`, so a legacy status file is never signalled by the cancel path, and `legacy::status_identity` is used only by the legacy pass and `jcode processes reap --legacy`.
  - Acceptance: `detached_cancel_after_leader_exit_kills_the_group`, `leader_exit_with_live_children_becomes_residual`, `legacy_status_files_are_never_signalled`, `planted_status_file_pid_is_never_signalled` (security, section 8).
- **L04-14 (B4) `lifetime` and TTL (F08, D4).**
  - Files: `bash.rs`, `bash_destructive_gate.rs` (schema, ≤ 150), `bash_background_run.rs`, `background/retention.rs`.
  - Semantics: `lifetime` is `"session"` (default; null means default) or `"retained"`. It applies to everything the call leaves behind: a background task, a promoted task and residual survivors; a foreground command that is still in the foreground is always ended by turn cancel. `retained` uses `retained_default_ttl` (24 h); `bg retain` sets another TTL up to `retained_max_ttl` (7 d). `timeout` stays opt-in for background runs and kills the whole tree. Schema text: "lifetime: `session` (default) stops what this command leaves running when the session ends; `retained` keeps it for 24 h after the session ends, listed in `/processes`."
  - Acceptance: `retained_background_task_survives_cancel_session`, `retained_ttl_is_capped`, `unknown_lifetime_is_rejected`, `null_lifetime_means_session`.

### B5 Other shell surfaces

- **L04-15 (B5) `batch` and `remote_exec`.**
  - Files: `batch.rs` (header only), `remote_exec.rs` (≤ 600; extraction decision in section 10).
  - Work: batch needs no code change: each bash subcall registers its `ChildControl` on the shared handoff. The worker is spawned through `OwnedCommand` with `ProcessOwner::Server { scope: "exec-worker" }`, `NewGroup` containment and `TerminateTree`. In worker mode (`remote_exec.rs:48`, `:366`) bash skips promotion and the foreground cap, so a background call runs until it exits or the runtime cancels it (`Frame::Cancel` aborts, dropping `OwnedChild` terminates the tree). The rewrite at `:274-277` passes the caller's `timeout` instead of `BACKGROUND_COMMAND_TIMEOUT_MS` (600000, `:45`, used at `:276`).
  - Acceptance: `batch_cancel_kills_every_shell_tree` (adapted `:1254`), `remote_exec_worker_cancel_kills_worker_side_tree` (in-process `run_worker_stdio`), `remote_exec_worker_dies_with_its_client`.
- **L04-16 (B5) `!cmd` (F25).**
  - Files: `input_shell_output.rs` (≤ 80), `client_actions.rs:201-253`, `shell_commands.rs` (≤ 110), `jcode-tui/src/tui/app/input.rs:3766-3770` (unchanged call).
  - Work: both paths call `ShellRun` with the session id, the agent's cwd, the default foreground timeout (120 s) and promotion, so `!npm run dev` becomes a session task instead of an unbounded hidden shell. Windows quoting switches to `/D /S /C` plus `raw_arg`. The TUI runs the call on the tokio runtime instead of `std::thread::spawn`.
  - Acceptance: `input_shell_grandchild_becomes_residual`, `input_shell_long_command_is_promoted`, `input_shell_windows_quotes` (Windows).
- **L04-17 (B5) `bg` cancel, cleanup and the tasks dialog.**
  - Files: `bg.rs` (net ≤ 0), `tasks_dialog.rs:135-155`, `selfdev/build_queue.rs:1046` (one call).
  - Work: `bg cancel` calls `cancel_owned(task, Session(ctx.session_id), grace)`, so an agent cannot stop another session's task (today it can, `bg.rs:397-410`). `graceful_timeout_ms` keeps its 400 ms default. The offline tasks dialog uses `CancelAuthority::User`; the build queue uses `User` because it acts for the user. `bg cleanup` keeps its contract (24 h default, Running skipped) and also skips records with live processes.
  - Acceptance: `bg_cancel_refuses_other_sessions_task` (created here with the `cancel_owned` check; phase 10 L10-10 extends it with the `/processes` error text, and F41 closes at U2, K47), `bg_cleanup_keeps_records_with_live_processes`, `bg.rs:1013` passes.

### B6 Extraction and closure

- **L04-18 (B6) Split `bash.rs`** into the files of section 4.1 with headers and ownership records; update `tests/test_bash_platform_guards.py` to read the guard from the file that now holds `execute_background` and the `mod tests` declaration; lower `scripts/code_size_budget.json` for `bash.rs`. Acceptance: every file within its budget, `python3 -m scripts.architecture.check --changed-from <base>` passes on the touched scope, `python3 -m unittest tests.test_bash_platform_guards`.
- **L04-19 (B6) Split `background.rs`** into the files of section 4.1 (moved `fn`s become `pub(super)`); lower `scripts/code_size_budget.json`. Acceptance: same gate; `cargo test -p jcode-base --lib background` on Linux and macOS, the Windows `background::tests::` cohort.
- **L04-20 (B6) Split tests** `bash_tests.rs` and `background/tests.rs` as in section 4.1, every resulting file at most 500 lines (K34); update `scripts/test_size_budget.json`; record extraction decisions for every touched file over 500 lines (section 10). Acceptance: `python3 scripts/check_test_size_budget.py`, `python3 scripts/check_code_size_budget.py`, `wc -l` shows no file under `background/tests/` or `bash_tests/` over 500 lines, the architecture gate.
- **L04-21 (B6) Headers and ownership** for every new or changed file through `scripts/architecture/render_headers.py` and `architecture/process-supervision-ownership.json`. Acceptance: the gate's header check on the touched scope.
- **L04-22 (B6) Escape residual tests** (needs T5): `bash_tests/escapes.rs` with `perl -MPOSIX -e 'POSIX::setsid(); exec "sleep", "60"' &` and a double fork `( (sleep 60 &) & )`; Linux and macOS assert adoption and termination; the macOS double fork without a marker is measured, not asserted (D10). On FreeBSD both are asserted, with no marker needed, because the reaper subtree owns them (L04-25). Acceptance: both tests pass on Linux; macOS setsid passes; the macOS double-fork rate is written to the phase 13 measurement file.
- **L04-23 (B6) CI cohorts** handed to phase 00 as a `ci.yml` patch: on ubuntu and macOS run `-p jcode-app-core --lib tool::bash::` and `-p jcode-base --lib background::`; on Windows run `tool::bash::windows_tests::`, `background::tests::ownership::` and `background::tests::reload_handoff::`; replace the dead `test_stdin_forwarding` filter (`ci.yml:458`). On the FreeBSD VM job (release 15.1) run the same two cohorts as on ubuntu. Acceptance: the cohorts appear in a CI run with non-zero test counts on all four OSes.
- **L04-24 (B3) Foreground run to reload-persisted task (K18).**
  - Files: `background/reload_prep.rs` (≤ 300), `bash_run.rs`, `bash_output.rs`, `background/reconcile.rs`, `bash_tests/reload.rs` (≤ 400), `background/tests/reload_handoff.rs` (≤ 400).
  - Work: while a run is in the foreground, `ShellRun::start` registers it with `track_foreground_run`; promotion, residual adoption and exit drop the guard. `prepare_live_tasks_for_reload` converts each tracked run, under the status lock, into a detached Running task with the reserved task id, `processes` from its `ChildControl`, owner `Session { session_id }` unchanged, and `reload_notice_pending: true`. The conversion is idempotent per task id: when the run's own `wait` sees the reload generation first, it performs the same conversion and returns `ReloadPersisted(task)`, so one shell is one task (S8). The aborted turn then drops the `OwnedChild`, which is already `Detach`, so nothing is killed. In the successor, `readopt_persisted_tasks` re-arms the follower and posts one notice per task with `reload_notice_pending` through `update_checkpoint` (`crates/jcode-base/src/background.rs:1294-1301`), which stores it in the status file's event history and publishes `BusEvent::BackgroundTaskProgress` for the session (`:1356-1370`), so a client that reconnects later still sees it in `bg status`; it then clears `reload_notice_pending`, so a second start posts nothing. Notice text, exactly (K18):
    ```
    `<command>` continued as task `<task_id>` after reload
    ```
    `<command>` is the run's `display_name` (the call's `intent`, else the command), cut to 80 display cells with an ellipsis. A run whose root exited before the successor read it settles at once with its trailer code (Unix) or "exit code unknown" (Windows, K05), and the notice is still posted.
  - Acceptance: `bash_tests/reload.rs::foreground_sleep_survives_reload_triggered_by_another_session`: session A runs a foreground `bash` with `sleep 5; echo done` inside a turn; the reload is fired from session B's context (`ServerReloadSignal::process().fire()`); the test then calls a fake supervisor's `prepare_handoff()` and `prepare_live_tasks_for_reload`, aborts A's turn, and builds a second `BackgroundTaskManager` and supervisor over the same task directory and isolated `JCODE_HOME`, calls `consume_handoff` (the record enters `OrphanPending`, because no session is restored yet) and then `adopt_orphans(Session { A })`, as the exec'd successor does when it publishes session A. It asserts that the `sleep` root is alive with a matching `ProcessIdentity`, the task is Running under session A, the notice is in its event history exactly once, and the task settles Completed with exit 0 and `done` in its output. `converted_run_is_one_task_when_the_run_converts_first` covers the race. Phase 05's L05-10 runs the same scenario against a real exec reload.

- **L04-25 (B6) FreeBSD residual adoption and setsid reuse.**
  - Files: `bash_tests/freebsd.rs` (new, ≤ 250). No production file changes: the setsid `pre_exec`, group signal and wrapper are the shared `cfg(unix)` code of section 3.1, and survivor detection is `live_members` of phase 03, which on FreeBSD reads the reaper subtree of the record (phase 02 `lineage/freebsd_reaper.rs`).
  - Work: tests that run only on FreeBSD. (1) `sleep 60 & echo $! > f` exits; the survivor is adopted as the residual task. (2) A grandchild started with `perl -MPOSIX -e 'POSIX::setsid(); exec "sleep", "60"' &` and a double fork `( (sleep 60 &) & )` are adopted with no marker in their environment. (3) A grandchild that runs `env -i sleep 60` (marker stripped) is still adopted. (4) A pid-reuse guard: the residual record is closed `Lost`, and nothing is signalled, when its stored `ki_start` no longer matches the live pid. (5) A headless session (detached wrapper path) with `sleep 300 &` is adopted and killed at session end, the FreeBSD form of S5.
  - Acceptance: rows S1, S18 and S5f of section 9 pass in the FreeBSD 15.1 VM job; `ownership::*` (S2, S3, S4, S10) pass there too, with the port row S4 using the `ports/freebsd.rs` path of phase 09.
- **L04-26 (B6) FreeBSD cancel, session cancel and detached cancel.**
  - Files: `bash_tests/freebsd.rs` (within 250), `background/tests/ownership.rs` (within its budget).
  - Work: the S3, S12 and S15 scenarios on FreeBSD, with the terminate step through `PROC_REAP_KILL` on the record's subtree (TERM, then KILL, repeated until `rk_killed` is 0). Cases: a TERM-ignoring child is killed within `grace + 1 s`; a child that forks in a loop while the kill runs leaves no survivor after the repeat loop (on 14.5 the test measures escapes and asserts none remain after the loop; limit F-2); a detached status file naming a live unrelated pid with a different `ki_start` is cancelled without signalling it (L03-14 on FreeBSD); a detached task whose leader died with the daemon (reaper gone) is found by ledger identity and group and terminated by identity-checked `kill(-pgid)`, which reaches only the group, and the test records that a setsid escape from such a task is not reachable (limit F-1).
  - Acceptance: rows S3, S12, S15 and S22 pass on FreeBSD 15.1; the fork-loop case also runs on 14.5 in phase 13's job.

Sequencing: L04-01 to L04-05 (B1) first; then B2 (L04-06, L04-07), B3 (L04-08 to L04-11, then L04-24), B4 (L04-12 to L04-14) and B5 (L04-15 to L04-17) in parallel lanes; then B6. L04-25 and L04-26 are B6 tasks, because they need phase 02's FreeBSD reaper (T3, reached through T5): L04-25 follows L04-06, and L04-26 follows L04-12 to L04-14. L04-08 is a mechanical rename and lands alone before L04-09 and L04-10.

## 6. Parallel lanes, dependencies and locks

| Lane | Tasks | Waits on | Files locked by the lane |
| --- | --- | --- | --- |
| A runner | L04-01 to L04-07 | X2, O3; T1 and R3 for B2 | `bash*.rs`, `background/register.rs`, `background/handoff.rs`, `background/model.rs` |
| B signals | L04-08 to L04-11, L04-24 | B1 | `stop_signals.rs`, `jcode-tool-core/src/lib.rs`, agent turn files, server signal files, `background/reload_prep.rs`, `background/reconcile.rs`, `bash_tests/reload.rs` |
| C ownership | L04-12 to L04-14 | B1, O3 | `background/stop.rs`, `background/retention.rs`, `background/query.rs`, `background/cleanup.rs` |
| D surfaces | L04-15 to L04-17 | B1 | `remote_exec.rs`, `batch.rs`, `bg.rs`, `!cmd` files, `tasks_dialog.rs` |
| E extraction | L04-18 to L04-23, L04-25, L04-26 | B2 to B5, G2, T5 | every file in section 4.1 |

- Files owned by other integrators: `server.rs` and `reload.rs` (phase 05): this phase delivers the map type change (`server.rs:621`), the `readopt_persisted_tasks` call (`:884`), the reload signal fire (`reload.rs:159`) and the `prepare_live_tasks_for_reload` call that replaces `:218` as patches; phase 05 places them in the K18 order. `client_lifecycle.rs` (phase 05 integrates it, K35) has a bounded exception (`architecture/extraction-decisions.json:64-65`, max 3973), but it is 3987 lines at baseline, so phase 00 G2 renews the decision first; this phase only changes the map value type, with no net growth, as a patch against phase 05's extraction. `ci.yml` and `architecture/*.json` (phase 00): patches.
- Patches other phases deliver against this split: phase 07's hand-launched browser advisory goes into `bash_output.rs`; phase 08's per-session scratch into `bash_command.rs` (`tool_scratch_dir`); phase 10's `bg retain` action and `/processes` call `retain` and `cancel_owned`; phase 09's caps refuse spawns inside `OwnedCommand`, and this phase surfaces the error text unchanged.

## 7. Configuration, migration, rollback and data scope

- Configuration read (all from phase 03's `ProcessSupervisionConfig`): `termination_grace_ms` (cancel and session cancel grace; `bg cancel` keeps its 400 ms default and `graceful_timeout_ms` override), `retained_default_ttl`, `retained_max_ttl`, `supervision`. This phase adds no key. `tools.auto_background_timeout_ms` (3000 ms) is unchanged.
- Data:
  - Status files stay in `temp_dir()/jcode-bg-tasks` with new optional fields; an older daemon reading them ignores the new fields (serde defaults, `model.rs:56-98`). Status files are display and compatibility data only; every signal comes from a ledger record under `$JCODE_HOME/processes` (phase 03).
  - Output files of runs with survivors are kept; runs without survivors delete theirs, as the reload path does today.
- Migration: legacy status files (no `processes`) are read and listed as today and never signalled by this phase; phase 12 discovers and reaps them. The first daemon of the new version re-adopts only records it can identity-match.
- Behaviour changes users will notice, each intended by a decision:
  1. Esc kills the running foreground command tree (D5). Today it keeps running and may reappear as a background task.
  2. A foreground command's background survivors become a session task and stop when the session ends (D2, D3).
  3. Every agent session's foreground commands survive a reload (D5); today interactive sessions' commands die with the exec.
  4. Headless sessions run `bash -c` instead of `bash -lc`. Login-profile side effects (PATH edits, banners) no longer apply there, matching interactive sessions.
  5. `bg cancel` refuses another session's task.
  6. Windows `!cmd` gains `/D /S` and `raw_arg`, so AutoRun hooks no longer run and quotes reach the child intact.
  7. A foreground command running when another session triggers a reload continues as a task, and the session gets the notice "`<command>` continued as task `<task_id>` after reload" (K18).
  8. On Windows a task re-adopted after a reload whose command then exits shows "exit code unknown", never 0 (K05).
- Rollback: with `processes.supervision = false` (D14) the supervisor turns every automatic terminate into a `would_terminate` audit entry while records keep being written; an explicit user stop (`UserCancel`) still terminates (phase 03 section 7.3). Phase 04 checks the switch in one place, and only for the text: with it off, it still calls `adopt_residual` and records the residual (the record and its task id exist, owned by the session), but the tool result carries no residual text and no `residual_*` metadata (K48 CR-6). Otherwise survivors started while the switch is off would be unrecorded, and D14's "turning it back on loses nothing" would fail. When supervision is turned on again, the next session end terminates those residuals as usual. The signal split and the single runner stay, because they are correctness fixes with no policy. A release rollback restores the old binary; its readers ignore the new fields.

## 8. Failures, races, cancellation and security

- **Abort at any await.** Registration precedes spawn and `TerminateTree` is the default, so any abort kills the tree. `AbortOnDropHandle` covers a dropped turn (`client_processing.rs:704`, `comm_control_assigned.rs:269`).
- **Cancel after handoff.** An adopted call's runner never consults the turn cancel signal, which a later turn's Esc would fire; it is ended only through the manager. Covered by `turn_cancel_leaves_an_adopted_task_running`.
- **Cancel during reload.** A `TurnCancel` that aborts the foreground tool before `prepare_handoff()` kills its tree (`TerminateTree`). After `prepare_handoff()` the control is `Detach`, so the run is converted (L04-24) and a later cancel finds the task detached and terminates it through its records.
- **Stale reload signal.** The reload signal is a generation (K19). A run or turn reacts only to a generation newer than the one it captured, so a test-mode reload that keeps serving, or a reload that is abandoned, never makes later runs persist themselves or later turns stop.
- **Conversion race.** The run's own reload branch and `prepare_live_tasks_for_reload` convert under the same status lock, keyed by the reserved task id, so exactly one task and one notice result.
- **Turn guard reset.** The runner does not watch the turn cancel flag, so the reset at `turn_cancel_registry.rs:161` cannot hide a cancel from it.
- **Residual race.** A survivor that forks between the scan and adoption is caught by lineage events (Discovered) or the next periodic scan (phase 02), which adds it to the residual record. A survivor that exits before adoption is simply absent.
- **PID reuse.** All signals go through identity-checked records (phase 03, F37). A planted status file in the shared temp directory with a foreign pid is never signalled.
- **Concurrent cancels.** `cancel_owned`, `cancel_session` and settle take the status lock in one order (map, then status lock), as `cancel_with_grace` does today (`background.rs:1484-1486`), so one completion is published per task.
- **Daemon exit during termination.** Escalation to SIGKILL runs in the supervisor; daemon exit budgets are phase 05's (D6).
- **Path traversal.** `cancel_owned` and `retain` accept only plain file names as task ids (moved from `runtime_commands.rs:35-39`).
- **Secrets.** Cloud environment values stay in the child's environment, never in argv or the ledger; the ledger stores the redacted `command_summary` produced by phase 03.
- **Windows.** No process groups: containment is one named job object per record, assigned while the child is suspended, with breakaway disallowed (X2, K04). `DropAction::Detach` clears `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, and the daemon keeps the job handle in the registry until the job is empty (K04). At a spawn-and-exit reload (`crates/jcode-base/src/platform.rs:485-516`) phase 05 passes the job handles into the successor with `DuplicateHandle` (`windows_job::duplicate_all_into`, through `detached::replace_process_with`); handles are never inheritable. A job does not keep exit codes, so a re-adopted record's code is unknown unless the runner wrote it to the status file (K05).
- **FreeBSD.** The daemon holds a reaper (`PROC_REAP_ACQUIRE`, phase 02), so a shell's descendants stay in its subtree whatever setsid or double fork they do. The daemon's death does not kill them (F-1): the next start finds them by ledger, marker and scan. Only descendants created after the acquire are owned, a descendant that changed uid answers EPERM and is reported `Unattributed` (F-3), and `PROC_REAP_KILL` is repeated until nothing is signalled because 14.x and 15.0 can miss a fork in flight (F-2). Orphaned zombies in the subtree are reaped by phase 02's sweep, never by `waitpid(-1)`.
- **macOS.** No subreaper. A double fork whose intermediate exits before the tracker reads it and that carries no marker can escape (D10); L04-22 measures it.

## 9. Surface contracts and acceptance

Tests run with fake children, an isolated `JCODE_HOME` and `JCODE_TEST_SESSION=1`. "All" means Linux, macOS, Windows and FreeBSD in CI (L04-23, FreeBSD in the VM job).

| Row | Scenario | Test | OS |
| --- | --- | --- | --- |
| S1 | Foreground `sleep 60 & echo $! > f` exits; survivor adopted, text names the task and pid | `ownership::foreground_grandchild_becomes_session_residual` | Linux, macOS, FreeBSD |
| S1w | `start "" /B ping -n 60 127.0.0.1 > NUL` exits; job member adopted | `bash_windows_tests::foreground_job_member_becomes_residual` | Windows |
| S2 | Foreground exit with no survivors: no task, files deleted | `ownership::clean_exit_leaves_no_task_and_no_files` | All |
| S3 | Residual stopped by `cancel_session`, including a TERM-ignoring child | `ownership::session_cancel_stops_residual_tree` | All |
| S4 | Residual with a listening port shows the port | `ownership::residual_text_lists_listening_ports` (`python3 -m http.server 0` on Unix, `powershell` listener on Windows) | All |
| S5 | macOS grandchild in a headless session (detached wrapper path today) adopted and killed at session end | `ownership::macos_headless_grandchild_is_adopted_and_killed` (`#[cfg(target_os = "macos")]`) | macOS |
| S5f | FreeBSD headless session (detached wrapper path): `sleep 300 &` is adopted through the reaper subtree and killed at session end, with no marker needed | `freebsd::headless_grandchild_is_adopted_and_killed` | FreeBSD |
| S6 | Esc kills the foreground tree | `turn_streaming_mpsc_handoff_tests::turn_cancel_kills_a_running_bash_tree` | All |
| S7 | Esc leaves adopted background and residual tasks running | `turn_cancel_leaves_an_adopted_task_running` | All |
| S8 | Reload persists a foreground command; one task even when handed off | `reload::reload_persists_once_even_after_handoff` plus adapted `:464`, `:519` | Linux, macOS, FreeBSD |
| S9 | Reload preparation detaches adopted shells and spawned runs; re-adoption settles the exit code (Unix trailer) or reports it unknown (Windows, K05) | `background::tests::reload_handoff::reload_preparation_*`, `readoption_*`, `windows_readoption_reports_unknown_exit_code` | All |
| S10 | Abort before the first poll kills the tree | `ownership::aborting_the_call_before_any_await_kills_the_tree` | All |
| S11 | Promotion keeps the command alive, one shell one task, progress continuous | `:407`, `:1207`, `bash_promoted_tests.rs:8,67` | Linux, macOS, FreeBSD |
| S12 | Background timeout kills the whole tree | `background::timeout_kills_term_ignoring_children` | All |
| S13 | `lifetime: "retained"` survives session cancel; TTL capped | `background::retained_*` | All |
| S14 | Owner checks: runtime command, `bg cancel`, `cancel_session` scope | `runtime_commands.rs:900-985` (moved), `bg_cancel_refuses_other_sessions_task` | All |
| S15 | Detached liveness and cancel are group-aware | `detached_cancel_after_leader_exit_kills_the_group` | Linux, macOS, FreeBSD |
| S16 | `!cmd` grandchild residual, promotion, quoting | `input_shell_*` | All |
| S17 | `remote_exec` worker and worker-side cancel | `remote_exec_*` | Linux, macOS, FreeBSD |
| S18 | setsid and double-fork residuals | `escapes::*`, `freebsd::setsid_and_double_fork_are_adopted` | Linux, macOS, FreeBSD (measured on macOS; asserted on FreeBSD) |
| S19 | `cmd.exe` quoting via `raw_arg` unchanged | `bash_windows_tests::cmd_quotes_reach_the_child` | Windows |
| S20 | A foreground `sleep` in session A survives a reload triggered by session B, continues as one task under A, and A gets the K18 notice once | `reload::foreground_sleep_survives_reload_triggered_by_another_session`, `reload_handoff::converted_run_is_one_task_when_the_run_converts_first`; the real-exec form is phase 05's L05-10 | All |
| S21 | A test-mode or aborted reload leaves no set reload signal for later turns and runs | `stop_signals_tests::reload_generation_is_seen_only_by_older_consumers`, `test_mode_reload_leaves_no_set_signal`, `aborted_reload_leaves_no_set_signal` | All |
| S22 | With `processes.supervision = false`, a foreground `sleep 60 &` exits: `adopt_residual` is called, a `Residual` record and task exist, and the tool result holds no residual text and no `residual_*` metadata. After `supervision = true` and the session's end, the residual is terminated and its record reads `Reaped` with `SessionEnded` | `ownership::kill_switch_off_still_records_residual_without_text` | All |

Surfaces:
- **Agent (tool results).** Promotion and reload texts keep their current wording (`bash.rs:1085-1094`, `:1264`); the residual text is fixed in L04-06; the reload conversion notice is fixed in L04-24; the cancel result is "Command cancelled; its process tree was stopped."
- **TUI.** Residual tasks appear in the tasks dialog as ordinary tasks with role `Residual`; the offline dialog cancels with `User` authority.
- **CLI, SDK and harness.** No new wire type in this phase. Task status JSON gains the optional fields of L04-05; phase 10 exposes them through its typed surfaces.
- **Runtime verification.** After B6, a private daemon (`--socket` and isolated `JCODE_HOME`, AGENTS.md) runs a headless and an interactive session, each starting `sleep 300 &`; ending each session leaves no `sleep` in `ps`.

## 10. Header policy and extraction ledger

Every new or changed file gets the version-1 header (`//! Purpose`, `//! Invariants`, outbound tree, inbound tree for reusable modules) rendered by `scripts/architecture/render_headers.py`. Every new file, and every changed file with no record yet, gets its record only in `architecture/process-supervision-ownership.json` with owner `phase04-shell-ownership`; a changed file that already has a record keeps its owner (K33).

| Existing file | Lines | Header today | Decision | Owner after |
| --- | ---: | --- | --- | --- |
| `crates/jcode-app-core/src/tool/bash.rs` | 1486 | no | Extract into the eight new `bash_*.rs` modules of 4.1; facade ≤ 260 | phase 04 |
| `crates/jcode-app-core/src/tool/bash_tests.rs` | 1442 | no | Split into `bash_tests.rs` plus seven new `bash_tests/*.rs`, each ≤ 500; the three existing `bash_tests/*.rs` stay | phase 04 |
| `crates/jcode-app-core/src/tool/bash_promoted_tests.rs` | 136 | no | Keep; header | phase 04 |
| `crates/jcode-base/src/background.rs` | 1863 | old style (`:1-4`) | Extract into nine new `background/*.rs` modules; facade ≤ 260 | phase 04 |
| `crates/jcode-base/src/background/tests.rs` | 1473 | no | Becomes `background/tests/` (mod, lifecycle, progress_wait, reconcile, cancel_delivery, ownership, reload_handoff), each ≤ 500 (K34) | phase 04 |
| `crates/jcode-base/src/background/model.rs` | 287 | no | Keep, ≤ 340 | phase 04 |
| `crates/jcode-base/src/background/cleanup.rs` | 116 | no | Keep, ≤ 140; header | phase 04 |
| `crates/jcode-base/src/background/elapsed_review.rs` | 129 | no | Keep (net 0); header | phase 04 |
| `crates/jcode-app-core/src/agent/turn_streaming_mpsc.rs` | 2122 | no | Bounded exception, no growth: this phase moves the tool spawn and wait (`:1836-1894`) into `tool_handoff.rs`. Boundary: provider stream loop and tool result recording. Re-review when phase 11 freezes contracts | agent owner (phase 00 manifest) |
| `crates/jcode-app-core/src/agent/turn_loops.rs` | 1627 | no | Bounded exception, at most +10 lines for the cancel and reload branches. Same trigger | agent owner |
| `crates/jcode-app-core/src/agent/interrupts.rs` | 637 | no | Bounded exception, no growth (accessor rename) | agent owner |
| `crates/jcode-app-core/src/agent.rs` | 1413 | no | Bounded exception, at most +4 (two fields) | agent owner |
| `crates/jcode-app-core/src/server/reload.rs` | 680 | no | Bounded exception, net shrink (per-session firing removed) | phase 05 |
| `crates/jcode-app-core/src/server/client_processing.rs` | 987 | not checked | Bounded exception, no growth (signal type) | phase 05 |
| `crates/jcode-app-core/src/server/runtime_commands.rs` | 1160 | not checked | Bounded exception, net shrink (check moved to the manager) | phase 10 |
| `crates/jcode-app-core/src/server/client_actions.rs` | 1240 | yes | Bounded exception, no growth (`!cmd` call) | phase 10 |
| `crates/jcode-app-core/src/server/state.rs` | 1144 | not checked | Bounded exception, no growth (handle signal type) | phase 05 |
| `crates/jcode-app-core/src/tool/bg.rs` | 1168 | yes | Bounded exception, no growth; phase 10 extracts it when adding actions | phase 10 |
| `crates/jcode-app-core/src/tool/remote_exec.rs` | 585 | yes | Bounded exception, at most 600: one cohesive worker client and server; re-review if it grows past 600 | phase 04 |
| `crates/jcode-app-core/src/server/client_lifecycle.rs` | 3987 (exception max 3973) | existing exception | Already 14 lines over its bounded exception at baseline; phase 00 G2 renews the decision and phase 05 integrates the file (K35); this phase's map type change is a patch against phase 05's extraction, no growth | application-server (existing record kept, K33) |
| `crates/jcode-app-core/src/tool/batch.rs` | 368 | no | Header only | phase 04 |
| `crates/jcode-app-core/src/server/input_shell_output.rs` | 47 | no | Header | phase 04 |
| `crates/jcode-tui/src/tui/app/input/shell_commands.rs` | 94 | no | Header | phase 04 |
| `crates/jcode-agent-runtime/src/lib.rs` | 291 | no | Header | phase 04 |
| `crates/jcode-tool-core/src/lib.rs` | 332 | no | Header | phase 04 |

Mechanical-rename sites of L04-08 (struct literals naming `graceful_shutdown_signal`, mostly tests) get no header change unless they are otherwise edited; the gate checks changed files, so each one in the rename commit receives its header through `render_headers.py` in that commit.

## 11. Handoffs and completion gates

Milestone outputs for [milestone-graph.json](milestone-graph.json):
- **B1:** every bash path spawns through `OwnedCommand`; status files carry `processes`; abort before registration kills the tree (S10, S11).
- **B2:** residual adoption with ports on macOS, Linux and Windows (S1 to S5).
- **B3:** `TurnCancelSignal` and the generation-counted `ServerReloadSignal` in use everywhere; `prepare_live_tasks_for_reload` with foreground-run conversion, and `readopt_persisted_tasks` with the reload notice (S6 to S9, S20, S21).
- **B4:** `cancel_session`, `transfer_session`, `cancel_owned`, `retain`, group-aware detached liveness, the `lifetime` parameter (S12 to S15).
- **B5:** `batch`, `remote_exec`, `!cmd` and `bg` under ownership (S16, S17).
- **B6:** extraction, headers, ownership records, test split, CI cohorts and escape tests (S18, S19, gate green on the touched scope), and the FreeBSD tests of L04-25 and L04-26 (S1, S3, S5f, S12, S15, S18 and S22 on FreeBSD).

Handoffs:
- To phase 05 (S1, S4): `cancel_session`, `transfer_session` (task re-key only; phase 05 calls `transfer_owner`, K15), `prepare_live_tasks_for_reload` to be called after `prepare_handoff()` and before exec (K18), `readopt_persisted_tasks`, and the `server.rs` and `reload.rs` patches.
- To phase 10 (U2): `retain`, `cancel_owned`, residual role in status JSON.
- To phase 00: the `ci.yml` cohort patch (L04-23).
- To phase 13: the S-rows above as qualification checks for F01, F03, F05 to F09 and F25, the macOS double-fork measurement and the FreeBSD fork-loop escape measurement (F-2, L04-26).

Contract changes this phase requested, all settled in [README](README.md) section 9 and [FINDINGS](FINDINGS.md):
1. Graph edges R3 to B2 and T5 to B6: added (README section 9.6).
2. `OwnedChild::control() -> ChildControl`: K03.
3. `live_members(record_id)` and `adopt_residual(record_id, owner)` computing survivors itself: K12.
4. Windows `Detach` semantics and job handle transfer: K04; Windows exit codes: K05.
5. Signals: README section 3.3 (one process-wide `ServerReloadSignal` with a generation counter, `ToolContext.stop_signals`) and K19.
6. `ReapReason` variants: K10.
7. F12 wording: updated in FINDINGS. README root cause 1 still says agent turns use the reload-persistable path; section 3.1 of this file records that only headless sessions do, and both paths leak at a normal exit.
8. `transfer_session` re-keys tasks only: K15. Reload quiesce and foreground conversion: K18.

Completion gate: all S-rows green in CI on their OSes, `python3 -m scripts.architecture.check --changed-from <base>` green on the touched scope, both size budget scripts green, `rg graceful_shutdown crates/` empty, and the runtime verification of section 9 done on macOS and Linux with a private socket, and on FreeBSD in the VM with a private socket and isolated `JCODE_HOME`.
