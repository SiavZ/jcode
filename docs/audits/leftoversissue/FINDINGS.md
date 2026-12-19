# Findings ledger

Each finding has exactly one owning phase and milestone. Other phases may contribute work, but the owner proves the finding is closed. Sources are the research reports in [research/](research/). Phase 13 traces every row to a passing qualification check.

| ID | Finding | Source | Owner phase | Milestone |
| --- | --- | --- | --- | --- |
| F01 | A normal foreground exit never signals the command's process group. The reload-persistable path deletes its status files, so `cmd &` children get PPID 1 with no record. | 01 R1, 03 rank 1 | [04](04-shell-execution-ownership.md) | B2 |
| F02 | No session-end path cancels the session's background tasks or kills its processes. | 01 R2, 02 section 3, 03 rank 3 | [05](05-session-and-server-lifecycle.md) | S1 |
| F03 | Turn cancel uses the reload `graceful_shutdown` signal. A cancelled foreground bash becomes a `detached: true` record that no reconcile path ever kills. | 01 R2 | [04](04-shell-execution-ownership.md) | B3 |
| F04 | SIGTERM, idle and temp-server daemon exits call `std::process::exit` with no process cleanup. | 01 R3, 02 section 3 | [05](05-session-and-server-lifecycle.md) | S2 |
| F05 | `abort_live_tasks_for_reload` does not terminate handed-off groups. An idle session's auto-backgrounded bash survives a reload with no record. | 01 R4 | [04](04-shell-execution-ownership.md) | B3 |
| F06 | PGID and process identity are not persisted for spawned or adopted tasks (`pid: None`). | 01 R5 | [04](04-shell-execution-ownership.md) | B1 |
| F07 | Detached records never expire, and their liveness is judged by the leader only. | 01 R6 | [04](04-shell-execution-ownership.md) | B4 |
| F08 | `run_in_background` has no default timeout. Its group is killed only on abort, timeout or cancel, never after a normal shell exit. | 01 R7, 03 rank 6 | [04](04-shell-execution-ownership.md) | B4 |
| F09 | A tool future aborted before timeout or reload registration drops `HandoffProcess` and orphans the shell unrecorded. | 03 rank 7, 01 2.1.5 | [04](04-shell-execution-ownership.md) | B1 |
| F10 | Processes that call `setsid` or double-fork (including `chrome_crashpad_handler`) escape every group signal. | 01 2.1.6, 03 3.4, 04, 04b | [02](02-lineage-tracking.md) | T5 |
| F11 | Windows has no Job Object. Tree kill is best-effort `taskkill /T /F`, and the requested signal is ignored. | 01 2.4, 03 section 9 | [01](01-process-primitives-crate.md) | X2 |
| F12 | No test covers these leak scenarios. The grandchild-cleanup test (`bash_tests.rs:1401`) is `#[cfg(unix)]`, but no CI step runs app-core bash tests on any OS: the only bash filter (`ci.yml:458`) matches no test. | 01 2.5 | [00](00-engineering-standards-and-governance.md) | G1 |
| F13 | The daemon never runs the crash scan and does not sweep session-owned processes at startup. | 02 Q3, Q4 | [05](05-session-and-server-lifecycle.md) | S3 |
| F14 | Several session-end paths bypass `remove_session_entry`:<br>- `remove_detached_source_if_unclaimed`;<br>- disk-only close;<br>- crash relabel;<br>- the busy-lock branch of the idle reaper. | 02 section 3, section 4 | [05](05-session-and-server-lifecycle.md) | S1 |
| F15 | Overnight runs never close their session, and ambient early-error returns skip `mark_closed`. The session-end trigger therefore never fires for them. | 02 section 3, Q6 open 7 | [05](05-session-and-server-lifecycle.md) | S5 |
| F16 | Resume renames session ids and `/clear` replaces sessions, so ownership must follow both. | 02 section 5 | [05](05-session-and-server-lifecycle.md) | S4 |
| F17 | `active_pids` records one owner PID per session (the daemon in server mode), and `session_active_pids.rs` is dead code. Neither can serve as a process ledger. | 02 Q4 | [03](03-ownership-ledger-and-supervisor.md) | O3 |
| F18 | One shared scratch directory serves every session. Pruning is age-based, its busy check reads `/proc` only (a no-op on macOS), and it ignores Chrome `SingletonLock`. | 02 Q5 | [08](08-scratch-isolation-and-retention.md) | D2 |
| F19 | Swarm workers' processes are not tied to the worker session ending (giraffe was closed by the idle reaper, eagle by a coordinator stop). | 02 section 1, section 3 | [05](05-session-and-server-lifecycle.md) | S5 |
| F20 | Pooled MCP servers are never stopped at refcount 0. There is no crash cleanup, the macOS `inherited_children` marker check is stubbed, and daemonizing grandchildren escape. | 03 section 4 | [06](06-service-and-provider-processes.md) | V1 |
| F21 | The Claude Code provider CLI is signalled by PID only and has no group of its own. Its MCP servers and Bash children sit in the server's PGID. | 03 section 4, rank 4 | [06](06-service-and-provider-processes.md) | V2 |
| F22 | The browser bridge session daemon is never stopped on session close, and stale pid files are never swept. | 03 3.3 | [06](06-service-and-provider-processes.md) | V3 |
| F23 | chatgpt-web Chrome has no PID file or startup reap, and its crashpad handler escapes the group. | 03 3.4 | [06](06-service-and-provider-processes.md) | V3 |
| F24 | LSP servers run without a process group, so their grandchildren survive a kill. | 03 section 5 | [06](06-service-and-provider-processes.md) | V3 |
| F25 | `!cmd` input shells (server and TUI) have no timeout, kill or group. | 03 rank 8 | [04](04-shell-execution-ownership.md) | B5 |
| F26 | Observer hooks are setsid'd, unbounded and never killed. | 03 section 6 | [06](06-service-and-provider-processes.md) | V3 |
| F27 | Lower-risk spawn sites need ownership: voice dictation, the mobile runner, the selfdev build queue, debug testers, the terminal-launch hook, the SDK launch path (no setsid on Unix) and the CLI debug path. | 03 rank 12 | [06](06-service-and-provider-processes.md) | V3 |
| F28 | Spawn and kill helpers are duplicated across `platform.rs`, the bash tool, hooks, MCP, voice, cloud git, SSH transport, desktop-open, companion autostart and the SDK. | 03 section 8 | [01](01-process-primitives-crate.md) | X3 |
| F29 | No jcode tool provides a CDP endpoint, so agents hand-launch Chrome on fixed ports that collide across workers. | 03 3.5, incident | [07](07-managed-browser-endpoint.md) | W1 |
| F30 | No tool description, prompt or advisory steers agents away from hand-launched browsers and unowned dev servers. | 03 3.5 | [07](07-managed-browser-endpoint.md) | W2 |
| F31 | There is no process list or kill surface (`/ps`, CLI, typed wire request or event). | 05 section 6 | [10](10-user-client-and-api-surfaces.md) | U2 |
| F32 | There is no resource governance: no CPU-hot detection, no caps and no port attribution. The incident cost about 13 cores for days. | 04 Q9, incident | [09](09-resource-governance.md) | R1 |
| F33 | Existing installs already hold leaked processes: reload wrappers since 2026-11-23, dev servers and Chrome profiles in the shared scratch. | 01 2.3.4, 03 rank 2 | [12](12-migration-compatibility-and-legacy-cleanup.md) | M2 |
| F34 | `platform.rs` process primitives lack identity (start time), tree enumeration and parent-death binding. | 05 section 7, 03 section 8 | [01](01-process-primitives-crate.md) | X2 |
| F35 | Touched files lack headers, ownership records and extraction decisions:<br>- `bash.rs`, 1486 lines;<br>- `background.rs`, 1863 lines;<br>- `server.rs`, 2192 lines;<br>- `browser.rs`, 1385 lines;<br>- `platform.rs`, 522 lines;<br>- others listed in 03 section 8. | 05 section 8, 03 section 8 | [00](00-engineering-standards-and-governance.md) | G2 |
| F36 | Windows tests compile in CI but do not run. The 19 "targeted Windows tests" run `cargo test --lib` without `-p` (`ci.yml:623`), so each runs zero tests and passes; the Windows tree-kill test never runs. | 05 section 4 | [00](00-engineering-standards-and-governance.md) | G1 |
| F37 | Stored PIDs are signalled without an identity check (for example `terminate_detached_groups` on stale status files), so a reused PID could be killed. | 01 section 5, 03 section 9 | [03](03-ownership-ledger-and-supervisor.md) | O4 |
| F38 | `jcode server stop --force` (there is no `kill` or `restart` subcommand, `src/cli/args.rs:841-907`) signals the server PGID only, which misses every child with its own group (MCP servers, bash tasks, setsid'd children), and SIGKILLs at a fixed deadline that can cut the save drain. | 03 section 6 | [05](05-session-and-server-lifecycle.md) | S2 |
| F39 | More than one daemon can serve sessions from the same `JCODE_HOME` (a coordinator's marker pointed at a second daemon). The ledger must be keyed by daemon instance and safe under concurrent daemons. | 02 open question 9 | [03](03-ownership-ledger-and-supervisor.md) | O4 |
| F40 | Wedged or stopped processes ignore SIGTERM, as the incident's Chromes did, so escalation to SIGKILL must not depend on cooperation. | incident, 04 Q6 | [01](01-process-primitives-crate.md) | X2 |
| F41 | The `bg` tool's `cancel` does not check which session owns a task, so an agent can cancel another session's task by id (`crates/jcode-app-core/src/tool/bg.rs:390-411`). | phase 10 writer | [10](10-user-client-and-api-surfaces.md) | U2 |
| F42 | On Windows the daemon is spawned with plain `cmd.spawn()` and shares the client's console (`src/cli/dispatch.rs:1494-1498`). Closing that console, logging off or shutting down ends the daemon without cleanup, because tokio's handler returns at once. | phase 01 writer, rev05 | [05](05-session-and-server-lifecycle.md) | S2 |
| F43 | An exec reload aborts other sessions' foreground runs (`reload.rs:218`) and then execs (`:272`), with no point where a run can hand its process tree to the successor. Only running swarm members are waited for (`:529`, `:556-561`). | rev04 | [05](05-session-and-server-lifecycle.md) | S4 |
| F44 | Debug `clear` changes the agent's session id but not its session-map key, so processes moved to the new id would never be ended. | rev05 | [05](05-session-and-server-lifecycle.md) | S4 |
