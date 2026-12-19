# 04b Prior art and OS verification (gap fill for 04)

Date 2026-12-01. Method: three sub-agents fetched the pages and source files below; the parent merged them. Source line numbers are from default-branch HEAD on that date (drift is possible) except process-wrap, which is pinned to tag v11.0.0. Tags: CONFIRMED, CORRECTED, UNVERIFIED (page read but silent, or not read). No fix plan here.

jcode has no `rust-version` in Cargo.toml and no rust-toolchain file (checked locally); local rustc is 1.99.0, edition 2024.

## 1. Prior art

Raw base: https://raw.githubusercontent.com/<repo>/<ref>/<path> (add `#Lnn` on the GitHub blob page).

### 1.1 VS Code, node-pty
- Tree kill helper `killTree`: microsoft/vscode `src/vs/base/node/processes.ts` L148-180; `spawnProcessTreeTerminator` L185-200. Windows: `taskkill.exe /T [/F] /PID` (L187-193), a pid-graph walk, no Job Object. Unix: `/bin/sh terminateProcess.sh <pid> <15|9>` (L197); `src/vs/base/node/terminateProcess.sh` L6-13 is a recursive `pgrep -P` walk, children first. No group signal, so a child already reparented to init is missed. Users found by search: debug adapter, MCP stdio, agentHost, update service; NOT the terminal.
- Terminal kill: `src/vs/platform/terminal/node/terminalProcess.ts` `_kill()` L400-419 calls node-pty `kill()` (not `killTree`). `shutdown(immediate)` L472-492; graceful path force-kills after `MaximumShutdownTime = 5000` ms (L41-43). Windows throttles kill/spawn to 250 ms (L48-60, 422-436) and skips immediate kill for conhost hang (issue 71966, L27-40).
- node-pty Unix `src/unixTerminal.ts`: `destroy()` closes master then SIGHUP to shell (L235-247); `kill(signal)` is `process.kill(this.pid, signal || 'SIGHUP')`, single pid only (L249-254). Native `src/unix/pty.cc`: `forkpty` (L465), `execvp` (L508), macOS spawn uses `POSIX_SPAWN_SETSID` (L785-788). An explicit `TIOCSCTTY` was not found in pty.cc (comes from forkpty/libc).
- node-pty Windows `src/windowsPtyAgent.ts` `kill()` L206-232: without the conpty DLL, lists console process list via a forked helper and `process.kill` each pid, then native kill.
- Lifetime: `ptyService.ts` dispose calls `pty.shutdown(true)` on every pty (L166-172); persistent sessions (`PersistentTerminalProcess`) shut down after `reconnectConstants.graceTime`/`shortGraceTime` with no reconnect (L824-830); `isOrphaned()` L1013-1017. Orphan/persistent session listing L426-431 (a reconnect list, not a kill UI).
- Dev servers: they are terminals the user sees; nothing is auto-killed except at pty host dispose or grace expiry.
- UNVERIFIED: behaviour when the pty host is SIGKILLed/crashes (no PDEATHSIG seen); the task system's terminate path (`terminalTaskSystem.ts` not read; tasks run in terminals so probably the terminal kill path, inferred).

### 1.2 OpenAI Codex codex-rs (github.com/openai/codex, main)
- `codex-rs/core/src/spawn.rs`: comment L100-103 (shell-tool children should die if Codex dies, even SIGKILL); `detach_from_tty()` in `pre_exec` (L106-111); Linux `set_parent_death_signal` (L114-119); macOS closes inherited fds (L121-123); `kill_on_drop(true)` L146.
- `codex-rs/utils/pty/src/process_group.rs`: `prctl(PR_SET_PDEATHSIG, SIGTERM)` L30 plus `getppid() != parent_pid` race check L34-36; `detach_from_tty` = `setsid()` L52; `set_process_group` = `setpgid(0,0)` L74; `killpg(..., SIGKILL)` L105, L270; SIGTERM variant L233, L240.
- `codex-rs/core/src/exec.rs`: pgid = `child.id()` L994 (valid because setsid made it leader); timeout -> group kill + `start_kill` L1005-1006; cancel -> SIGTERM group, wait `CANCELLATION_TERMINATION_GRACE_PERIOD`, then SIGKILL L1015-1040; ctrl_c group kill L1048; drain failure group kill L1122.
- PTY/pipe: `utils/pty/src/pty.rs` `setsid()` L709; kills at L95-107, L130-131; `pipe.rs` L68-71. `posix_child.rs` `POSIX_SPAWN_SETSID` (L36, L217), `Drop` SIGKILL+reap L378-401. `child_reaper.rs` reaps only the dropped child (zombie reaper), not descendants.
- Windows: `utils/pty/src/win/job.rs` Job Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` (L32, L81, L93), `TerminateJobObject` L23. (Correction to 04: Codex does have a Windows job.)
- Long-lived sessions: `core/src/unified_exec/mod.rs` L78 `MAX_UNIFIED_EXEC_PROCESSES = 64`; `process_manager.rs` prunes the oldest when full (L1315-1359, L1764-1810); `terminate_all_processes` L1837-1853, called from `core/src/tasks/mod.rs` and `core/src/session/handlers.rs` (found by search, callers not read).
- Linux sandbox: `linux-sandbox/src/bwrap.rs` `--new-session --die-with-parent` (L271-272, L340-341), `--unshare-pid` (L289, L349); vendored bubblewrap sets `PR_SET_CHILD_SUBREAPER` (`vendor/bubblewrap/bubblewrap.c` L3144). Inside the sandbox the PID namespace kills setsid escapees when bwrap init dies.
- Does anything reap setsid escapees? Outside bwrap: no subreaper, cgroup or descendant scan found in non-vendored code (search for subreaper/cgroup hit only vendored bwrap, docs and one sandbox test). On macOS (Seatbelt, no pid namespace) an escapee survives timeout kill and a Codex crash; PDEATHSIG is Linux-only and direct-child only. Not every file was read.
- UI: no process list/kill UI examined.

### 1.3 watchexec, process-wrap, cargo-watch
- watchexec supervisor `crates/supervisor/src/command/conversions.rs` L52-72: wraps in `KillOnDrop`; `session: true` -> `ProcessSession`, `grouped: true` -> `ProcessGroup::leader()` on Unix; `JobObject` on Windows for grouped/session; optional `ResetSigmask`. `command.rs` L55-70: session implies grouped, unsupported on Windows.
- `job/task.rs`: `Stop` = `child.kill()` then `wait()` (L239-260); `GracefulStop{signal,grace}` signals, starts a timer (L272-285), forced `child.kill()` when it fires (L304); a paused group gets SIGCONT via `killpg` before graceful stop (L789-801). CLI default stop signal SIGTERM (`crates/cli/src/args/command.rs` L173), `--stop-timeout` 10 s (L207), force-kill after (L218-219).
- process-wrap v11.0.0 kill paths: see section 3.
- cargo-watch is archived (branch `8.x`, README L13, L22 points to bacon/watchexec); it pins watchexec lib 1.17.2 (`Cargo.toml` L32), whose `lib/src/run.rs` (tag lib-v1.17.2) uses `group_spawn()` from command-group when `use_process_group` (L293), default signal SIGTERM (L331), restart = signal, wait, respawn (L349-351). command-group 1.0.8 internals UNVERIFIED (presumably killpg / Job Object).
- Neither reaps setsid escapees; both rely on group/job membership.

### 1.4 OpenHands
- V0 `openhands/runtime/utils/bash.py` is gone from OpenHands/OpenHands main (404). V1 is https://github.com/OpenHands/software-agent-sdk.
- Terminal backends (tmux, PTY, Windows) under `openhands-tools/openhands/tools/terminal/terminal/`. `terminal_session.py`: states INTERRUPTED / NO_CHANGE_TIMEOUT / HARD_TIMEOUT (L45-47), handlers L410, L450, `interrupt()` L234 (tmux sends `C-c`, `tmux_terminal.py` L487-500); an unresponsive terminal is closed (L525) and recreated.
- tmux: each terminal owns its tmux server (`_new_owned_session` L154, `mark_socket_owner` L108); `close()` kills session then server (L352-371); pane pool kills only its window (`tmux_pane_pool.py` L56), pool close kills all (L157).
- PTY: `subprocess_terminal.py` `preexec_fn=os.setsid` L176; `close()` writes `exit`, waits 2 s, `killpg` SIGTERM then SIGKILL (L228-250).
- Agent server `openhands-agent-server/openhands/agent_server/bash_service.py`: `create_subprocess_shell(..., start_new_session=True)` L330-338; `os.killpg` helper L288-294; `stop_bash_command` L476; `close()` L611-620 cancels tasks and clears dicts, no direct kill seen (cleanup of cancelled task about L429 not traced).
- No user process list/kill UI found. Container teardown behaviour UNVERIFIED (V0 source unavailable).

### 1.5 Goose (block/goose, Rust)
- `crates/goose/src/agents/platform_extensions/developer/shell_process.rs`: `kill_on_drop(true)` (L12-23); Unix `process_group(0)` L65, kill = `libc::kill(-pgid, SIGKILL)` L77; Windows Job Object (L94-183) with `CREATE_SUSPENDED`, `AssignProcessToJobObject`, kill-on-close (L123), `TerminateJobObject` L155.
- Key design: `wait()` (L25-32) disarms the tree guard; comment "Successful shell exit may leave deliberately backgrounded work alive." So after a normal exit, background work survives on purpose. `kill()` L34, `Drop` terminates only if still armed (L43-48). Timeout and cancellation both call `process.kill()` (`shell.rs` about L470-482); spawn at L446; stdin null L440.
- No `setsid` (only `process_group(0)`), so escapees are not covered. MCP extension child cleanup and any process list UI UNVERIFIED.

### 1.6 Aider (Aider-AI/aider)
- `aider/run_cmd.py`: non-TTY `subprocess.Popen(shell=True, ...)` L62-73, read loop, `wait()` L75-84, no new session/group/kill. TTY path `pexpect.spawn(shell, ["-i","-c",command])` L116, `interact` L124, `close` L127. Synchronous only; no background support, no exit cleanup. `aider/coders/shell.py` not read.

### 1.7 Cline and Roo Code
- Cline (`cline/cline`, `apps/vscode/src/`): VS Code terminals with shell integration (`hosts/vscode/terminal/VscodeTerminalManager.ts`, `VscodeTerminalProcess.ts`). Cancel writes `\x03` (`sendInterrupt` L305-317; comment: VS Code exposes no API to kill a terminal's foreground process). "Proceed While Running": `continue()` L543, `detach()` L553-569. `utils/process-termination.ts` tree-kill: SIGTERM then SIGKILL after 2000 ms (L33-54), `taskkill /T /F` on Windows. Newer SDK `sdk/packages/core/src/extensions/tools/executors/bash.ts`: `detached: !isWindows` L737, kill ends `process.kill(-childPid, "SIGKILL")` L813, persisted detached-command logs with retention, PID plus start-token check against reuse (about L205-213); `sdk/examples/plugins/background-terminal.ts` `detached: true` L191-193, `unref()` L251.
- Roo (`RooCodeInc/Roo-Code`, `src/integrations/terminal/`): `ExecaTerminalProcess.ts` execa, `stdin: "ignore"`, not detached (L42-54); `abort()` L162 SIGKILLs the pid and every child from `ps-tree` (L198-215). `extension.ts` L296-301 deactivate calls `TerminalRegistry.cleanup()` which only disposes listeners/temp dirs (`TerminalRegistry.ts` L272-277); no process kill seen.
- No process list/kill UI in either beyond the VS Code terminal list.

### 1.8 Claude Code (public docs and CHANGELOG, https://github.com/anthropics/claude-code/blob/main/CHANGELOG.md; line numbers are from the fetched copy)
- Docs https://code.claude.com/docs/en/interactive-mode: L324 "Background tasks are automatically cleaned up when Claude Code exits. On macOS and Linux, when you stop a background task from `/tasks` or Claude Code stops it at exit, processes that detached from the task's shell, such as ones started under `setsid` or `timeout`, stop too". L325 backgrounded sessions keep tasks. L326 tasks killed if output exceeds 5 GB. L327 on macOS/Linux tasks stopped at critical memory pressure after 30 min idle. L331 a subagent's background command ends with the subagent. L316/L318 `Ctrl+B`; timeout auto-backgrounds (not for `sleep`).
- Changelog: 2.1.257 (L6113) "Fixed background commands that detach from their shell (for example under `timeout` or `setsid`) surviving a task stop or Claude Code exit". 2.1.300 (L3210) exit force-kills background commands still running 1.5 s after being asked to stop; (L3165) SessionEnd hooks fix. 2.1.333 (L178) SDK sessions end background commands once the host is gone (`CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS=0` opts out). 2.1.160 (L8105) teardown sends SIGTERM to shell subprocesses before SIGKILL. 2.1.285 (L4430) / 2.1.288 (L4128) background time limit (default 30 min, max 2 h) only for unattended sessions. 2.1.274 (L5315) stopped only when memory is critically low. 2.1.271 (L5480) no second copy of a still-running dev server after compaction. 2.1.328 (L958) Code Mode dev servers are background tasks shown in `/tasks`. 2.1.331 (L457) workflow agent leftovers fix.
- Process list/kill UI: `/tasks` and `TaskStop` (`tools-reference.md` L192, L68). `/bashes` and `KillShell` do not appear in the current docs/changelog (historical names UNVERIFIED). Env: `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS` (`env-vars.md` L242), `CLAUDE_CODE_DISABLE_BG_SHELL_PRESSURE_REAP` (L246).
- The mechanism for catching detached children is closed source and undocumented.

## 2. OS claims re-verified

| Claim | Result | Evidence |
|---|---|---|
| PR_SET_CHILD_SUBREAPER since 3.4, orphans reparent to nearest living subreaper ancestor, not inherited by fork/clone, kept over execve | CONFIRMED | https://man7.org/linux/man-pages/man2/PR_SET_CHILD_SUBREAPER.2const.html |
| `/proc/pid/task/tid/children` needs CONFIG_PROC_CHILDREN | UNVERIFIED (not on the man page; kernel proc docs, partly read, say the list "doesn't guarantee to provide precise results and some children might be skipped", so it is racy) | https://docs.kernel.org/filesystems/proc.html |
| PR_SET_PDEATHSIG: "parent" is the creating thread; cleared for fork child; cleared on exec of set-uid/gid, kept across normal exec | CONFIRMED | https://man7.org/linux/man-pages/man2/PR_SET_PDEATHSIG.2const.html |
| `cgroup.kill`: write `1`, SIGKILL to cgroup and descendants | CONFIRMED | https://docs.kernel.org/admin-guide/cgroup-v2.html |
| `cgroup.kill` Linux 5.14 | CONFIRMED indirectly (merged to cgroup `for-5.14` May 2021; the doc page gives no version) | https://lore.kernel.org/all/874kfaha3t.fsf@meer.lwn.net/T/ |
| `cgroup.kill` "atomic" | CORRECTED: docs do not say atomic; they say it "will deal with concurrent forks appropriately and is protected against migrations". Threaded cgroups: EOPNOTSUPP | cgroup-v2 page |
| Unprivileged use needs a delegated subtree | PARTLY: docs say delegation = write access to the directory and `cgroup.procs`, `cgroup.threads`, `cgroup.subtree_control`; `cgroup.kill` permission not named (only first ~100k of 143k chars read) | cgroup-v2 page |
| `systemd-run --user --scope` | CONFIRMED: creates a transient `.scope` run by systemd-run itself as parent, talks to the user manager; `--remain-after-exit` incompatible with `--scope` | https://www.freedesktop.org/software/systemd/man/latest/systemd-run.html |
| Scope stop kills all via KillMode | CONFIRMED in part: scope lifetime = existence of at least one process; KillMode default `control-group`; SIGKILL after `TimeoutStopSec` (SendSIGKILL default yes). systemd-run page itself is silent on this | https://www.freedesktop.org/software/systemd/man/latest/systemd.scope.html , .../systemd.kill.html |
| User scope fate at last logout | UNVERIFIED. Implied: it belongs to the user manager, so it lives while the manager lives; `enable-linger` keeps the manager after logout. `KillUserProcesses` upstream default yes (distros often ship no, not checked) | .../loginctl.html , .../logind.conf.html |
| `pidfd_open` 5.3; `pidfd_send_signal` 5.1; `CLONE_PIDFD` 5.2; `pidfd_getfd` 5.6 | CONFIRMED. Extras: PIDFD_NONBLOCK 5.10, PIDFD_THREAD 6.9. `pidfd_send_signal` works on non-children; `waitid` on a pidfd only for children | https://man7.org/linux/man-pages/man2/pidfd_open.2.html , pidfd_send_signal.2.html , clone.2.html |
| glibc wrapper | CORRECTED (new): man pages still say none, but glibc 2.36 NEWS adds `pidfd_open`, `pidfd_getfd`, `pidfd_send_signal`; older glibc needs `syscall(2)` (rustix does raw syscalls) | https://raw.githubusercontent.com/bminor/glibc/glibc-2.36/NEWS |
| `KILL_ON_JOB_CLOSE`: all processes terminate when the last job handle closes; needs `JOBOBJECT_EXTENDED_LIMIT_INFORMATION` | CONFIRMED | https://learn.microsoft.com/en-us/windows/win32/api/winnt/ns-winnt-jobobject_basic_limit_information |
| Nested jobs since Windows 8 / Server 2012 | CONFIRMED | https://learn.microsoft.com/en-us/windows/win32/procthread/job-objects |
| Pre-Win8: assigning a process already in a job fails ERROR_ACCESS_DENIED; also fails if job terminating, or active-process limit hit | CONFIRMED | https://learn.microsoft.com/en-us/windows/win32/api/jobapi2/nf-jobapi2-assignprocesstojobobject |
| Children created via CreateProcess join the job by default | CONFIRMED (same page) | job-objects page |
| Assignment race: child spawned before assignment is outside the job | Not stated explicitly by the docs; follows from inheritance-at-creation. Docs point to CREATE_SUSPENDED: primary thread suspended until `ResumeThread` | https://learn.microsoft.com/en-us/windows/win32/procthread/process-creation-flags |
| BREAKAWAY_OK vs SILENT_BREAKAWAY_OK | CONFIRMED: BREAKAWAY_OK frees only children created with `CREATE_BREAKAWAY_FROM_JOB`; SILENT_BREAKAWAY_OK frees all children, no flag needed | jobobject_basic_limit_information page |
| "`CREATE_BREAKAWAY_FROM_JOB` without BREAKAWAY_OK makes CreateProcess fail" (04 Q4) | UNVERIFIED: docs only say "the job must set `JOB_OBJECT_LIMIT_BREAKAWAY_OK`"; do not say fail vs ignore. Treat 04's "fails" as likely, not documented | process-creation-flags page |

## 3. process-wrap 11.0.0 (https://github.com/watchexec/process-wrap, tag v11.0.0, files identical to main for those cited)

- Reaps descendants that called setsid? No. `ProcessGroupChild` reaps with `waitpid(-pgid, ...)` (`src/tokio/process_group.rs` L138); `ProcessSession` is `setsid()` in `pre_exec` (`src/tokio/process_session.rs` L41) then reuses `ProcessGroupChild` with pgid = child pid (L68). No subreaper, no cgroup. A grandchild that does its own setsid/setpgid is neither signalled nor reaped.
- Kill: `start_kill` = `killpg(pgid, SIGKILL)` (`process_group.rs` L122-124, L184); `signal(sig)` = killpg (L239-241). `wait` awaits the leader, then `waitpid(-pgid, WNOHANG)` up to 9 times, then blocks in `spawn_blocking` until ECHILD (L188-213). Consequence: a group member that outlives the leader and never exits makes `wait` block indefinitely. `try_wait` L217-236.
- JobObject uses CREATE_SUSPENDED: yes. `job_creation_flags` returns `user_flags | CREATE_SUSPENDED` and records `resume_after_assignment` (`src/windows.rs` L64-67); applied in `job_object.rs` L83-84; `AssignProcessToJobObject` at `windows.rs` L259 via `wrap_child` (`job_object.rs` L121); resume after assignment at `job_object.rs` L129-135, `resume_threads` `windows.rs` L278 (ToolHelp snapshot, ResumeThread; source calls it "a pretty terrible hack"). This closes the assignment race.
- KILL_ON_JOB_CLOSE is set only when `KillOnDrop` is also registered (`windows.rs` L241-243). JobObject alone does not kill on drop. Never sets BREAKAWAY_OK or SILENT_BREAKAWAY_OK. `start_kill` = `job.terminate(1)` (`job_object.rs` L194). 11.0.0 `wait` loops on the completion port until the job is empty (L205-213).
- Meta (`Cargo.toml`): MSRV 1.88.0, edition 2024, license Apache-2.0 OR MIT. Default features: creation-flags, job-object, kill-on-drop, process-group, process-session.
- Dependencies by feature: `tokio1` -> nix (Unix only), futures, indexmap, tokio; process-group, process-session, kill-on-drop -> none extra; creation-flags -> `windows` (Win32_System_Threading); job-object -> `windows` (Win32_Security, ToolHelp, IO, JobObjects, Threading); optional tracing. Requirements: nix `^0.32.0` (features fs, poll, process, signal), windows `^0.62.2`, tokio `>=1.38.2`, futures `>=0.3.30`, indexmap `>=2.9.0`.
- Versus jcode `Cargo.lock`: nix is NEW (locked 0.29.0 and 0.31.3; a third copy at 0.32.0 would be added; libc compatibility with locked 0.2.191 not checked). windows 0.62.2 present, unifies. tokio 1.51.6, futures 0.3.31, indexmap 2.13.0, tracing 0.1.44 all satisfy. windows-sys unused by process-wrap. MSRV 1.88 vs jcode: no `rust-version` declared, local rustc 1.99.
- CHANGELOG 11.0.0 (2026-11-24): MSRV 1.88, nix 0.32.0, `PropagateThreadDeath` (tokio, std), shareable job handle, JobObject wait waits for all members, ProcessSession can respawn the same command. 10.0.0 (2026-08-24) has three breaking entries (type-safe stored operations, typed extension, panicking child accessors removed).

## 4. Corrections to 04

| 04 location | 04 said | Correct per this pass |
|---|---|---|
| Q8 VS Code row [UNSURE] | tasks use `terminateProcess` with `taskkill /T` on Windows and `kill -TERM` of the group on Unix | `killTree` (`processes.ts` L148-200): taskkill /T on Windows; on Unix a recursive `pgrep -P` walk via `terminateProcess.sh`, not a group kill. Terminals use node-pty `kill()` (SIGHUP to one pid), not `killTree`. |
| Q8 Codex row | "Linux-only `getppid()==1` parent-death check" | `PR_SET_PDEATHSIG(SIGTERM)` plus a `getppid() != parent_pid` check (`process_group.rs` L30-36), Linux only, direct child only. |
| Design 10 | Codex and Gemini only kill the process group | Codex also has a Windows Job Object with KILL_ON_JOB_CLOSE (`win/job.rs`), pid-namespace sandbox on Linux (bwrap), `Drop` SIGKILL in `posix_child.rs`, a 64-process cap with oldest-first prune, and a terminate-all path. Still nothing reaps setsid escapees outside bwrap (macOS none). |
| Q8 "OpenHands, Aider, Goose, Cline/Roo not researched"; Aider "synchronous" | not covered | Now covered in 1.4-1.7. Goose deliberately disarms its kill guard after normal exit. Roo's `cleanup()` does not kill processes. |
| Q8 Claude Code row | docs sentence, mechanism unknown | Confirmed with exact lines; changelog adds 1.5 s force-kill at exit (2.1.300), SIGTERM-then-SIGKILL teardown (2.1.160), fixes for setsid/timeout escapees (2.1.257), time limit only when unattended. `/bashes` and `KillShell` are not in the current docs; the list/kill UI is `/tasks` and `TaskStop`. |
| Q2 cgroup.kill | "atomically ... including ones forking during the kill" | Docs say only that concurrent forks are handled appropriately and it is protected against migrations; "atomic" is not stated. 5.14 is from the cgroup `for-5.14` merge, not the doc page. Fails on threaded cgroups (EOPNOTSUPP). |
| Q2 subreaper | "enumerate via /proc/.../children (CONFIG_PROC_CHILDREN)" | CONFIG_PROC_CHILDREN not verifiable on the cited pages; kernel docs say children listing may skip children unless the tasks are stopped/frozen. |
| Q2 pidfd | no glibc note | glibc >= 2.36 has wrappers; older needs raw syscall. Add: PIDFD_NONBLOCK 5.10, PIDFD_THREAD 6.9; `waitid` on pidfd only for children. |
| Q2 systemd scope | "dies when last session ends unless lingering [UNSURE]" | Still UNVERIFIED. Docs: scope lives while it has a process; user manager kept after logout only with linger. |
| Q4 breakaway | "leaving both unset blocks breakaway (CreateProcess fails)" | Docs say the job "must set BREAKAWAY_OK"; fail-vs-ignore not documented. SILENT_BREAKAWAY_OK frees children without any flag. |
| Q4 nested jobs, KILL_ON_JOB_CLOSE | MAN | Now CONFIRMED (read). Assignment race now documented by implication; CREATE_SUSPENDED pattern confirmed in process-wrap. |
| Q7 process-wrap row / Design 9 | "new deps needed are small"; fit High | Add: nix 0.32.0 is a third nix copy; `windows` 0.62.2 unifies; JobObject sets KILL_ON_JOB_CLOSE only with KillOnDrop; ProcessGroup `wait` can block forever on a surviving group member; no setsid-escapee reaping (confirmed). MSRV 1.88 not an obstacle (no rust-version in jcode). |

## 5. Not verified in this pass
VS Code crash behaviour of the pty host and the task system termination; OpenHands V0 runtime teardown; Goose MCP child cleanup; command-group 1.0.8 internals; remaining 43k chars of the cgroup-v2 page (delegation permissions for `cgroup.kill`); user scope behaviour at last logout; CreateProcess outcome for breakaway without BREAKAWAY_OK; nix 0.32 vs locked libc 0.2.191.
