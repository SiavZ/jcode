# Leftover processes: full production fix plan

This is a plan, not a statement that anything in it is implemented. It takes jcode from today's behavior, where processes started by agent sessions can run for days after their session ends, to a product where every process jcode starts is owned, visible, bounded and reliably stopped when its owner ends. Nothing needed for that product is deferred.

Planning baseline: commit `314c250d6759342795fa56bbe8b95acb54931278` (`314c250d67`, master of the fork `SiavZ/jcode`, D16). The running stable daemon on the audit machine was built from the same commit. Every phase must re-verify its `path:line` citations against the commit it starts from, because other work lands on master in parallel.

## 1. The incident and what the research proved

On 2026-12-01 the audit Mac (18 cores) had a load average of 187. Six headless Chrome instances (54 processes, about 13 cores) had been running for 2 to 3.5 days. jcode swarm workers had launched them through the `bash` tool for web research, and the workers had been closed since 2026-11-28. The same machine also held `bash -lc eval "$JCODE_RELOAD_DETACH_COMMAND"` wrappers with PPID 1 up to 8 days old, still holding `pnpm run dev`, vite and `ssh` processes.

Research reports (all under [research/](research/)):

| Report | Scope | Method |
| --- | --- | --- |
| [01 Shell process lifecycle](research/01-shell-process-lifecycle.md) | bash tool, background manager, reload wrappers, Windows paths, tests | 3 child agents, parent re-read every load-bearing path, one local experiment |
| [02 Session and server lifecycle](research/02-session-server-lifecycle.md) | every session-end path, swarm, reload, daemon exit and crash, pid bookkeeping, scratch | 4 child agents, parent re-read, read-only `~/.jcode` and log inspection |
| [03 Spawn inventory, browser, MCP](research/03-spawn-inventory-browser-mcp.md) | every child-process spawn site, browser tool, MCP, LSP, other subsystems | 4 child agents, parent re-read, read-only `ps` |
| [04 External research](research/04-external-research.md) | OS mechanisms on macOS, Linux and Windows, Chrome termination, Rust crates, prior art | parent alone, local macOS experiments |
| [04b Prior art and OS verification](research/04b-prior-art-and-os-verification.md) | harness source code, re-fetched OS docs, process-wrap 11.0.0 internals, corrections to 04 | 3 child agents |
| [06 FreeBSD](research/06-freebsd.md) | FreeBSD build and ship state, reaper, process descriptors, kqueue, sysctl enumeration, rctl, libc and tokio behavior, Chromium port | 3 research agents (repo, kernel, Rust), read-only |
| [05 Conventions and surfaces](research/05-conventions-and-surfaces.md) | prior plan format, architecture gate, crate graph, CI, config, user surfaces | 2 child agents, parent ran the architecture gate |

The root agent also verified on macOS (2026-12-01, Darwin 25.6):
- kqueue `EVFILT_PROC` delivers `NOTE_FORK` and `NOTE_EXIT` for a watched leader, and registering `NOTE_TRACK` fails with `ENOTSUP`.
- `proc_listallpids` plus `proc_pidinfo(PROC_PIDTBSDINFO)` returns PPID, PGID and start time for an orphan with PPID 1.
- A throwaway headless Chrome (`--headless=new --remote-debugging-port=0 --user-data-dir=<dir>`) had 12 processes. All were in the leader's PGID and all carried `--user-data-dir=<dir>` in argv. It wrote `DevToolsActivePort` (the port, then `/devtools/browser/<id>`) and exited fully within 3 s of SIGTERM.

The full list of findings, each with exactly one owning phase, is [FINDINGS.md](FINDINGS.md). The ranked root causes are:

1. **A normal foreground exit forgets the process group.** Agent turns use the reload-persistable path (`crates/jcode-app-core/src/tool/bash.rs:1133`). When the shell exits, the tool deletes its status files and never signals the group, so every `cmd &` child gets PPID 1 with no record (research 01 R1, 03 rank 1).
2. **Nothing is tied to session lifetime.** No session-end path cancels background tasks or kills processes (`crates/jcode-app-core/src/server.rs:191` `remove_session_entry` and its callers; research 02 section 3). Turn cancel reuses the reload `graceful_shutdown` signal and turns a running command into a permanent detached record (research 01 R2).
3. **Daemon exits skip all cleanup.** SIGTERM, idle and temp-server exits call `std::process::exit` (research 01 R3). A daemon crash leaves nothing to reconcile from.
4. **Reload abort, unpersisted process groups and records that never expire** (research 01 R4 to R6).
5. **Group signals do not reach processes that call `setsid` or double-fork**, for example `chrome_crashpad_handler` (research 01 2.1.6, 03 3.4). None of the harnesses surveyed reaps these on macOS (research 04b section 1).
6. **Agents hand-launch Chrome because no jcode tool provides a CDP endpoint**, and they pick fixed ports that collide (research 03 section 3.5).
7. **Other owners leak too:** pooled MCP servers, the Claude Code provider CLI and its MCP children, the browser bridge daemon, chatgpt-web Chrome, `!cmd` shells and observer hooks (research 03 section 7).

## 2. Product decisions (binding for every phase)

These decisions settle the policy questions raised in research 01 section 5 and 02 sections 5 and 6. A phase may refine a mechanism, but changing a decision requires updating this section and every affected phase in the same change.

| ID | Decision |
| --- | --- |
| D1 Ownership | Every process jcode starts, and every descendant it can attribute, has exactly one owner, one of three kinds:<br>- `Session { session_id }`.<br>- `Server { scope }`: daemon-wide shared services such as pooled MCP servers and the chatgpt-web browser.<br>- `Retained { origin_session_id, label, expires_at }`.<br>No process jcode starts is ever unowned. The only exceptions are the allowlisted classes of K23: launches that hand a process to the user (terminal windows, desktop apps, `open` of a file or URL, the menubar and companion apps), jcode's own runtime processes, self-bounded and bounded one-shot launches, exec-in-place and the SDK host. Each such site is named in the spawn allowlist with its class and reason, and jcode never signals user-handoff processes. |
| D2 Session end | When a session ends, every process it owns is terminated. A session ends on: client close, `/quit`, worker stop, idle worker reap, debug destroy, headless `jcode run` exit, `jcode repl` exit, group-transfer eviction, the end of an inline swarm subtask, the end of an ambient or schedule cycle, the end of an overnight run, or a crash confirmed by the daemon.<br>Termination sequence:<br>1. SIGTERM (Windows: console break, then job close).<br>2. Wait the configured grace period.<br>3. SIGKILL every member, identity-checked. |
| D3 Foreground residuals | A foreground command's leader may exit while members of its group or attributed descendants are still alive. Those survivors are not killed: they are adopted as a residual background task owned by the session.<br>The tool result names the task id, the live processes and their listening ports, and says they stop when the session ends. This keeps `pnpm dev &` and hand-launched browsers usable for the rest of the session. |
| D4 Explicit retention | A process may outlive its session only by explicit retention, set through one of:<br>- the bash tool's new `lifetime: "retained"` parameter;<br>- `bg retain <task> [ttl]`;<br>- the `/processes` UI.<br>Retention always carries a TTL: default 24 h, maximum 7 days, both configurable. Retained processes:<br>- are listed globally;<br>- survive daemon restarts;<br>- can be extended or stopped;<br>- are terminated at TTL expiry, with a notification. |
| D5 Turn cancel vs reload | Turn cancel (Esc, coordinator interrupt, swarm cancel) terminates the running foreground command tree and leaves background and residual tasks untouched.<br>An exec reload, self-dev reload or packaged upgrade preserves every owned process and the ledger, and the new daemon instance re-adopts them.<br>The two signals become separate types. |
| D6 Daemon stop | A graceful daemon stop (SIGTERM, `jcode server stop`, idle exit, temp-server exit) does three things:<br>- terminates all `Session` and `Server` owned processes within a bounded budget (default 5 s total);<br>- keeps `Retained` ones;<br>- flushes the ledger. |
| D7 Daemon crash | On the next daemon start, reconciliation reads the ledger and handles each record by the first rule that matches:<br>1. The process identity no longer matches: the record closes as `Lost`.<br>2. `Retained` and not expired: re-adopted.<br>3. Its session is `Closed`: terminated.<br>4. Its session was active under a dead daemon instance: it enters `OrphanPending` for the orphan grace window (default 15 min). If the session is resumed in that window, ownership transfers; otherwise the processes are terminated.<br>On Windows, non-retained job objects have already died with the daemon through `KILL_ON_JOB_CLOSE`.<br>Section 9 K17 gives the full, binding rule order. |
| D8 Swarm | A worker's processes end with the worker session (D2). When a coordinator ends, jcode keeps today's policy of reparenting its workers (research 02 section 5) and does not kill their processes. |
| D9 Session continuity | Resume renames the owner key from the old session id to the new one.<br>`/clear` transfers ownership to the replacement session for the same client.<br>Retiring a detached source transfers ownership to the claiming session; if no session claims it, the source session ends (D2). |
| D10 Escapes | Ownership must cover processes that leave their group. Mechanisms:<br>- **Linux:** `PR_SET_CHILD_SUBREAPER` on the daemon plus pidfd identity, plus a delegated cgroup v2 leaf per owned record when the user manager provides one (K06).<br>- **macOS:** kqueue `NOTE_FORK`/`NOTE_EXIT` on tracked processes, `proc_listchildpids` on each fork event, and a periodic `proc_listallpids` scan.<br>- **Windows:** one named job object per owned record, with breakaway disallowed (K04).<br>- **FreeBSD:** `procctl(PROC_REAP_ACQUIRE)` on the daemon, so every descendant created afterwards, double-forked and `setsid` ones included, is adopted by it and tagged with the subtree id of its owned root. `PROC_REAP_GETPIDS` lists the tree and `PROC_REAP_KILL` with `REAPER_KILL_SUBTREE` ends it. Identity is `(pid, ki_start)` (K49).<br>- **Every OS:** argv and cwd markers (per-session scratch paths, managed browser profiles).<br>One macOS window remains: a process that double-forks, whose intermediate exits before the tracker reads it, and that carries no marker. It is a documented residual risk, and phase 13 measures its escape rate. |
| D11 Managed browser | jcode provides a session-owned headless Chromium with a CDP endpoint (`--remote-debugging-port=0`, per-session profile, `DevToolsActivePort`). It is reused within a session and stopped when idle or at session end.<br>Agents are told to use it, and a bash command that hand-launches a browser on a fixed debug port gets an advisory in its tool result. |
| D12 Governance | The supervisor samples owned processes:<br>- **CPU:** a hot process in an idle session raises a notification. Defaults: 80 % of one core for 10 min, action `notify`, configurable to `terminate`.<br>- **Caps:** per-session caps (default 32 owned tasks, 512 processes) refuse new spawns with an actionable error.<br>- **Ports:** listening ports of owned processes are recorded and shown.<br>The defaults are proposals; phase 13 measures and confirms them. |
| D13 Legacy orphans | The legacy pass runs at every daemon start (phase 03 L03-11), on the snapshot that reconciliation already takes, not only on the first start after an upgrade, because an older binary can leak more after a downgrade and re-upgrade. It discovers processes that older versions leaked, from five sources:<br>- reload wrappers, found by their exact argv (a wrapper script of a pinned baseline) and not by PPID 1, because on Linux a user-manager subreaper adopts orphans; the parent rule is the one of phase 12 section 7.4 (S1, X2, X3);<br>- processes using `~/.jcode/scratch` profiles;<br>- stale background status files whose PID identity still matches;<br>- browser bridge session daemons (K24);<br>- holders of the jcode-private chatgpt-web profile (K24).<br>It dedupes by identity, lists them as `legacy` with one notification (sent only when the pass created a new record), and by default never kills them automatically. The `reap` policy, `jcode processes reap --legacy` and the `/processes` reap action act on strong evidence only (K48). The setting is `processes.legacy_orphans`: `"notify"` by default, alternatives `reap` and `ignore`. |
| D14 Kill switch | `processes.supervision = false` restores pre-plan behavior for one release, as a rollback lever only. The ledger keeps being written, so turning supervision back on loses nothing. That holds because, with supervision off: every automatic terminate path writes a `would_terminate` audit line and signals nothing; the bash tool still adopts residuals and records them, without residual text in the tool result; session end still calls `terminate_owner`, which writes the tombstone; and the K46 refusal becomes an allowed spawn with a `would_refuse` audit line, and so does a spawn over a phase 09 cap, whose line names the cap (K48 CR-6, CR-7, CR-12, K51). An explicit user stop still terminates.<br>What turning supervision back on recovers: while off, the spawn marker is still injected, records and containment (jobs, sessions, cgroup leaves) are still written, and `live_members` still runs the marker search. The lineage tracker of phase 02 (subreaper, FreeBSD reaper, fork-event tracking, periodic scan) is not started while off, and starts only at the next daemon start. So after re-enable, every process of a record that carries its marker or sits in its group, session, job or cgroup leaf is found by the next reconciliation or session end and terminated. Phase 12 `kill_switch::reenable_finds_marked_escapee_started_while_off` (L12-13) and phase 13 `qual_kill_switch_off_period_escapees` (L13-07) prove it.<br>Limit of the kill switch: an escapee that was started while off, scrubbed its marker (environment, argv and cwd) and left the record's containment is not recovered, because only the tracker would have caught it. That is the unmarked setsid double fork on macOS, an unmarked escape on Linux without a cgroup leaf, a descendant of a record on FreeBSD (no reaper while off) and a process started outside the job on Windows. Phase 13 measures it in its residual-risk register. |
| D15 FreeBSD | FreeBSD x86_64, which `release.yml` ships (`.github/workflows/release.yml:775-864`) and `freebsd-smoke.yml` builds weekly, is a fourth supported OS. Every guarantee of D1 to D14 holds on it, built from FreeBSD's own primitives (the reaper of D10, sysctl snapshots, kqueue; K49) inside the existing modules (a `freebsd` backend beside each `macos`, `linux` and `windows` one), compiled and tested in the FreeBSD VM CI that `freebsd-smoke.yml` already uses, and qualified by phase 13 like the other three. A guarantee FreeBSD cannot give is stated as a measured limit in phase 13's residual-risk register, never left implicit. |
| D16 Release source | The product ships from the fork `SiavZ/jcode` (`origin`), where the baseline and all fork features live. `jcode update` today fetches `1jehuang/jcode` releases (`crates/jcode-app-core/src/update.rs:31`, `:203-210`), so an update would replace a fork build with an upstream one and drop this plan's work. Phase 14 therefore makes the release repository a build-time constant that defaults to the repository that built the binary, makes the fork's `release.yml` and `preview.yml` publish, and makes every stable release publish macOS, Linux, Windows and FreeBSD artifacts. This is the default in force; the owner may instead choose to ship through upstream, which needs upstream's acceptance of the integration branch and its own release. |

## 3. Target architecture

### 3.1 Crates and dependency direction

The verified crate graph (research 05 section 3) is `jcode-core` <- `jcode-storage` <- `jcode-base` <- `jcode-app-core`. `jcode-background-types` and `jcode-config-types` are DTO crates. `docs/CRATE_OWNERSHIP_BOUNDARIES.md` keeps process spawning out of `*-types` crates.

- **New crate `crates/jcode-process`** (package `jcode-process`).
  - Depends only on the crates of K01 (`jcode-core`, `jcode-storage`, `jcode-logging`, `jcode-background-types`, `serde`, `serde_json`, `libc` and `windows-sys`), with an optional `tokio` feature. Every crate that spawns processes can reach it.
  - Owns all process primitives, lineage tracking, the ledger and the supervisor.
  - Phase 01 confirms that `jcode-storage` exposes the path and atomic-write helpers the ledger needs. If it does not, the helpers move to `jcode-storage` rather than being copied.
- **`crates/jcode-background-types/src/process.rs`**: wire-visible DTOs (`ProcessOwner`, `ProcessLifetime`, `ProcessRole`, `ProcessState`, `OwnedProcessSummary`, `ReapReason`, `ReapOutcome`).
- **`crates/jcode-config-types/src/process.rs`**: `ProcessSupervisionConfig` for the `[processes]` section, mapped to the supervisor's `SupervisorPolicy` in `jcode-base`.
- **`crates/jcode-base/src/platform.rs`**: its process functions become `pub use` re-exports of `jcode-process`, following the re-export policy in `docs/CRATE_OWNERSHIP_BOUNDARIES.md`.

### 3.2 `jcode-process` module tree

Every file in this tree stays at or under 500 lines and carries the version-1 header.

```
crates/jcode-process/src/
├── lib.rs                    facade and re-exports (phase 01)
├── identity.rs               ProcessIdentity { pid, start_time }, identify(), matches(), PidFd (01)
├── freebsd_abi.rs            hand-written FreeBSD structs and constants missing from libc: reaper structs, REAPER_* flags, kinfo_file (01, K49)
├── snapshot/                 ProcessInfo { identity, ppid, pgid, sid, uid, exe, argv, cwd, zombie, cpu_time_ns, rss_bytes, degraded } (01, K02)
│   ├── mod.rs                enumerate(), info(pid), children, group members
│   ├── macos.rs              libproc, KERN_PROCARGS2 argv and env
│   ├── linux.rs              /proc parsing
│   ├── windows.rs            ToolHelp snapshot, process times, command line
│   ├── freebsd.rs            sysctl kern.proc: kinfo_proc, KERN_PROC_ARGS, ENV, CWD, PATHNAME (01, K49)
│   └── fds.rs                descriptor walk: open_paths() and socket descriptors (K38)
├── containment/              ContainmentSpec struct with a group mode; job and cgroup applied automatically (01, K02, K04, K06)
│   ├── mod.rs                ContainmentSpec, ContainmentRecord, resolve()
│   ├── unix.rs               setsid / setpgid pre_exec
│   ├── windows_job.rs        one named job per record, KILL_ON_JOB_CLOSE, suspended assignment
│   └── linux_cgroup.rs       one delegated cgroup v2 leaf per record under the daemon scope
├── signal.rs                 identity-checked signal to a process, group or job (01)
├── terminate.rs              TerminationPlan { grace, budget } -> TerminationReport, TERM then KILL (01)
├── markers.rs                OwnerToken, JCODE_PROCESS_OWNER env, argv and cwd marker matching (01)
├── spawn.rs                  OwnedCommand (std and tokio) -> OwnedChild, ChildControl, DropAction, SpawnRegistrar (01, K03)
├── reap_claims.rs            one reaper per direct child PID, required by the Linux subreaper (01, K02)
├── detached.rs               unowned launches, exec replacement, console flags (01, K02, K20)
├── failpoint.rs              named fault-injection points, feature `failpoints`, off by default (13, K47)
├── lineage/                  LineageTracker: track, untrack, members, settle, events, stats (02, K42)
│   ├── mod.rs                trait, TrackRoot, LineageEvent { Discovered, Exited, Truncated, Unattributed, Resync }
│   ├── table.rs              member table, PID index, identity checks, member cap
│   ├── attribution.rs        pure attribution rules: cgroup, job, group, session, parent chain, markers
│   ├── fake.rs               FakeLineage behind feature `test-support`
│   ├── macos_kqueue.rs       NOTE_FORK / NOTE_EXIT watch plus proc_listchildpids
│   ├── linux_subreaper.rs    PR_SET_CHILD_SUBREAPER, pidfd epoll, safe reaping beside tokio
│   ├── freebsd_reaper.rs     PROC_REAP_ACQUIRE, GETPIDS sweep, REAP_KILL by subtree, NOTE_EXIT kqueue, safe reaping (02, K49)
│   ├── windows_job.rs        job membership thread
│   └── scan.rs               periodic full-snapshot reconciliation and marker search on every OS
├── ledger/                   (03)
│   ├── mod.rs                Ledger facade, layout constants, CLOSED_RECORD_KEEP (K09)
│   ├── record.rs             ProcessRecord schema v1, DaemonInstance (K08)
│   ├── store.rs              striped locks, instance lease, atomic CRUD, backup read, quarantine
│   ├── tombstones.rs         owner tombstones (K13, K41, K46)
│   ├── audit.rs              audit/<yyyy-mm-dd>.jsonl, daily cap, retention prune
│   └── offline.rs            Ledger::open_offline for the CLI (K14)
└── supervisor/
    ├── mod.rs                ProcessSupervisor service, SupervisorHost, DefaultHost (03)
    ├── owners.rs             owner index, register, transfer with intent file, retain, release, adopt (03, K15, K47)
    ├── registrar.rs          SpawnRegistrar impl, live ChildControl map (03, K03)
    ├── events.rs             subscribe() broadcast of ProcessActivity, counters (03, K44)
    ├── handoff.rs            prepare_handoff, consume_handoff (03, K16, K18, K40)
    ├── reconcile.rs          startup and periodic reconciliation in the K17 order (03)
    ├── legacy.rs             D13 discovery of all five legacy sources (03, K24)
    ├── retention.rs          TTL expiry of retained records (09, D4)
    ├── governance.rs         CPU sampling, idle rules, hot detection, caps (09, D12)
    └── ports/                listening-port attribution (09, D12)
        ├── mod.rs            listening_ports(), refresh(), holder()
        ├── macos.rs          PROC_PIDFDSOCKETINFO over snapshot::fds descriptors
        ├── linux.rs          /proc/<pid>/net/tcp{,6} inode matching
        ├── freebsd.rs        kinfo_file socket records from snapshot::fds (09, K49)
        └── windows.rs        GetExtendedTcpTable
```

Every source file has a sibling `*_tests.rs` or an integration test under `crates/jcode-process/tests/`, as its phase lists. Line budgets are in each phase's section 4. Phase 11 L11-08 checks that this tree and the crate agree.

The file names are the contract between phases. A phase that needs a different split records it in its extraction ledger and updates this tree in the same change.

### 3.3 Core contracts

- **`ProcessIdentity`**: PID plus the platform start time:
  - Linux: `/proc/<pid>/stat` field 22, plus the boot id.
  - macOS: `pbi_start_tvsec`/`pbi_start_tvusec`.
  - Windows: the creation `FILETIME`.
  - FreeBSD: `ki_start` in microseconds from `kern.proc.pid`, with `boot_id` = `kern.boottime`; matched also by `ki_start` minus `kern.boottime` (K49).

  Every signal sent from a stored record is preceded by an identity match. A mismatch closes the record as `Lost` and sends nothing.
- **`ProcessRecord` v1**, one per owned root:
  - `schema`, `record_id`, `owner`, `lifetime`;
  - `role`: `Shell`, `BackgroundTask`, `Residual`, `McpServer`, `ProviderCli`, `Browser`, `LanguageServer`, `Hook`, `Service`, `Other`;
  - `task_id`, `tool_call_id`, `label`, a redacted `command_summary`, `cwd`;
  - `root: ProcessIdentity`;
  - `containment`: pgid, sid, job name, cgroup path;
  - `markers`, and a bounded `members: Vec<ProcessIdentity>`;
  - `state`: `Running`, `Residual`, `OrphanPending`, `Terminating`, `Exited`, `Reaped`, `Lost`, `Legacy`;
  - `daemon_instance`, `ports`, `created_at`, `updated_at`, `expires_at`.
- **`OwnedCommand`** wraps `std::process::Command` and `tokio::process::Command`. It:
  - applies containment, the owner marker env and the session scratch env;
  - registers the record before the child runs (on Windows the child stays suspended until it is assigned to the job);
  - returns an `OwnedChild` whose `DropAction` is `TerminateTree`, `AdoptResidual` or `Detach`.
- **`ProcessSupervisor`** API: the binding list is section 9.2.
- **Session teardown hook**: one function, `session_ended(session_id, reason)` in `jcode-app-core`, called from every session-end path (D2, D9). It cancels the session's background tasks through `BackgroundTaskManager::cancel_session` and calls `terminate_owner`.
- **Signals**: `TurnCancelSignal` and `ServerReloadSignal` replace the shared `graceful_shutdown` use described in research 01 R2 (D5). `ServerReloadSignal` is one process-wide instance with a generation counter (K19), and `ToolContext.stop_signals` replaces `graceful_shutdown_signal`.
- Sections 9.1 to 9.4 extend these contracts and are binding.

### 3.4 Configuration

The `[processes]` section. Every default below is a proposal; phase 13 measures them.

| Key | Default |
| --- | --- |
| `supervision` | `true` |
| `termination_grace_ms` | `3000` |
| `daemon_exit_budget_ms` | `5000` |
| `retained_default_ttl` | `"24h"` |
| `retained_max_ttl` | `"7d"` |
| `orphan_grace` | `"15m"` |
| `scan_interval` | `"30s"` |
| `max_tasks_per_session` | `32` |
| `max_processes_per_session` | `512` |
| `hot_cpu_percent` | `80` |
| `hot_window` | `"10m"` |
| `hot_action` | `"notify"` |
| `legacy_orphans` | `"notify"` |
| `scratch_per_session` | `true` |
| `scratch_retention` | `"7d"` |
| `browser_idle_timeout` | `"10m"` (range 1m to 24h, K30) |
| `mcp_idle_timeout` | `"10m"` |

Each key gets a `JCODE_PROCESSES_*` env override, a commented default in the default config template, validation and docs (research 05 section 5).

## 4. Phases

The files are ordered with parallel work first and serial integration and production gates last. A parallel phase can start its contracts, module investigation and fixtures immediately. Its effectful work waits on the exact milestones in [milestone-graph.json](milestone-graph.json). One integrator owns each shared file (section 6).

### Parallel phases

| Phase | Deliverable | Starts after |
| --- | --- | --- |
| [00 Engineering standards and governance](00-engineering-standards-and-governance.md) | Ownership manifests, headers, extraction decisions for every touched file over 500 lines, CI that executes Windows and macOS process tests, the raw-spawn checker | immediately |
| [01 Process primitives crate](01-process-primitives-crate.md) | `jcode-process` identity, snapshot, containment, signal, terminate, markers, spawn; `platform.rs` facade; duplicate helpers removed | G0 |
| [02 Lineage tracking](02-lineage-tracking.md) | Escape-proof descendant tracking on macOS, Linux, Windows and FreeBSD plus the periodic scan | X1 |
| [03 Ownership ledger and supervisor](03-ownership-ledger-and-supervisor.md) | Ledger schema v1, store, audit, supervisor service, reconciliation, DTOs, config types | X1 |
| [04 Shell execution ownership](04-shell-execution-ownership.md) | bash, background tasks, batch, remote_exec and `!cmd` through the supervisor; residual adoption; cancel and reload split; `bash.rs` and `background.rs` extraction | O3 |
| [05 Session and server lifecycle](05-session-and-server-lifecycle.md) | One session-end hook on every path, daemon exit cleanup, startup reconciliation, reload, resume and `/clear` continuity, swarm and runner gaps | O3, B4 |
| [06 Service and provider processes](06-service-and-provider-processes.md) | MCP, provider CLIs, LSP, browser bridge daemon, chatgpt-web Chrome, hooks and every remaining spawn site under ownership | O3 |
| [07 Managed browser endpoint](07-managed-browser-endpoint.md) | Session-owned headless Chromium with CDP, agent guidance, bash advisory for hand-launched browsers | O3, D1 |
| [08 Scratch isolation and retention](08-scratch-isolation-and-retention.md) | Per-session scratch, ledger-aware cross-platform pruning, legacy scratch handling | O1, O5 |
| [09 Resource governance](09-resource-governance.md) | CPU-hot detection, caps, TTL enforcement, port attribution | O3, X2, O5 |
| [10 User, client and API surfaces](10-user-client-and-api-surfaces.md) | `/processes`, `jcode processes`, `bg` actions, TUI, notifications, protocol, SDK, harness, config UX, docs, telemetry | O1, O5 |

### Serial phases

| Phase | Entry | Completion |
| --- | --- | --- |
| [11 Contract convergence and integration](11-contract-convergence-and-integration.md) | Every parallel milestone done | Frozen ledger, wire and config contracts; raw-spawn checker enforcing; architecture gate green on the touched scope |
| [12 Migration, compatibility and legacy cleanup](12-migration-compatibility-and-legacy-cleanup.md) | F1 (M1 to M3); P2 (M4) | Cross-version reload and downgrade proven, legacy orphans discovered and handled, kill switch and rollback proven; after stable, M4 removes the kill switch (K48) |
| [13 Production qualification](13-production-qualification.md) | M3 | All acceptance, fault, security, performance and soak suites pass on macOS, Linux, Windows and FreeBSD with full finding traceability |
| [14 Rollout and operations](14-rollout-and-operations.md) | Q1 | Canary then stable release, runtime identity verified, monitoring, runbook and rollback working |

```mermaid
flowchart TD
  G[00 Standards] --> X[01 Primitives]
  X --> T[02 Lineage]
  X --> O[03 Ledger and supervisor]
  T --> O
  O --> B[04 Shell ownership]
  O --> S[05 Session and server lifecycle]
  B --> S
  O --> V[06 Service processes]
  O --> W[07 Managed browser]
  O --> D[08 Scratch]
  D --> W
  O --> R[09 Governance]
  O --> U[10 Surfaces]
  B & S & V & W & D & R & U & T & G --> F[11 Convergence]
  F --> M[12 Migration and legacy cleanup]
  M --> Q[13 Qualification]
  Q --> P[14 Rollout and operations]
```

The diagram is a summary. [milestone-graph.json](milestone-graph.json) is authoritative.

### Milestone and task IDs

Each phase has a milestone letter. Milestones are numbered from 1, except G, which starts at 0.

| Letter | Phase |
| --- | --- |
| G | 00 |
| X | 01 |
| T | 02 |
| O | 03 |
| B | 04 |
| S | 05 |
| V | 06 |
| W | 07 |
| D | 08 |
| R | 09 |
| U | 10 |
| F | 11 |
| M | 12 |
| Q | 13 |
| P | 14 |

A milestone is a compiled, tested artifact, never a prose promise. Tasks are numbered `L<phase>-<nn>`, for example `L04-03`, and each task names its milestone.

## 5. Binding engineering requirements

- **Headers.** Every new or changed code file carries the version-1 header defined in `architecture/README.md`:
  - `//! Purpose:`;
  - `//! Invariants:`;
  - `//! Outbound module/file tree:`;
  - `//! Inbound consuming file tree:`, for reusable modules.

  Trees use full repo paths and mark external crates. Headers are rendered from reviewed metadata with `scripts/architecture/render_headers.py`, not hand-drawn. The renderer writes the file's own comment syntax (`//!` for Rust, `//` for JS and TS, `#` for Python, shell, PowerShell and workflow YAML, `--` for SQL), so the `//!` lines above stand for that syntax in non-Rust files (phase 00 L00-12).
- **500 lines.** Every code file touched by this plan that is over 500 physical lines gets an extraction decision in `architecture/extraction-decisions.json` before it is changed.
  - Extract cohesive reusable modules; never split arbitrarily.
  - New files stay at or under 500 lines.
  - A size exemption needs a reviewed cohesion reason, an exact boundary and a re-review trigger.
- **Reuse.** Process spawning, signalling, termination and ownership live only in `jcode-process`. Existing copies (research 03 section 8) are migrated, not wrapped. The raw-spawn checker rejects `Command::new` and equivalents outside `jcode-process` unless an allowlist entry names the owner and the reason. Phase 00 builds the checker and phase 11 enforces it.
- **Ownership records.** Every new or changed file gets a record in `architecture/process-supervision-ownership.json` (new, included from `architecture/module-ownership.json`) or in its existing owner's manifest.
- **Gate.** `python3 -m scripts.architecture.check --changed-from <base>` passes for every change. The whole-repo gate is red today (7030 errors, research 05 section 2), so no phase claims it passes; each phase proves its touched scope.
- **Tests.** New logic ships with tests in sibling `*_tests.rs` files or crate `tests/`. Process tests use fake children and an isolated `JCODE_HOME` with `JCODE_TEST_SESSION=1` (AGENTS.md). Windows and macOS tests must actually run in CI (phase 00), not only compile.
- **Runtime verification.** `cargo build` proves nothing about behavior. Runtime checks use a private socket and `JCODE_HOME`, as AGENTS.md describes, and never the user's daemon or session storage.
- **No deferral.** No required feature, error path, migration, platform, test, doc or operational step is left for later. Where an OS cannot provide a guarantee, the phase does three things: it states the limit, implements the strongest available mechanism and measures the residual risk.

## 6. Shared files and integration owners

These files are touched by more than one phase. One integrator owns each; other phases deliver patches against the integrator's extraction plan.

| File | Lines at baseline | Integrator |
| --- | ---: | --- |
| `crates/jcode-app-core/src/tool/bash.rs` | 1486 | phase 04 |
| `crates/jcode-base/src/background.rs` | 1863 | phase 04 |
| `crates/jcode-app-core/src/server.rs` | 2192 | phase 05 |
| `crates/jcode-base/src/platform.rs` | 522 | phase 01 |
| `crates/jcode-base/src/config.rs` and `config/` | 1221 | phase 03 |
| `crates/jcode-protocol` wire types | n/a | phase 10 |
| `Cargo.toml` workspace members, `Cargo.lock` | n/a | phase 01 |
| `architecture/*.json` | n/a | phase 00 |
| `crates/jcode-app-core/src/server/client_lifecycle.rs` | 3987 | phase 05 (K35) |

## 7. Phase file template

Every phase file uses these sections, in order (derived from the prior plan, research 05):

1. Header lines: `Execution mode:` (parallel or serial), `Depends on:` (milestones), `Produces:` (milestones and artifacts).
2. Goal, findings covered and limits (table of FINDINGS IDs to the contract that closes each).
3. Evidence and entry conditions (`path:line` chains, each VERIFIED or INFERRED, re-verified by the writer).
4. Proposed modules and owners (file tree with line budgets, interface table).
5. Tasks and sequencing (`L<NN>-<nn>`, each naming its milestone and its acceptance check).
6. Parallel lanes, dependencies and locks.
7. Configuration, migration, rollback and data scope.
8. Failures, races, cancellation and security.
9. Surface contracts and acceptance (macOS, Linux, Windows, TUI, CLI, SDK and harness where relevant).
10. Header policy and extraction ledger (existing files, lines, decision, owner).
11. Handoffs and completion gates.

## 8. Research and delegation model

1. **Research.** The root agent split the investigation into five parallel parent tracks plus one gap-fill track. Each parent ran its own child agents for first-pass reading or web research, then re-read every load-bearing code path itself before writing its report. Child findings that the parent did not re-read are marked INFERRED. Track 04 ran without child agents.
2. **Phase writing.** Phase writers worked the same way. Each read the research and the code it cites, verified every `path:line` before relying on it, and returned only the finished phase file.
3. **Root.** The root kept the contracts in this README and the finding ownership in [FINDINGS.md](FINDINGS.md), and checked the phases for consistency at the end.

## 9. Contract reconciliation (binding rulings)

The phase writers and the independent reviewers raised contract change requests and cross-phase conflicts. The rulings below settle them. They override any phase text that disagrees, and every phase file has been updated to match. Each ruling names the requests it settles: `<phase> C<n>` is the request table in that phase's section 11, and `rev<phases>` is the review of those phase files.

### 9.1 Crate, modules and types

| ID | Ruling | Settles |
| --- | --- | --- |
| K01 | `jcode-process` depends on `jcode-core`, `jcode-storage`, `jcode-logging`, `jcode-background-types`, `serde`, `serde_json`, `libc` (Unix) and `windows-sys` (Windows), with an optional `tokio` feature. Nothing else. | 01 C1, rev03 2 |
| K02 | The module tree of section 3.2 also has `detached.rs` (unowned launches, exec replacement, console flags) and `reap_claims.rs` (one reaper per PID, required by the Linux subreaper), each with a sibling `*_tests.rs`. `ProcessInfo` gains `exe` and `zombie`. `ContainmentSpec` is a struct with a group mode (`NewSession`, `NewGroup`); the Windows job and the Linux cgroup leaf are applied automatically. `lineage/` also has `table.rs`, `attribution.rs` and `fake.rs` (all at most 500 lines). `snapshot::environ` reads a process environment where the OS allows it. A `test-support` feature exposes fakes to other crates' tests. | 01 C2, C3, C4; 02 |
| K03 | `OwnedCommand` takes a `SpawnRegistrar`, which phase 03 implements. `OwnedChild::control()` returns a cloneable `ChildControl` with `record_id()`, `root()`, `containment()` and `set_drop_action()`. The supervisor keeps the `ChildControl` of every live child, so it can switch them all to `Detach` at reload (K13). | 01 C5, 04 change 2 |
| K04 | Windows jobs. Each owned record has one named job; there is no per-session job, so transfer and retention move nothing. Breakaway is disallowed. `DropAction::Detach` clears `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, and the daemon keeps its handle to the job in the registry until the job has no processes, because a named job object loses its name when its last handle closes (Microsoft, object life cycle). Detached and retained jobs keep their name across a reload, since the duplication includes them. After a daemon exit or crash without a reload the name is gone: the processes live on, and phase 03 recovers the record from the ledger identities and the phase 02 marker scan. An exec-style reload on Windows (spawn replacement, then exit, `crates/jcode-base/src/platform.rs:485-516`) passes job handles with `DuplicateHandle` into the successor (`windows_job::duplicate_all_into`, `Job::from_duplicated`, through `detached::replace_process_with`). Job handles are never made inheritable, because inheritance would leak them into every child. | 01 C7, 04 change 4, 05 change 6, 03 handoff |
| K05 | Windows exit codes. A job does not keep its members' exit codes. A record re-adopted on Windows reports the exit code only when the reload-persistable wrapper wrote it to the task status file. Otherwise the code is `unknown`, and the UI shows it as unknown, never as 0. | rev04 3 |
| K06 | Linux cgroup v2: one leaf per owned record under one delegated daemon scope, not one per session. Transfer and retention then move nothing. | 01 C6 |
| K07 | `jcode-sdk` depends on `jcode-process`. It already reaches `jcode-core`, `jcode-storage` and `jcode-logging` through `jcode-todo-policy` (`crates/jcode-sdk/Cargo.toml:8-26`). Phase 06 L06-14 calls the crate instead of keeping copies. | 01 section 7.4, 01 C8, rev06 1 |
| K08 | `ProcessRecord` v1 gains:<br>- `on_daemon_exec: Preserve or Terminate`, default `Preserve`. A record whose control pipe is close-on-exec (pooled MCP stdio, LSP stdio, the chatgpt-web DevTools pipe) is `Terminate`, and the successor terminates it after the handoff.<br>- `daemon_instance: { identity: ProcessIdentity, instance_token }`, where `instance_token` is the per-image `process_instance_token` (`crates/jcode-base/src/background/model.rs:104-108`). An exec'd successor has the same PID and start time but a new token, so it is distinguishable from its predecessor. | 06 C1, 05 change 4, rev05 8 |
| K09 | Terminal records. `terminate_*` moves a record to `Reaped`, `Exited` or `Lost` and keeps it in the store for one hour (`CLOSED_RECORD_KEEP`, a constant), so the UI and `jcode processes show` can report the outcome. `sweep_expired` then deletes it. The audit log is the permanent history; `jcode processes show <id>` falls back to it. | rev10 6 |
| K10 | `ReapReason` is one enum in `jcode-background-types`: `TurnCancel`, `UserCancel`, `SessionEnded`, `Timeout`, `RetentionExpired`, `OrphanGraceExpired`, `DaemonStop`, `DaemonExec`, `PoolIdle`, `Idle`, `Unresponsive`, `CapExceeded`, `HotProcess`, `LegacyReap`. Wire enums that can grow (`ReapReason`, `ProcessActivity`, `ProcessState`, `ProcessRole`) carry a `#[serde(other)] Unknown` variant so that older clients do not reject a whole frame. | 04 change 6, 06 C7, rev10 2, rev10 4 |
| K11 | `register` accepts an already-running identity, used for crashpad attribution and `inherited_children` claims. | 06 C7 |

### 9.2 Supervisor API (replaces the list in section 3.3)

`register`, `adopt_residual(record_id, owner)`, `live_members(record_id)`, `terminate_owner(owner, reason, budget)`, `terminate_record`, `transfer_owner(from, to)`, `retain(record, ttl)`, `release(record)`, `reconcile_startup(host)`, `adopt_orphans(owner)`, `owned(owner)`, `all()`, `sample()`, `sweep_expired()`, `flush()`, `begin_shutdown()`, `prepare_handoff()`, `consume_handoff(handoff)`, `subscribe()`, `counters()`.

| ID | Ruling | Settles |
| --- | --- | --- |
| K12 | `adopt_residual(record_id, owner)` computes the survivors itself through `live_members`, using phase 04's survivor rule: group, session, job, cgroup, lineage and markers, excluding the root and zombies. It returns `None` when nothing survives. Callers never pass survivors in. | 04 change 3, rev04 5 |
| K13 | `terminate_owner` persists `Terminating` before the first signal and writes an owner tombstone (`$JCODE_HOME/processes/owners/<owner_key>.ended`). Reconciliation reads the tombstone, never the session's on-disk status label. | 05 change 4, rev05 1 |
| K14 | Offline mode. `Ledger::open_offline(jcode_home)` takes the same per-record locks as a daemon. Through it, the CLI (`jcode processes`, and the `jcode server stop --force` fallback sweep) can list records and terminate records whose `daemon_instance` is dead. It never touches records of a live instance. | 05 handoff, rev05 4, 10 change 2 |
| K15 | `transfer_owner` is called once per transfer, by phase 05's continuity code (resume, `/clear`, detached-source retirement, debug `clear`). Phase 04's `BackgroundTaskManager::transfer_session(old, new)` only re-keys background tasks and never calls `transfer_owner`. | rev04 6 |
| K16 | The handoff API is phase 05's `prepare_handoff()` and `consume_handoff(handoff)`, carried in `JCODE_PROCESS_HANDOFF=<json>`. Phase 03's `JCODE_PROCESS_PREDECESSOR` is removed. | rev05 3 |

### 9.3 Lifecycle rules

| ID | Ruling | Settles |
| --- | --- | --- |
| K17 | Reconciliation (D7, refined). Records are handled by the first rule that matches, and every read that drives a decision happens under the record lock:<br>0. A record of a live foreign instance (identity and `instance_token` both match a running daemon other than this one) is skipped. A record with a `HandoffMark` whose `daemon_instance.identity` is still alive is never claimed by another instance, whatever `HANDOFF_WINDOW` says (K48 CR-13).<br>1. Identity mismatch: the record closes as `Lost`. A missing primary file with a present backup or temporary file (the Windows atomic-write window, `crates/jcode-storage/src/lib.rs:613-623`) is read from the backup, never quarantined.<br>2. A record handed off to this instance (`consume_handoff`) is re-adopted unchanged. If its owner session is not restored in this instance, it enters `OrphanPending`. A record with `on_daemon_exec: Terminate` is terminated (`DaemonExec`).<br>3. `Retained` and not expired: re-adopted.<br>4. An owner tombstone exists, or the record is `Terminating`: terminated (`SessionEnded`).<br>5. `Session` owner under a dead instance, with no tombstone: `OrphanPending` for `orphan_grace`. A resume within the window transfers ownership (K15); expiry terminates it (`OrphanGraceExpired`). The crash scan's `Closed` label on an idle session does not count as an end.<br>6. `Server` owner of a dead instance that was not handed off: terminated (`DaemonStop`).<br>The phase 03 decision table and phase 05 section 7 implement exactly this order. | rev05 1, 2, 8; rev03 3, 4; 06 C2; 05 change 2 |
| K18 | Reload quiesce. Before an exec reload aborts live tasks, `prepare_handoff()` switches every live `ChildControl` to `Detach` and marks this instance's `Running` records for handoff. Aborting a foreground run then never kills its process tree. The successor re-adopts the run as a session-owned record and posts one notice to the session: "`<command>` continued as task `<id>` after reload". Phase 04 owns the conversion of a foreground run into a record; phase 05 owns the call order in `reload.rs`. | rev04 1 |
| K19 | `ServerReloadSignal` carries a generation counter, not a one-shot flag. A consumer captures the generation when it starts and reacts only to a newer one. An aborted reload, or a test-mode reload that keeps serving (`reload.rs:160-171`), never leaves a set signal behind. | rev04 2 |
| K20 | Windows console. The daemon is launched through `jcode_process::detached` with `CREATE_NEW_PROCESS_GROUP` and `CREATE_NO_WINDOW`, matching the SDK (`crates/jcode-sdk/src/launch.rs:488-489`), so it no longer shares the client's console (`src/cli/dispatch.rs:1494-1498`). It also installs a blocking `SetConsoleCtrlHandler` that runs `graceful_stop` for the close event, and for logoff and shutdown if Windows ever delivers them (K43 says it does not, for an interactive process), within `daemon_exit_budget_ms`. Owner: phase 05, using phase 01's `detached.rs`. | rev05 6 |
| K21 | Debug `clear` updates the session-map key together with the session id, then transfers ownership (K15). | rev05 7 |
| K22 | D2 also ends sessions on: group-transfer eviction, the end of an inline swarm subtask, and `jcode repl` exit. | 05 change 3 |
| K23 | D1 exception classes. Each allowlist entry names exactly one class:<br>- `user-handoff`;<br>- `jcode-runtime` (the daemon, companion, API bridge, Windows listener and keepalive, temp build server);<br>- `self-bounded` (a bound enforced by the process itself: ControlPersist, the cloud turn supervisor, the power-inhibit TTL);<br>- `bounded-one-shot` (awaited with a deadline or a kill);<br>- `exec-in-place`;<br>- `sdk-host`. | 06 C3 |
| K24 | D13 discovery also covers bridge session daemons and holders of the chatgpt-web profile. A process holding the jcode-private chatgpt-web profile is reaped at launch while `profile.lock` is held, because that profile is never the user's. | 06 C6 |
| K25 | Crashpad. On macOS the profile argv marker does not reach `chrome_crashpad_handler`, which double-forks to PPID 1. Attribution uses start-window correlation plus the handler's `--database` argument, implemented once in phase 06's `browser_process.rs` and reused by phase 07. | 06 C5, rev06 2 |
| K26 | Browser discovery. `chromium_executable` takes a flavor filter. chatgpt-web calls it with `ChromeOnly`, which keeps today's candidate set; the managed browser (phase 07) calls `Any`. | rev10 8 |
| K27 | Pooled MCP servers start their idle-stop timer at spawn, so a server that no session ever leases still stops after `mcp_idle_timeout`. | rev06 6 |
| K28 | Scratch keep rules. A `SingletonLock` from another host, or a keep rule with no live holder, keeps an entry only until `scratch_retention` has passed since the entry's last modification, and only when no live process has open files under the entry. A macOS hostname change therefore cannot pin an entry forever. | rev06 5 |
| K29 | Notifications for a session with no live client use `fanout_live_client_event` (`crates/jcode-app-core/src/server/state.rs:552`), not `fanout_session_event`, which falls back to the primary channel and reports 1 (`:535-536`). | rev03 1 |

### 9.4 Configuration, wire and governance

| ID | Ruling | Settles |
| --- | --- | --- |
| K30 | Section 3.4 gains `mcp_idle_timeout = "10m"`. `browser_idle_timeout` accepts `1m` to `24h`; `0` is rejected, because a managed browser without an idle stop would bring back the incident. | 06 C4, rev10 5 |
| K31 | Phase 10, as protocol integrator, adds `Request::ShutdownServer { id, budget_ms: Option<u64> }` and its CLI JSON fields. S2 depends on U1. | 05 change 7, rev05 5 |
| K32 | Telemetry counters get an explicit insert branch and a retention entry in the telemetry worker. Listing the event name alone stores nothing (`worker.js:1212-1239`, `:1039`). | rev10 1 |
| K33 | Record owners in `architecture/*.json` follow phase 00 section 3. Phase 10 uses `phase10-process-surfaces`. New records go only into `architecture/process-supervision-ownership.json`, never into harmonization fragments. A file that already has a record keeps its owner. | 00, rev for 05, 07 and 08 |
| K34 | No file this plan creates exceeds 500 lines, test files included. Phase 04's `background/tests/*` budgets are split to 500 or less. | 00, rev04 4 |
| K35 | `crates/jcode-app-core/src/server/client_lifecycle.rs` (3987 lines, over its 3973-line exception) is integrated by phase 05. Phase 10 delivers its request-dispatch patch against phase 05's extraction, and phase 00 G2 renews the extraction decision before the first change. | 10 change 3, rev04 |
| K36 | AGENTS.md wrongly says `jcode run` is served by the long-lived daemon (`src/cli/commands.rs:2788`). Phase 10's documentation task corrects it. | 05 change 9 |

### 9.5 Second-round rulings

| ID | Ruling | Settles |
| --- | --- | --- |
| K37 | Wire DTOs for process control live in `crates/jcode-background-types/src/process_control.rs`. `jcode-protocol` and `jcode-harness-api` gain a dependency on `jcode-background-types`, which depends only on `serde` (`crates/jcode-background-types/Cargo.toml`), so no cycle is possible. | 10 change 1 |
| K38 | `jcode_process::snapshot::open_paths(pid) -> Option<Vec<PathBuf>>` (macOS `PROC_PIDLISTFDS` with `PROC_PIDFDVNODEPATHINFO`; Linux `/proc/<pid>/fd`; Windows `None`, where the directory rename is the check). The descriptor walk lives once in `snapshot/fds.rs`; phase 09's port attribution and phase 08's keep rule both call it. Phase 01 task L01-23 delivers it at X2. | 08 handoff, 06/07/08/10 editor |
| K39 | Raw-spawn allowlist entries for sites that a later milestone migrates carry `class: "pending"` and `migrate_by: <milestone>`. Phase 11 (F1) fails if any `pending` entry is left. | 00/01/02 editor |
| K40 | The `JCODE_PROCESS_HANDOFF` JSON may reference a handoff file (`$JCODE_HOME/processes/handoff/<instance_token>.json`, mode 0600) for data that does not fit an environment variable, such as Windows duplicated job handle values. The successor deletes the file after `consume_handoff`. If an exec fails and the old runtime keeps serving, it calls `consume_handoff` on its own handoff, which restores every control to its previous drop action. | 00/01/02 editor, 04/05 editor |
| K41 | Owner tombstones (K13) are removed when a new record is registered for the same owner (a resumed or reused session id), or when `sweep_expired` finds no non-terminal record for the owner after `CLOSED_RECORD_KEEP`. | 04/05 editor |
| K42 | `LineageTracker` has `track`, `untrack`, `members`, `settle`, `events` and `stats`. `LineageEvent` is `Discovered`, `Exited`, `Truncated`, `Unattributed` or `Resync`. D10 Linux limit: an escape with no delegated cgroup leaf and no marker is reported as `Unattributed` and never signalled; an unattributed zombie is counted in `LineageStats.unattributed_zombies`, never reaped by the tracker (it cannot be told apart from a raw `Command` child whose own `Child` has not yet waited, and reaping it would steal that exit status), and reaped by the next exec reload's `inherited_children` snapshot or by init when the daemon exits. Bound: it lives at most until the next reload or daemon exit; above 256 the tracker logs one warning naming their pgids. Phase 13 measures the rate. | 02 C2, C3 |
| K43 | Windows only delivers logoff and shutdown console events to services. For the daemon, a logoff or shutdown therefore ends the process without `graceful_stop`. Its jobs die through `KILL_ON_JOB_CLOSE`, and the next start closes the records as `Lost` (K17 rule 1), so nothing leaks. The close event is handled. | 04/05 editor |
| K44 | Process notifications have one pipeline. Phase 09 (and phases 03, 04 and 07) emit typed `ProcessActivity` events through `ProcessSupervisor::subscribe()`. Phase 10's single notice module turns them into `ServerEvent::Notification` with the scope `process_activity`, delivered through `fanout_live_client_event` (K29) and the mobile push summary. Phase 09 does not build its own notifier. A client that meets an unknown `ProcessActivity` variant ignores that event (K10); it never fails the frame. | 03/09 editor |
| K45 | Every milestone that changes code depends on G2, because a file over 500 lines must have its extraction decision before it is changed (section 5). X1 gains G2, so every later milestone inherits it. | 03/09 editor |
| K46 | Amends K41. `register` for a `Session` owner that has a tombstone deletes the tombstone only when `SupervisorHost::live_here(session_id)` is true. That holds for a resumed or reused session id, because publishing a session writes its `active_pids` marker (`Session::register_presence_markers`, `crates/jcode-base/src/session.rs:1217-1221`) before any turn runs. It is false for a turn that outlived its session's end, because `remove_session_entry` removes the marker (`crates/jcode-app-core/src/server.rs:191-202`). In that case a `RegisterRoot::Spawning` request is refused with `SupervisorError::OwnerEnded` and no child starts, a `RegisterRoot::Running` request is recorded and terminated at once with `ReapReason::SessionEnded`, and the tombstone stays. `DefaultHost` answers `live_here = true`, so headless runs keep the K41 behavior. Without this, a spawn that lands after `terminate_owner` returned would delete the tombstone and live unowned until the next daemon start. | root, after the 03 fixer |
| K47 | Phase 13's contract requests C1 to C6 are accepted. Phase 03 terminates even when a ledger write fails and records it afterwards (C1); makes every file under `processes/` owner-only on all four OSes (C2); redacts the values of `--password`, `--token`, `--secret` and `--api-key` (C3); and makes `transfer_owner` crash-safe with a transfer intent file (C4). `jcode-process` gains `failpoint.rs` and the feature `failpoints`, and the root package gains `qualification = ["jcode-process/failpoints"]`, through phase 01 as `Cargo.toml` integrator (C5). Phase 02's `escape_rate.rs` JSON gains `unattributed_reported` and `signals_to_unattributed` (C6). The F41 test is `bg_cancel_refuses_other_sessions_task`: phase 04 L04-17 creates it with the `cancel_owned` check, and phase 10 L10-10 extends it with the `/processes` error text. | root, after phase 13 |
| K48 | Phase 12's change requests CR-1 to CR-13 are accepted. Legacy pass (phase 03 L03-11): it runs at every daemon start on the snapshot reconciliation already takes, dedupes by identity, and emits `LegacyDiscovered` only when it created a new record (CR-1). Every `Legacy` record carries `evidence: strong` or `weak` with the matched items, and the `reap` policy, `jcode processes reap --legacy` and the `/processes` reap action act on strong groups only (CR-2). `status_identity` requires argv to equal a wrapper script exactly (CR-3), and `LEGACY_WRAPPER_SCRIPTS` holds the wrapper of every pinned baseline (CR-10). A bridge pid file matches only when argv is the bridge's `browser session start <name>` command (CR-4). Roots come from the free function `jcode_base::process_supervision::legacy_roots()` (phase 12 L12-09), which `current_policy()` stores in `SupervisorPolicy.legacy_roots`, so the pass reads them through `host.policy()` and `SupervisorHost` gains no method (CR-5, K51). Exclusions X3 to X5 of phase 12 section 7.4 apply (CR-11). Kill switch D14: with supervision off, phase 04 still calls `adopt_residual` and records the residual, without the residual text (CR-6); phase 05 `session_ended` still calls `terminate_owner`, which writes the tombstone and `would_terminate` lines and signals nothing (CR-7); and a K46 refusal becomes an allowed spawn with a `would_refuse` audit line (CR-12). Config `save_snapshot` keeps top-level tables that `Config` does not know by merging into the existing `toml_edit` document (CR-8). K17 row 0: a record with a `HandoffMark` whose `daemon_instance.identity` is still alive is never claimed by another instance (CR-13). New milestone M4 (phase 12, after P2) holds L12-17, the kill-switch removal (CR-9). | root, after phase 12 |
| K49 | FreeBSD (D15) is built from these mechanisms, in the existing modules and phases, and tested in FreeBSD VM jobs (`freebsd-process.yml` of L00-11, `process-compat.yml` of L12-18, the `freebsd` job of L13-30) on releases 15.1 and 14.5 (phase 13's `freebsd` job and phase 14's drill run both; the canary and stable FreeBSD archives are built on 14.5, L14-14). **Ownership:** the daemon calls `PROC_REAP_ACQUIRE`; the direct child's pid is its subtree id; `PROC_REAP_KILL` with `REAPER_KILL_SUBTREE` is repeated until it kills nothing, because on 14.x and 15.0 it is not atomic against forks; adopted zombies are reaped per pid from the `PROC_REAP_GETPIDS` list with `waitid(P_PID)`, never `waitpid(-1)`, since tokio on FreeBSD uses SIGCHLD and per-pid `try_wait`. **Identity:** `(pid, ki_start)`, matched also by `ki_start` minus `kern.boottime` so a clock step does not mismatch; no process descriptors, because std and tokio cannot use them. **Snapshot:** hand-rolled sysctl (`kern.proc`, `KERN_PROC_FILEDESC` for `open_paths` and listening ports), with the structs libc lacks in `freebsd_abi.rs`; no libkvm, no `sysinfo`, no rctl. **Reload:** the reaper survives `exec`; the old daemon is awaited with kqueue `NOTE_EXIT`. **Browser:** `/usr/local/bin/chrome`, preflight of `kern.ipc.shm_allow_removed=1`, no crashpad. **Limits**, each a measured row in phase 13's register: no kill-on-reaper-death; the fork race; changed-uid descendants and pre-acquire descendants unowned; pid reuse and clock steps; unreadable env, cwd and files for tainted or jailed children; `NOTE_TRACK` loss; rctl off; browser prerequisites. Supported releases: 15.1 and 14.5. 14.4 (end of life 2026-12-31) is not tested. Research: [06 FreeBSD](research/06-freebsd.md). | D15, D10 | all phases |
| K50 | Phase 14's requests C1 to C7 and the release source (D16) are settled. **C1 accepted and extended:** phase 10 L10-14 adds `build_channel` and `is_ci`, taken from `telemetry_envelope()` (`crates/jcode-telemetry-core/src/lib.rs:719-728`), to the `process_supervision` payload, and the daemon sends the event every 24 hours even when every counter is zero, so installs with `supervision_enabled = false` are counted by alerts A1 and A8. **C2 accepted:** L13-24 gives `soak.py` `--binary` and `--hours`, and the signals bar reports `not_applicable` on a release binary. **C3 amended:** `jcode server promote <previous>` then `server reload --force` alone does not downgrade when the previous binary file is older than the running one, because `reload_exec_target` refuses a strictly older candidate (`crates/jcode-app-core/src/server/reload_exec_target.rs:37-111`, `util.rs:179-212`). Phase 12 L12-14 therefore covers both paths: path R (reinstall the previous release with fresh files, then `reload --force`) and path P (`promote` of a binary touched to a newer mtime, then `reload --force`), and checks that `promote` of an untouched older install changes nothing. Phase 14 R3 and drill step D5 use both. Each records the outcome for a session-owned and a retained process across downgrade and re-upgrade. **C4 accepted:** one kill-switch removal entry condition, in phase 12 section 7.7: release N (`X.Y.Z`) stable for at least 28 days, N+1 the first minor release after N, no open B1 or B3 blocker issue and alert A1 below its watch threshold for the last 14 days, and Q1's suites minus the kill-switch cases pass on the N+1 candidate. Phase 12 L12-17 and phase 14 L14-10 and C4 copy it word for word. **C5 amended:** `members_preview` holds at most 16 entries, so `OwnedProcessSummary` gains `member_pids` (every live member PID, at most 1024, like the record's member list) in phase 03, phase 10 section 3.2 and phase 11's freeze. **C6 amended:** phase 10's runbook decision tree has eight branches, not six: hot process, leaked after session end, legacy orphans, retained past need, escape suspected, daemon down, supervision broke something (alert A1) and caps reached (alert A5). Phase 14 maps its alerts to exactly these names. **C7 accepted:** phase 12 L12-18 passes `JCODE_BUILD_GIT_HASH`, `JCODE_BUILD_GIT_DATE` and `JCODE_BUILD_GIT_DIRTY=false` into the FreeBSD VM build of B0. **D16 as default:** phase 14 makes the release repository the build-time constant `JCODE_RELEASE_REPO` (set by `crates/jcode-build-meta/build.rs` from the env var, else `GITHUB_REPOSITORY`, else the `origin` remote, else `SiavZ/jcode`), used in place of `GITHUB_REPO` (`crates/jcode-app-core/src/update.rs:31`, `:208`, `:272`, `:352`, `:745`, `update_stable.rs:102`, `update_preview.rs:146`, `update_dev_guard.rs:129`) and in the installers; adds the FreeBSD arm to `get_asset_name`; lets `release.yml` and `preview.yml` run in the fork; makes FreeBSD a required stable asset (nine files, as `RELEASING.md` already lists); fixes the stable pipeline failures (tag and `Cargo.toml` version, exact-commit CI) and reopens the preview channel (dispatch-only, keyed to the next version). No "upstream-integration step" exists. The owner's alternative, to ship through upstream, stays a one-line note in phase 14. **Finding 5:** phase 10 L10-15 corrects the stale `canary` line of `AGENTS.md:74` (the self-dev canary is a manifest field, `crates/jcode-build-support/src/lib.rs:65-84`; `builds/canary` is made only by a debug command). | root, after phase 14 |
| K51 | Contract cleanups with the K50 batch. D13 and D14 are rewritten to match K48 and phases 03, 04, 05 and 10: the legacy pass runs at every daemon start, finds wrappers by exact argv under the phase 12 section 7.4 parent rule (never PPID 1), and covers five sources; D14 lists the three off-mode behaviors (CR-6, CR-7, CR-12). The legacy roots have one name and one place (K48 CR-5). `milestone-graph.json` outputs are filled from each phase's header Produces lines (README section 7 template): phase 11 L11-16 verifies that every milestone `output` matches its phase's current Produces lines and updates both together, and the single source for B1 to B6 is phase 04's header Produces line. K51 also covers the resource caps: with supervision off, a spawn over a phase 09 cap is allowed and recorded with a `would_refuse` audit line that names the cap, as CR-12 does for the K46 refusal (phase 09 L09-05). D14 states the exact guarantee of re-enable and the limit of the kill switch: the lineage tracker starts only at daemon start, so an unmarked escapee that leaves containment while off is not recovered. | root, after phase 14 |

### 9.6 Milestone graph edges added

M4 (new, phase 12) depends on P2 (K48). X1 gains G2, B2 gains R3, B6 gains T5, V1 gains T5, U2 gains R3, W3 gains U2 and V3, V3 gains X3, D1 gains O5, S1 gains G2, S2 gains U1, S4 gains B3, and U3 gains O3. X2 gains G1, because its acceptance runs in the CI jobs of G1 (L00-11). With these edges the graph is still acyclic ([milestone-graph.json](milestone-graph.json)).
