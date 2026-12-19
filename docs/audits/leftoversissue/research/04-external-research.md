# 04 External research: process ownership and reaping

Date 2026-12-01, host macOS 26.6.2 (arm64). Evidence tags: [LOCAL] experiment run on this Mac; [FETCHED] page read this session; [MAN] standard man page or kernel doc cited by URL but not re-read this session (treat as high confidence, lower than FETCHED); [UNSURE] inference or unverified.

Scope: facts and prior art only. No fix plan.

## Q1 Unix fundamentals

- Process group (pgid) and session (sid): `setpgid(2)` moves a process into a group; `setsid(2)` makes the caller a new session leader and group leader with no controlling tty. `setsid` fails with EPERM if the caller is already a group leader, so Rust's `Command::process_group(0)` followed by `setsid` conflicts (a third-party crate notes it skips `setpgid` when it uses `setsid`) [MAN https://man7.org/linux/man-pages/man2/setsid.2.html; FETCHED search snippet from docs.rs processkit pgroup.rs].
- Any process can leave its parent's group or session at will (`setpgid` on itself, `setsid`) so `kill(-pgid, sig)` only reaches members that stayed. A killpg also cannot reach a process in a different session unless you know its pgid [MAN https://man7.org/linux/man-pages/man2/kill.2.html].
- [LOCAL] `Popen(start_new_session=True)` of `sleep`: pid=pgid=sid=child pid, PPID=spawner. `os.killpg(pid, SIGTERM)` terminated it. A grandchild that calls setsid has pgid != the leader's pgid and is missed by killpg.
- Double fork: the middle process exits, the grandchild is reparented to init (PID 1) or, on Linux, to the nearest subreaper. After that no ppid chain connects it to the supervisor [MAN https://man7.org/linux/man-pages/man7/credentials.7.html, https://man7.org/linux/man-pages/man2/prctl.2.html].
- Orphaned process group and SIGHUP: POSIX says when a process exit makes a group orphaned (no member has a parent in a different group of the same session) and any member is stopped, every member gets SIGHUP then SIGCONT. Running members get nothing. SIGHUP is also sent to the foreground group when a session leader with a controlling tty exits. A `setsid` process has no controlling tty, so neither path hits it. This is not a reaping mechanism for background daemons [MAN https://pubs.opengroup.org/onlinepubs/9799919799/functions/_Exit.html, https://man7.org/linux/man-pages/man7/credentials.7.html].
- Finding descendants that left the group: (1) re-walk the ppid tree periodically and remember pids (works only while the link is intact); (2) Linux subreaper makes orphans reparent to you; (3) Linux cgroup membership; (4) Windows job membership; (5) inherited marker (environment variable or unique argv/user-data-dir) found by scanning the process table; (6) macOS: scan for processes whose ppid is 1 and whose marker matches. There is no portable kernel feature that lists "all descendants ever" on macOS.

## Q2 Linux

- `PR_SET_CHILD_SUBREAPER` (3.4): the caller becomes the reparent target for orphaned descendants, so you `wait()` them and can enumerate via `/proc/<pid>/task/<tid>/children` (CONFIG_PROC_CHILDREN). It does not stop escapes by setsid. It only stops them from reaching init. Not inherited by fork children and only effective while the subreaper lives [MAN https://man7.org/linux/man-pages/man2/PR_SET_CHILD_SUBREAPER.2const.html].
- `PR_SET_PDEATHSIG`: signal is sent when the "parent" dies. Caveats [FETCHED https://man7.org/linux/man-pages/man2/PR_SET_PDEATHSIG.2const.html]: the "parent" is the thread that created the child, so if that thread exits (tokio worker thread, blocking-pool thread) the child is signalled while the process lives; cleared for the child of a fork; cleared on exec of set-uid/set-gid binaries; preserved across a normal exec. Needs a getppid check after prctl to close the race. Grandchildren are not covered unless each sets it. Chrome and node do not.
- cgroups v2 [MAN https://docs.kernel.org/admin-guide/cgroup-v2.html]: `cgroup.procs` lists member pids; a fork stays in the parent's cgroup so setsid and double fork do not escape. `cgroup.kill` (write 1; Linux 5.14) SIGKILLs every process in the subtree atomically, including ones forking during the kill. Unprivileged use needs a delegated subtree (systemd gives the user manager one with `Delegate=yes`). Without systemd or delegation an unprivileged process cannot create cgroups.
- systemd user scopes: `systemd-run --user --scope -p ... cmd` (or `StartTransientUnit` over D-Bus with a pid list) puts the command in a transient scope; `systemctl --user stop X.scope` kills the whole scope per `KillMode`, with `TimeoutStopSec` then SIGKILL (SIGTERM first). Requires `systemd --user` running and a user bus [MAN https://www.freedesktop.org/software/systemd/man/latest/systemd-run.html, https://www.freedesktop.org/software/systemd/man/latest/systemd.kill.html]. Absent in most containers, WSL1, Alpine/OpenRC. A scope dies when the user's last session ends unless lingering is enabled [UNSURE exact default].
- pidfd: `pidfd_open` (5.3), `pidfd_send_signal` (5.1), `CLONE_PIDFD` (5.2) give a stable handle that cannot refer to a recycled pid; a pidfd polls readable on exit even for non-children [MAN https://man7.org/linux/man-pages/man2/pidfd_open.2.html, https://man7.org/linux/man-pages/man2/pidfd_send_signal.2.html]. Opening the pidfd from a pid still races unless you verify start time before and after, or obtain it at spawn.
- `/proc` scanning: `/proc/<pid>/stat` field 22 starttime (clock ticks since boot), `/proc/<pid>/environ` readable for same uid (reflects initial env, not later setenv), `/proc/<pid>/cgroup`, `/proc/<pid>/status` NSpid and PPid [MAN https://man7.org/linux/man-pages/man5/proc.5.html].
- Containers: PID 1 must reap zombies and forward signals; Docker `--init` runs tini for that. Inside a container PID namespace, killing PID 1 kills every process in the namespace, an effective kill-all. Cgroup delegation depends on runtime (cgroupns, rootless) [FETCHED-by-search https://docs.docker.com/reference/cli/docker/container/run/#init, https://github.com/krallin/tini].

## Q3 macOS

No subreaper, no cgroups. What exists:

- libproc (`<libproc.h>`): `proc_listallpids`, `proc_listpids(PROC_PGRP_ONLY / PROC_ALL_PIDS)`, `proc_listchildpids(ppid, buf, size)` (direct children only), `proc_pidinfo(pid, PROC_PIDTBSDINFO, ...)` returning `struct proc_bsdinfo` with `pbi_ppid`, `pbi_pgid`, `pbi_start_tvsec`, `pbi_start_tvusec`, `pbi_uid`, `pbi_flags`; `proc_pidpath`. [LOCAL] all worked unprivileged on same-uid processes: `proc_pidinfo` returned 136 bytes; `proc_listchildpids(getpid)` returned the spawned child pid.
- `sysctl` `KERN_PROC` (`KERN_PROC_ALL`, `KERN_PROC_PGRP`, `KERN_PROC_PID`) returns `kinfo_proc` with `p_starttime`, `e_ppid`, `p_pgid`, tdev [MAN https://developer.apple.com/library/archive/ , XNU bsd/sys/sysctl.h; UNSURE no primary page fetched].
- `KERN_PROCARGS2` (mib 1,49,pid): argc, exec path, argv, then environ. Limits [LOCAL, important]:
  - Own-uid, unrestricted binary (`/opt/homebrew/bin/gsleep`): environment marker `JCODE_SESSION_ID=abc123` visible.
  - SIP-protected system binary (`/bin/sleep`): environ NOT returned (args visible).
  - Google Chrome 14x headless (hardened runtime, signed): launcher env `JCODE_SESSION_ID=zz9` NOT visible in the browser process nor 4 helper children. argv IS visible (a unique `--user-data-dir=/tmp/...` matched all 11 processes via `ps`).
  - pid 1 (launchd) returned EINVAL.
  - Inference [UNSURE, XNU `sysctl_procargsx` redacts env for code-signing restricted processes]: environment-marker attribution fails exactly for the processes that matter most (Chrome/Electron). A unique argv token works for Chrome, not for arbitrary dev servers.
- kqueue `EVFILT_PROC`: `NOTE_EXIT`, `NOTE_FORK`, `NOTE_EXEC`, `NOTE_EXITSTATUS`, `NOTE_SIGNAL`. [LOCAL] SDK `sys/event.h` line 356 states "NOTE_TRACK, NOTE_TRACKERR, and NOTE_CHILD are no longer supported as of 10.5". Corroborated by [FETCHED https://lists.apple.com/archives/darwin-kernel/2006/Sep/msg00056.html] (NOTE_TRACK bug thread). So you can register NOTE_FORK per process and, on the event, re-scan ppid to find the new child; racy, and NOTE_EXIT works on non-child pids of the same uid.
- Audit tokens and PID version (`pidversion`): audit token carries a pid-reuse-safe identifier but is obtained from a mach task port, Endpoint Security or XPC peer, not for arbitrary pids by an unentitled process [UNSURE; https://developer.apple.com/documentation/endpointsecurity]. Practical PID-reuse protection is start time.
- `responsibility_spawnattrs_setdisclaim` (private libsystem `posix_spawnattr` extension): detaches TCC "responsible process" attribution, makes a child its own responsible process. It is for permission attribution, not lifetime; using it would make jcode children less attributable [UNSURE, private API, no Apple doc].
- launchd / coalitions: launchd agents give `AbandonProcessGroup=false` (default) so launchd kills leftover group members when the job exits. Per-job control via `launchctl submit`/`launchctl bsexec` or a user LaunchAgent. Coalitions (`coalition_create`, XNU `bsd/kern/coalition.c`) are the closest cgroup analogue but are private/entitled [UNSURE, no public doc]. launchd-managed jobs survive supervisor crash (and can be removed on demand), which is a different ownership model than children.
- Most reliable attribution of escapees on macOS, from the above: record at spawn pid + start time (tvsec,tvusec) + pgid + session; keep a periodic snapshot of the descendant tree (children via `proc_listchildpids`, recursive) while links are intact; additionally mark with a visible argv token or well-known env marker. Env marker covers only non-restricted processes. A recorded pid with matching start time stays valid even after reparenting to PID 1. After crash restart, recovery by marker/argv scan of ppid==1 processes plus the persisted ledger.

## Q4 Windows

- Job objects [MAN https://learn.microsoft.com/windows/win32/procthread/job-objects]: `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` kills all members when the last handle closes, including when the supervisor crashes (handle closed by kernel). Child processes inherit the job automatically unless breakaway is allowed and requested. `TerminateJobObject` kills all members. Since Windows 8 jobs can nest, so a job inside another job works.
- Escape: `CREATE_BREAKAWAY_FROM_JOB` only works if the job sets `JOB_OBJECT_LIMIT_BREAKAWAY_OK` (or `SILENT_BREAKAWAY_OK`); leaving both unset blocks breakaway (CreateProcess fails). A process can also escape through a separate service/COM launcher (WMI, Task Scheduler, a service host) since those are children of other processes, and by having a handle to a different job [https://learn.microsoft.com/windows/win32/api/winnt/ns-winnt-jobobject_basic_limit_information].
- `CREATE_NEW_PROCESS_GROUP` makes a console process group so it can be sent CTRL_BREAK via `GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, pgid)`; Ctrl+C is disabled for that group; it reaches console-sharing processes only, not a kill [https://learn.microsoft.com/windows/console/generateconsolectrlevent].
- Descendant discovery: `QueryInformationJobObject(JobObjectBasicProcessIdList)` lists all member pids, no scanning needed.

## Q5 PID reuse safety

- macOS: `proc_pidinfo(PROC_PIDTBSDINFO)` `pbi_start_tvsec/usec` [LOCAL works]; compare before `kill`. A tiny race remains between check and kill; no pidfd on macOS.
- Linux: `/proc/<pid>/stat` field 22 starttime plus boot id; best: hold a pidfd and use `pidfd_send_signal` [MAN above].
- Windows: `GetProcessTimes` creation time; open the process handle once and `TerminateProcess` on the handle (handle pins identity); job objects avoid the problem.
- Also store pgid; before `killpg`, verify leader's start time because a recycled pid could now be a group leader unrelated to you.

## Q6 Graceful termination and Chrome

- Chain: SIGTERM, grace, SIGKILL on the group. Chromium installs SIGTERM/SIGINT/SIGHUP handlers for graceful shutdown (browser and headless) [FETCHED search results https://chromium.googlesource.com/chromium/src/+/main/chrome/browser/shutdown_signal_handlers_posix.cc, https://chromium.googlesource.com/chromium/src/+/a2fa993e901b58e36748540c21f3bad51187f87d/headless/lib/browser/headless_browser_main_parts_posix.cc].
- [LOCAL] On a healthy `--headless=new` Chrome (11 processes, helpers share the browser's pgid, none setsid'd), `kill -TERM <browser pid>` left zero processes with that user-data-dir after 3 seconds. So the "ignores SIGTERM" seen in the incident is not the default behaviour of a healthy Chrome. Likely cases [UNSURE]: SIGTERM delivered to a hung/stopped main thread (the handler runs on the UI thread, so a wedged browser or SIGSTOPped process cannot act), or only helper processes signalled. Verify by sampling a stuck instance.
- No `chrome_crashpad_handler` appeared in this run [LOCAL; Crashpad on macOS is launched via mach/launchd-style handler and may not be a separate pid in headless]. Claim "crashpad reparents and outlives the browser" is not reproduced; Crashpad docs say the handler exits when its client dies [https://chromium.googlesource.com/crashpad/crashpad/+/HEAD/doc/overview_design.md; UNSURE].
- Reliable tree kill: killpg(browser pgid) works if Chrome stayed in the group; since helpers do not setsid, a launcher that setsid's Chrome as leader makes killpg sufficient. Add fallback: scan processes whose argv contains the unique `--user-data-dir`; this works on macOS because argv is visible even when env is not [LOCAL].
- `--remote-debugging-port` + CDP `Browser.close` closes gracefully (flushes profile) but needs a live, responsive browser and port; not a reaping mechanism by itself [https://chromedevtools.github.io/devtools-protocol/tot/Browser/#method-close].
- SingletonLock [LOCAL]: `<user-data-dir>/SingletonLock` is a symlink `<hostname>-<pid>` to the owning browser pid, `SingletonSocket` a symlink into `$TMPDIR/com.google.Chrome.*`. Gives a cheap owner pid and stale-lock check per user-data-dir; remove the dir (`mktemp` per session) to avoid cross-session profile collisions. Did not help kill.

## Q7 Rust ecosystem

| Crate | What | Maturity / license / maintenance | Fit |
|---|---|---|---|
| process-wrap 11.0.0 | wrappers `ProcessGroup`, `ProcessSession`, `JobObject`, `CreationFlags`, `KillOnDrop`, `ResetSigmask`, `PropagateThreadDeath` (Linux pdeathsig); features `tokio1` and `std` | [FETCHED crates.io API] updated 2026-11-24, 30.8M downloads, Apache-2.0 OR MIT, MSRV 1.88, repo watchexec/process-wrap; successor to command-group | High: gives job object and group kill; does not cover escapes or macOS descendant discovery |
| command-group | predecessor | superseded by process-wrap [FETCHED README] | Avoid |
| sysinfo | cross-platform process table, start time, parent, env, cmd, `kill` | widely used, MIT; env on macOS subject to the KERN_PROCARGS2 limits above [UNSURE] | Medium: heavy full refresh; fine for a periodic sweep |
| nix | safe POSIX wrappers: `killpg`, `setsid`, `prctl` | MIT, active | Medium: jcode already on libc |
| libproc (crate) | Rust bindings to libproc.h | MIT, small; [UNSURE maintenance] | Medium for macOS child list/start time; alternative is direct FFI via libc/`mach2` |
| windows / windows-sys | Job Object APIs (`CreateJobObjectW`, `AssignProcessToJobObject`, `SetInformationJobObject`, `QueryInformationJobObject`) | Microsoft, MIT/Apache | High, needed on Windows |
| pidfd crates / `rustix::process::pidfd_*` | pidfd_open, send_signal | rustix MIT/Apache, mature | High on Linux via rustix |
| procfs | /proc parsing | MIT/Apache | Low need |

[LOCAL, Cargo.lock at /Users/siavash/Projects/jcode/Cargo.lock]:
- Present: nix 0.29.0 and 0.31.3 (transitive; no workspace crate declares nix directly), rustix 0.38.44 and 1.1.3, libc 0.2.191 (declared by ~16 workspace crates), signal-hook 0.3.18, tokio 1.51.6, windows 0.54.0/0.58.0/0.62.2, windows-sys 0.45/0.48/0.52/0.59/0.61.2 (workspace declares windows-sys 0.59 with Threading, Foundation, Security, etc. features in jcode-base, jcode-core, jcode-app-core).
- Absent: process-wrap, command-group, sysinfo, libproc, pidfd, shared_child, procfs.
- jcode already has a hand-rolled solution: `crates/jcode-app-core/src/tool/bash.rs` uses `pre_exec` + `libc::setsid()` (line ~657), `kill_on_drop(true)` (lines ~981, ~1323), a `ProcessGroupKillGuard` (~1332) and `platform::signal_detached_process_group(pid, SIGKILL)` (~694, ~1364); a timeout promotes commands to a detached state (comment ~1053). Other `setsid`/`kill_on_drop` users: `tool/browser.rs`, `tool/remote_exec.rs`, `server/reload.rs`, `server/runtime_upgrade.rs`, `server/socket.rs`, `tui/...cloud_git*.rs`, `jcode-voice`, `jcode-desktop-open`.

## Q8 Prior art

| Harness | Mechanism | Source | Notes |
|---|---|---|---|
| Claude Code | Background Bash tasks cleaned up on exit. On macOS and Linux, stopping a task (from `/tasks`) or exit also stops processes that detached from the shell, "such as ones started under `setsid` or `timeout`". Auto-backgrounds a command at timeout; `Ctrl+B`. Mechanism not documented | [FETCHED https://code.claude.com/docs/en/interactive-mode#background-bash-commands] | Closest to jcode's goal; implementation [UNSURE] (probably env/ancestry sweep) |
| Codex CLI (codex-rs) | Shell commands in their own process group; on timeout/Ctrl-C SIGKILL the group (PR #5258) after earlier kill of only direct child left `next dev` grandchildren holding the PTY; Linux-only `getppid()==1` parent-death check in spawn.rs; `detach_from_tty()` = `setsid`, falling back to setpgid on EPERM (PR #9477); MCP children: SIGTERM group then SIGKILL after grace period; known gap: stopped Codex (SIGTSTP) cannot clean up | [FETCHED https://github.com/openai/codex/pull/5258; search-derived https://lilting.ch/en/articles/codex-suspended-tty-input-mcp] | Did not read current main source of utils/pty directly |
| Gemini CLI | `child_process.spawn` with `detached: !isWindows && !isBun` (own group), `killProcessGroup({pid, escalate:true})` on abort and in `cleanupAllActiveProcesses()` at exit; non-escalating for plain `kill(pid)`; PTY via node-pty/ConPTY | [FETCHED https://raw.githubusercontent.com/google-gemini/gemini-cli/main/packages/core/src/services/shellExecutionService.ts] | `killProcessGroup` body in `utils/process-utils.ts` not read |
| OpenHands, Aider, Goose, Cline/Roo | Not researched this session | n/a | [UNSURE/not covered]; Cline and Roo reuse VS Code terminals (user-visible), Aider runs commands synchronously |
| VS Code tasks and terminals | Terminal = pty shell the user sees and can kill; tasks terminate via process-tree kill (`terminateProcess` helper using `taskkill /T` on Windows, `kill -TERM` of group on Unix) | [UNSURE, from memory of `src/vs/base/node/processes.ts`] | |
| tmux / screen | Server owns ptys; windows survive client detach; `kill-session` sends SIGHUP to pane process groups when the pty closes | [MAN https://man.openbsd.org/tmux] | Explicit keep-alive model, user-visible session list |
| Docker `--init` / tini | PID 1 reaper: forwards signals to the child, reaps zombies; `--init` adds tini | [https://github.com/krallin/tini, https://docs.docker.com/reference/cli/docker/container/run/#init] | Linux subreaper equivalent |

## Q9 Product patterns (candidates, not recommendations)

- TTL and idle reaping: per-process max lifetime and idle CPU/IO time for non-pinned processes (tmux has none; systemd has `RuntimeMaxSec`, `TimeoutStopSec`).
- CPU-hog detection: sample `proc_pidinfo(PROC_PIDTASKINFO)` / `/proc/<pid>/stat` utime+stime over a window; the incident was 13 cores sustained.
- Port conflicts: record listening ports per owned process (`proc_pidfdinfo` PROC_PIDFDSOCKETINFO on macOS, `/proc/net/tcp` plus fd inode on Linux, `GetExtendedTcpTable` on Windows) so a new `pnpm dev` can find and offer to reuse or stop the previous one.
- Process list/kill UI: Claude Code `/tasks` [FETCHED], VS Code terminal list, tmux `list-sessions`.
- Explicit keep-alive: `run_in_background` with a named, owned, listed entry; opt-in "detach" flag recorded in a durable ledger.
- Audit log: append-only record of spawn (pid, start time, pgid, owner session, command, cwd), signals sent, and reaping outcome.

## Per-OS capability matrix

| | Linux | macOS | Windows |
|---|---|---|---|
| Ownership | cgroup (systemd scope / delegated) or subreaper + pgid | pgid/sid at spawn plus recorded pid+start time; argv/env marker | Job object (KILL_ON_JOB_CLOSE) |
| Descendant discovery | cgroup.procs; subreaper children; /proc scan | ppid walk via `proc_listchildpids` while linked; scan for ppid==1 plus marker; env hidden for hardened/SIP binaries [LOCAL]; NOTE_TRACK dead [LOCAL] | `JobObjectBasicProcessIdList` |
| Reliable kill | `cgroup.kill`; else killpg + subreaper sweep | killpg + marker sweep; not atomic, forkers can outrun | `TerminateJobObject` |
| PID-reuse safety | pidfd; or stat starttime | `pbi_start_tvsec/usec` check (small race) | process handle / creation time |
| Survives supervisor crash | cgroup yes (scope persists; kill needs a survivor to trigger); pdeathsig partial | No kernel help; needs persisted ledger and startup sweep. launchd-owned jobs do persist | Yes: KILL_ON_JOB_CLOSE fires on crash |

## Design implications

1. macOS and Linux without cgroups have no atomic kill-all. Any design there is process group plus periodic tree snapshots plus a persisted ledger, and has a window in which an escaper can outrun it. State this limit.
2. Spawn each command as session/group leader (jcode already does) and keep the leader's start time; killpg the group, then sweep.
3. Env-marker attribution is unreliable on macOS for hardened-runtime apps (Chrome, Electron) and SIP binaries [LOCAL]. Pair it with a unique argv token for tools jcode launches itself (Chrome `--user-data-dir` under a per-session dir) and with the recorded ppid snapshots.
4. Persist a ledger (pid, start time, pgid, session id, command, intent: ephemeral vs keep-alive) so a crashed or reloaded server can sweep on startup. Server reload/exec is the same event as a crash for children.
5. On Windows a job object with KILL_ON_JOB_CLOSE is the correct primitive and also survives crash; avoid `BREAKAWAY_OK`.
6. On Linux prefer a delegated cgroup scope when available, else subreaper plus pidfd; pdeathsig is per-thread and unsafe under tokio.
7. SIGTERM, grace, SIGKILL on the group; Chrome honoured SIGTERM when healthy [LOCAL], so the incident's SIGTERM-ignoring processes were likely wedged; escalation to SIGKILL must not depend on cooperation.
8. User-intended dev servers need an explicit opt-in that creates a named, listed, owned entry (session-bound or detached with TTL), plus port tracking, not an implicit survival.
9. process-wrap would replace hand-rolled group/job code and is license-compatible, but covers none of the macOS discovery problem; new deps needed are small (libproc FFI via libc already present).
10. Claude Code documents stopping setsid-detached children on macOS/Linux; Codex and Gemini only kill the process group. jcode's kill_on_drop plus group kill is at parity with Codex/Gemini; Claude Code's behaviour is the stated target.

## Not covered / uncertain

OpenHands, Aider, Goose, Cline/Roo and VS Code internals not read; Claude Code's sweep mechanism undocumented; macOS coalition and audit-token claims unverified; Chrome behaviour tested only healthy on macOS (no crashpad process seen, no hung-browser case); Linux and Windows claims rely on man/Microsoft docs not re-fetched this session.
