# Phase 09: Resource governance

Execution mode: parallel.

Depends on: O3 and X2 (R1, R3), O3 and O5 (R2). See [milestone-graph.json](milestone-graph.json).

Produces:
- R1: the resource sampler and CPU-hot detection for processes of idle sessions, with typed `ProcessActivity` events that phase 10's notice module delivers to clients (README K44).
- R2: per-session caps enforced at `register`, with the error text the agent sees, and TTL enforcement for retained processes.
- R3: listening-port attribution on macOS, Linux, Windows and FreeBSD (D15), ports in the residual-adoption tool result (D3), and port-conflict help.

The sections follow the template of [README section 7](README.md#7-phase-file-template); the header lines above are section 1.

## 2. Goal, findings covered and limits

Goal: an owned process that burns CPU while nobody is working, that outlives its retention, or that holds a port another command needs is noticed, named and stopped through one path, at a cost small enough to run all the time.

| Finding | Contract that closes it | Milestone |
| --- | --- | --- |
| F32 no CPU-hot detection | `sample()` aggregates CPU per record over `hot_window`. A record whose owner session was idle at every sample in the window and whose average is at or above `hot_cpu_percent` raises one `ProcessActivity::Hot` event, and is terminated with `ReapReason::HotProcess` when `hot_action = "terminate"`. | R1 |
| F32 no caps | `register` refuses a spawn above `max_tasks_per_session` or `max_processes_per_session` with `SupervisorError::CapExceeded`, whose text tells the agent what is running and how to free capacity. The refusal is audited with `ReapReason::CapExceeded`. | R2 |
| F32 no port attribution | `ports::listening_ports` per OS fills `ProcessRecord.ports`; the residual tool result, `bg status` and `/processes` show them; `ports::holder(port)` answers "who holds this port" for conflict advisories. | R3 |

F32's owner milestone is R1 ([FINDINGS.md](FINDINGS.md)). R1 closes the CPU part; R2 and R3 close the cap and port parts, and phase 13 traces all three to F32.

Contributions: D4 TTL expiry for phase 04's `bg retain` and phase 10's `/processes`; `ports::holder` for phase 07's W3 advisory on hand-launched browsers; `ProcessActivity::Hot`, `RetentionExpired` and `CapReached` events and the summary fields `hot`, `cpu_percent`, `rss_bytes`, `ports` and `ports_partial` for phase 10.

Limits, stated once:
- Only TCP listening sockets are attributed. UDP and Unix-domain sockets are not, because they do not cause the port collisions seen in the incident.
- On Linux, ports are read in the network namespace of each record's root process. A process that moves itself into another namespace after spawn is attributed in its own namespace only if it is the root.
- On macOS, a hardened or sandboxed process may refuse `proc_pidfdinfo` (EPERM). The port list then omits that process and `OwnedProcessSummary.ports_partial` is set. Phase 13 measures how often this happens with Chrome.
- FreeBSD (D15, limits F-5 and F-7): ports come from the `KERN_PROC_FILEDESC` records of owned, same-uid, same-jail processes that are not setuid-tainted (no pcblist sysctls), so a listener of any other process is not attributed and `ports::holder` answers `Free` for a port held only by such a process; `ports_partial` is set when a descriptor read fails. A TCP socket with a local address and an empty peer is reported, which can include a bound socket that never called `listen`. rctl and racct are compiled into GENERIC but `kern.racct.enable` is 0 and rules are root only, so governance polls and never uses them.
- A busy session is never notified about CPU. A process that burns CPU while its session works is the work.

## 3. Evidence and entry conditions

Paths are repository-relative at baseline `314c250d67`, re-read by the writer.

| Claim | Evidence | Mark |
| --- | --- | --- |
| Whether a session has a turn running is known in memory only, through `has_active_turn`; the client state already uses it for `is_processing` | `crates/jcode-app-core/src/turn_cancel_registry.rs:178-183`, `crates/jcode-app-core/src/server/client_state.rs:136-142` | VERIFIED |
| The on-disk `streaming_pids` marker cannot tell an exec'd image from its predecessor, because exec keeps the PID | `crates/jcode-storage/src/active_pids.rs:124-184`, `crates/jcode-app-core/src/server/reload.rs:255-272` | VERIFIED (exec), INFERRED (marker staleness) |
| `ServerEvent::Notification { from_session, from_name, notification_type, message }` exists, and `NotificationType::Message { scope, channel, tldr }` carries a free-form scope | `crates/jcode-protocol/src/wire/events.rs:997-1009`, `crates/jcode-protocol/src/notifications.rs:6-44` | VERIFIED |
| `fanout_live_client_event` sends only to a session's live attachments and returns how many accepted the event: 0 when the session has no `SwarmMember`, no live attachment, or every send fails. `fanout_session_event` instead falls back to the member's primary `event_tx` when no attachment is live and then reports 1, so its count cannot tell whether a client received anything (README K29). Background tasks use `fanout_session_event` with `from_session: "background_task"` | `crates/jcode-app-core/src/server/state.rs:552-570`; `:509-549`, fallback `:535-536`; `send_event_to_targets` `:417-422`; `crates/jcode-app-core/src/server/background_tasks.rs:94-120` | VERIFIED |
| Live attachments of a session are `SwarmMember.event_txs` | `crates/jcode-app-core/src/server/state.rs:214-215` | VERIFIED |
| A tool's `Err` reaches the model as a tool result `Error: {e}` with `is_error: true` | `crates/jcode-app-core/src/tool/bash.rs:871-881`, `crates/jcode-app-core/src/agent/turn_loops.rs:1549-1566` | VERIFIED |
| The existing runtime memory sampler measures only the daemon itself, and its macOS snapshot is empty, so it cannot host per-process governance | `crates/jcode-base/src/process_memory.rs:228-240`, `crates/jcode-app-core/src/server.rs:1163-1170` | VERIFIED |
| jcode already calls libproc through hand-written `#[repr(C)]` bindings, and `proc_listallpids` through `libc` | `crates/jcode-core/src/stdin_detect.rs:263-285`, `crates/jcode-build-support/src/prune.rs:398-410` | VERIFIED |
| `libc` 0.2.191 exposes `proc_pidinfo`, `proc_pidfdinfo`, `proc_fdinfo`, `proc_taskinfo`, `PROC_PIDLISTFDS`, `PROC_PIDTASKINFO` and `PROX_FDTYPE_SOCKET`, but not `socket_fdinfo`, `socket_info`, `in_sockinfo`, `tcp_sockinfo`, `PROC_PIDFDSOCKETINFO`, `SOCKINFO_TCP` or `TSI_S_LISTEN` | local `~/.cargo/registry/src/*/libc-0.2.191/src/unix/bsd/apple/`; `Cargo.lock` pins `libc` 0.2.191 | VERIFIED (reviewer grep of the crate source) |
| xnu constants: `PROC_PIDFDSOCKETINFO = 3`, `SOCKINFO_TCP = 2`, `TSI_S_LISTEN = 1`, `INI_IPV4 = 0x1`, `INI_IPV6 = 0x2` | https://raw.githubusercontent.com/apple-oss-distributions/xnu/main/bsd/sys/proc_info.h; the macOS SDK header `usr/include/sys/proc_info.h` (lines 366-367, 415, 530, 777) | VERIFIED (local SDK header) |
| `pti_total_user` and `pti_total_system` are Mach ticks, not nanoseconds, and need `mach_timebase_info` on Apple Silicon | https://github.com/nushell/nushell/pull/6457, https://bugzilla.mozilla.org/show_bug.cgi?id=1753310 | INFERRED |
| Linux: `/proc/<pid>/stat` fields 14 and 15 are CPU ticks; `/proc/<pid>/fd/*` links read `socket:[inode]`; `/proc/<pid>/net/tcp` shows that process's namespace | https://man7.org/linux/man-pages/man5/proc_pid_stat.5.html, https://man7.org/linux/man-pages/man5/proc_pid_fd.5.html, https://man7.org/linux/man-pages/man5/proc_net.5.html, https://www.kernel.org/doc/html/latest/networking/proc_net_tcp.html | INFERRED |
| Windows: `GetExtendedTcpTable(..., TCP_TABLE_OWNER_PID_LISTENER, ...)` returns rows with `dwOwningPid` and a network-order `dwLocalPort`; it needs feature `Win32_NetworkManagement_IpHelper`, which the workspace does not enable | https://learn.microsoft.com/en-us/windows/win32/api/iphlpapi/nf-iphlpapi-getextendedtcptable, https://learn.microsoft.com/en-us/windows/win32/api/tcpmib/ns-tcpmib-mib_tcprow_owner_pid; `crates/jcode-base/Cargo.toml:152` | INFERRED (docs), VERIFIED (features) |
| `crates/jcode-app-core/src/tool/mod.rs` has 1771 lines. Its ownership record owner is `phase00-crate-jcode-app-core`, and its extraction decision is a `bounded-exception` with `max_lines` 1768 that expires on 2026-12-08, so it already fails | `architecture/app-core-ownership.json:55`, `architecture/extraction-decisions.json:94-95`; phase 00 section 2 | VERIFIED |
| No published per-call cost exists for these APIs | sub-agent search | INFERRED |
| FreeBSD per-process data: `kinfo_proc` carries `ki_runtime` (CPU in microseconds) and `ki_rssize` (resident pages); `KERN_PROC_FILEDESC` returns packed `kinfo_file` records with `kf_type`, `kf_sock_domain`, `kf_sock_type`, `kf_sock_protocol`, `kf_sa_local` and `kf_sa_peer`. `libc` 0.2.191 lacks the `kinfo_file` layout, so `jcode-process/src/freebsd_abi.rs` (phase 01) holds it | [research 06](research/06-freebsd.md) sections 2 and 4 and the local-definitions list (FreeBSD `sys/user.h`, `kern_proc.c:1168`) | VERIFIED (headers and source), UNVERIFIED on a running VM until L09-13 |
| FreeBSD rctl: `RACCT`, `RACCT_DEFAULT_TO_DISABLED` and `RCTL` are in amd64 GENERIC, `kern.racct.enable=0` until a loader tunable and reboot, rules are root only | research 06 section 5 (`GENERIC:88-94`, `rctl.4`) | VERIFIED |

Entry conditions:
- O3: the `ProcessSupervisor` API of README section 9.2 (`register`, `terminate_record`, `retain`, `sample`, `sweep_expired`, `subscribe`, `counters`), `SupervisorHost::busy`, `ProcessRecord.ports`, the `subscribe()` broadcast that carries this phase's `ProcessActivity` events, and the maintenance task that runs `sample` and `sweep_expired` every `scan_interval` ([03](03-ownership-ledger-and-supervisor.md) section 4.4).
- O5: `SupervisorPolicy` fields `hot_cpu_percent`, `hot_window`, `hot_action`, `max_tasks_per_session`, `max_processes_per_session`, `retained_default_ttl`, `retained_max_ttl`, `scan_interval`.
- X2: `snapshot::info(pid)` returns `cpu_time_ns` (a `u64` in nanoseconds) on every OS (Linux ticks, macOS Mach units, Windows 100 ns units and FreeBSD microseconds, each converted in phase 01; `Job::cpu_time_ns()` uses the same unit; on macOS converted with `mach_timebase_info`, on FreeBSD from `ki_runtime` microseconds) and `rss` in bytes (on FreeBSD `ki_rssize` times the page size from `sysconf(_SC_PAGESIZE)`). This phase depends on that unit contract and its tests in phase 01. X2 also delivers the one descriptor walk, `snapshot/fds.rs` (phase 01 L01-23, README K38), whose socket descriptor list the port backends consume; phase 08's `open_paths` keep rule uses the same walk.
- G2 (phase 00): the renewed extraction decision for `crates/jcode-app-core/src/tool/mod.rs` must exist before L09-10 adds its `mod` line (section 10).

## 4. Proposed modules and owners

### 4.1 File tree and line budgets

```
crates/jcode-process/src/supervisor/governance.rs        430  R1, R2  CpuWindow, sample(), hot detection, caps check
crates/jcode-process/src/supervisor/retention.rs         220  R2      TTL step of sweep_expired(), expiry events
crates/jcode-process/src/supervisor/ports/mod.rs         280  R3      listening_ports(), refresh(), holder(), refresh cadence, format_ports()
crates/jcode-process/src/supervisor/ports/macos.rs       280  R3      PROC_PIDFDSOCKETINFO per socket fd from snapshot::fds, repr(C) structs
crates/jcode-process/src/supervisor/ports/linux.rs       300  R3      /proc/<pid>/net/tcp{,6}, inode matching against snapshot::fds, per-namespace cache
crates/jcode-process/src/supervisor/ports/windows.rs     220  R3      GetExtendedTcpTable (IPv4 and IPv6 listeners)
crates/jcode-process/src/supervisor/ports/freebsd.rs     200  R3      TCP sockets from snapshot::fds kinfo_file records: kf_sa_local with empty kf_sa_peer; no pcblist sysctl
crates/jcode-process/tests/governance.rs                 450  R1, R2
crates/jcode-process/tests/ports.rs                      350  R3
crates/jcode-process/tests/governance_cost_probe.rs      200  R1, R3  ignored by default; phase 13 runs it
crates/jcode-app-core/src/tool/port_advisory.rs          190  R3      EADDRINUSE detection and advisory text
crates/jcode-app-core/src/tool/port_advisory_tests.rs    220  R3
```

The README tree names the directory `supervisor/ports/` because four OS backends with their FFI structs do not fit 500 lines in one file and share nothing but the facade.

### 4.2 Interface table

| Item | Signature | Notes |
| --- | --- | --- |
| `ProcessSupervisor::sample` | `(&self) -> SampleReport` | Run by phase 03's maintenance task every `scan_interval`; tests drive it through `tick(now)` (feature `test-support`). Reads `snapshot::info` for root and members of every held record. |
| `governance::CpuWindow` | ring of `(UnixMillis, cpu_ns_by_identity, owner_idle: bool)` | At most `hot_window / scan_interval + 1` entries per record (21 with defaults). CPU is summed over identities present in both ends of the window, so exited members never produce negative deltas. |
| `governance::check_caps` | `(&self, owner: &ProcessOwner, policy) -> Result<(), SupervisorError>` | Called first in `register`, so the `SpawnRegistrar::reserve` of a capped spawn fails and the error reaches the caller unchanged. |
| `SupervisorError::CapExceeded` | `{ kind: CapKind, limit: u32, current: u32, session_label: String, oldest: Vec<OwnedProcessSummary> }` | `Display` is the agent-facing text of section 4.5. |
| `ProcessSupervisor::sweep_expired` | `(&self) -> SweepReport` | This phase adds the TTL step: retained records with `expires_at <= now` are terminated with `ReapReason::RetentionExpired`. Phase 03 owns the other step (terminal records after `CLOSED_RECORD_KEEP`, README K09). |
| `ports::listening_ports` | `(pids: &[ProcessIdentity]) -> PortScan { ports: Vec<ListeningPort>, partial: bool }` | One OS backend per platform. Descriptors come from phase 01's `snapshot/fds.rs` (K38); a backend never lists descriptors itself. |
| `ports::refresh` | `(&ProcessSupervisor, &RecordId, budget: ProbeBudget) -> Vec<ListeningPort>` | Writes `record.ports` and `ports_partial` (no-fsync path). |
| `ports::holder` | `(&ProcessSupervisor, port: u16) -> PortHolder` | `Owned(OwnedProcessSummary)`, `Foreign { pid, command_summary }`, or `Free`. Owned records are checked first from cached ports, then refreshed. |
| `ports::format_ports` | `(&[ListeningPort]) -> String` | `127.0.0.1:5173, [::1]:5173`; at most 4 entries then `and N more`. |
| Activity events | `ProcessActivity::Hot`, `RetentionExpired`, `CapReached` (shapes in phase 10 section 3.1) | Sent on phase 03's `subscribe()` broadcast (section 4.7). This phase builds no notifier (K44). |
| `tool::port_advisory::advise` | `(output: &str, session_id: &str) -> Option<String>` | Called by the bash tool after a command exits (phase 04 integrates). |

`ports::refresh` and `ports::holder` are functions of the `supervisor::ports` module, not supervisor methods, so the supervisor API stays exactly the list of README section 9.2.

### 4.3 How "idle session" is defined

A record's owner is **idle** at a sample when:

| Owner | Idle when |
| --- | --- |
| `Session { session_id }` | `host.busy(session_id)` is false, that is `has_active_turn` is false |
| `Retained { origin_session_id }` | the origin session is not busy (always true once it has ended) |
| state `OrphanPending` or `Legacy` | always |
| `Server { scope }` | never sampled for hotness, because D12 targets processes in idle sessions and server services are shared by all sessions |

A record is **hot** when every sample in the last `hot_window` saw the owner idle, the samples cover the whole window, and the CPU consumed in the window divided by the window length is at least `hot_cpu_percent` percent of one core. Any busy sample resets the window. One `Hot` event is sent per hot episode; the episode ends after one full window below the threshold.

`has_active_turn` is the right source because it is the registry the server already trusts for `is_processing` and idle hibernation (`crates/jcode-app-core/src/server/idle_hibernation.rs:106`), and the turn registers before tools run and unregisters on every exit path (RAII, `crates/jcode-app-core/src/turn_cancel_registry.rs`). Phase 03's `DefaultHost` answers `busy = true`, so without an installed host nothing is ever hot.

### 4.4 Sampling cost budgets

These are proposals. Phase 13 measures them with `tests/governance_cost_probe.rs` on the CI runners and on an 18-core Mac with 512 owned processes, and either confirms them or changes the defaults with the measurement attached.

| Operation | Mechanism | Proposed budget |
| --- | --- | --- |
| CPU and RSS sample of one process | macOS `proc_pidinfo(PROC_PIDTASKINFO)`; Linux one read of `/proc/<pid>/stat` and `/proc/<pid>/statm`; Windows `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)`, `GetProcessTimes`, `K32GetProcessMemoryInfo` | at most 30 µs |
| One `sample()` pass at the default caps (512 processes) | sequential on the maintenance task | at most 15 ms, so under 0.05 % of one core at a 30 s interval |
| Port scan of one process | the shared `snapshot/fds.rs` walk (K38), then macOS `PROC_PIDFDSOCKETINFO` per socket fd; Linux one table read per namespace; Windows one table call per address family for all processes | at most 200 µs per process; Windows at most 5 ms per pass |
| Periodic port refresh | every 4th maintenance pass (2 min by default), held records only | at most 100 ms per pass |
| On-demand refresh (residual adoption, `bg status`, `/processes`) | `ports::refresh` with `ProbeBudget` | at most 1 call per second per record; residual adoption waits at most 400 ms in total (section 4.6) |
| `ports::holder` foreign lookup | Linux, macOS and FreeBSD: the `snapshot/fds.rs` walk (K38) over same-uid processes of the X2 snapshot; Windows: table lookup | at most 250 ms, then the answer is `Foreign { pid: unknown }`; at most 1 call per second per session |
| FreeBSD CPU and RSS sample of one process | `sysctl(KERN_PROC_PID)` into one `kinfo_proc`; no libkvm | at most 30 µs, same as the other OSes |
| FreeBSD port scan of one process | the shared `snapshot/fds.rs` `KERN_PROC_FILEDESC` walk, then a filter over the socket records already read; no second syscall | at most 200 µs per process, `ports::holder` foreign lookup at most 250 ms as on macOS and Linux |
| Memory | `CpuWindow` per record | under 2 KiB per record |

### 4.5 Caps and the error the agent sees

Counting, per `Session` owner, records in `Running`, `Residual`, `OrphanPending` and `Terminating`:
- **tasks**: number of records;
- **processes**: roots plus members still alive at the last sample.

`Server`, `Retained` and `Legacy` records do not count, and neither do terminal records that phase 03 keeps for one hour (K09). A cap of 0 disables it.

`register` checks both caps before anything is written or spawned. The bash tool returns the error, so the model reads `Error: ` followed by exactly:

```
Process limit reached for this session: 32 of 32 owned background tasks are still running (limit processes.max_tasks_per_session = 32). Nothing was started.
Oldest running tasks:
  bg_1a2b   2h 10m  pnpm run dev            listening on 127.0.0.1:5173
  bg_9c0d   1h 02m  chrome --headless=new   listening on 127.0.0.1:9222
  proc_...  0h 45m  node scripts/watch.js
Stop tasks you no longer need with `bg cancel <task_id>`, then retry. To keep a task after this session ends, use `bg retain <task_id>`; retained tasks do not count against this limit.
```

The process cap uses the same form with `processes` and `processes.max_processes_per_session`. At most 5 tasks are listed, oldest first; a record without a task id shows its record id. Command text is the redacted `command_summary`. Each refusal writes one audit line `refused` with reason `CapExceeded` and increments the `cap_refused` counter.

A process cap can also be exceeded after spawn, when owned processes fork. The supervisor never kills for that. At the sample that sees the breach it emits one `ProcessActivity::CapReached { session_id, processes, limit }`, and further `register` calls for that session are refused until the count is back under the cap.

### 4.6 Ports in the residual tool result and conflict help

#### 4.6.1 Residual adoption (D3)

Phase 04 (B2) builds the foreground tool result. After `adopt_residual`, it calls `ports::refresh(record, ProbeBudget::Residual)`. That probes once; when no survivor listens yet, it probes again after 300 ms, then stops, so the total added latency is at most 400 ms. The result lists each survivor on one line, at most 10 lines plus `and N more`:

```
The command exited, but 3 processes it started are still running. They are now background task bg_7f3a, owned by this session, and stop when the session ends.
  pid 4121  node .../vite        listening on 127.0.0.1:5173
  pid 4130  esbuild --service
  pid 4133  node .../postcss
Stop them with `bg cancel bg_7f3a`, or keep them after the session with `bg retain bg_7f3a 24h`.
```

A port bound later appears in `bg status bg_7f3a` and in `/processes` after the next periodic refresh.

#### 4.6.2 Port-conflict help

The incident's workers launched Chrome on fixed debug ports that collided (research 03 section 3.5). Two mechanisms help:
1. **After a failed bind.** `port_advisory::advise` scans the command output for `EADDRINUSE`, `address already in use` (any case) or `bind() failed`, extracts the port from the nearest `:<port>` or `port <port>`, and calls `ports::holder`. It appends one line to the tool result, for example:
   - owned by this session: `Port 9222 is already used by your task bg_9c0d (chrome --headless=new, started 2h 10m ago). Reuse it, stop it with bg cancel bg_9c0d, or let the program pick a free port (for Chrome: --remote-debugging-port=0).`
   - owned by another session: `Port 9222 is held by a process of session fox (task bg_51ab). Pick another port or a free one (0).` It never offers to stop another session's task.
   - foreign: `Port 9222 is held by pid 811 (python3 -m http.server), which jcode did not start.`
2. **Before a fixed debug port.** Phase 07 (W3) calls `ports::holder` when a bash command hand-launches a browser with `--remote-debugging-port=<n>` and `n != 0`, and adds the same line to its advisory.

### 4.7 Events, not notices (K44)

Process notifications have one pipeline (README K44). This phase emits typed events and builds no notifier, no notice queue and no client delivery.

1. The maintenance pass sends each event on phase 03's `subscribe()` broadcast (`supervisor/events.rs`, capacity 256):
   - `Hot { record_id, session_id, label, cpu_percent, window_secs, action }`: once per hot episode, with `action: Notified`, or `Terminated` after `terminate_record(HotProcess)`.
   - `RetentionExpired { record_id, origin_session_id, label }`: once per expired record, after the TTL step of `sweep_expired` has terminated it (with `supervision = false`, when the TTL passes, section 7).
   - `CapReached { session_id, processes, limit }`: once per session per process-cap breach found by `sample` (section 4.5).
2. The shapes are phase 10's `ProcessActivity` in `crates/jcode-background-types/src/process_control.rs` (phase 10 section 3.1). Sending never blocks the pass; a lagging receiver loses the oldest events (phase 03 section 4.4).
3. Phase 10's single notice module (L10-12) turns these events into `ServerEvent::Notification` with the scope `process_activity`, delivers them through `fanout_live_client_event` (K29) and the mobile push summary, keeps undelivered ones for a later attach, and owns the texts.

## 5. Tasks and sequencing

| Task | Milestone | Files touched (line budget) | Work | Acceptance check |
| --- | --- | --- | --- | --- |
| L09-01 | R1 | `supervisor/governance.rs` (430) | `CpuWindow`, `sample()`, idle rules of section 4.3, hot detection, episode tracking, `hot_action`. | `tests/governance.rs` with a fake host and the `test-support` clock: a busy-loop child in an idle session is flagged after exactly `hot_window`; one busy sample resets the window; an exited member does not produce a negative delta; `Server` records are never flagged. |
| L09-02 | R1 | `supervisor/mod.rs` (+15) | The maintenance pass runs `sample` every `scan_interval`; `ProcessActivity::Hot` on `subscribe()`; `terminate_record(HotProcess)` when configured; the summary fields `hot`, `cpu_percent` and `rss_bytes`; counters `hot_notified` and `hot_terminated`. | With `hot_action = "terminate"`, the busy-loop child and its group are gone within `hot_window + scan_interval + grace`, the record is `Reaped` with reason `HotProcess` and one `Hot { action: Terminated }` event is sent; with `notify`, they keep running, a `subscribe()` receiver gets exactly one `Hot { action: Notified }` event and `hot_notified` is 1. |
| L09-03 | R1 | `supervisor/governance.rs` (inside its budget), `tests/governance.rs` | Event emission of section 4.7 (K44): one non-blocking send helper on the `subscribe()` broadcast, used by `Hot` here and by `CapReached` (L09-05) and `RetentionExpired` (L09-06), with the phase 10 shapes. No notifier, queue or client delivery; client delivery and its tests belong to phase 10 L10-12. | Tests with a `subscribe()` receiver and the `test-support` clock: one `Hot` per hot episode, none for a busy session, and its JSON decodes as phase 10's `ProcessActivity::Hot`; with `supervision = false` the event carries `action: Notified` and nothing is terminated; a receiver that never reads does not delay the maintenance pass. |
| L09-04 | R1 | `tests/governance.rs` | Runs on macOS, Linux and Windows in CI (phase 00 jobs) and in the FreeBSD VM (D15). CPU comes from `ki_runtime` deltas and RSS from `ki_rssize`; no rctl or racct call exists in the crate. | The suite executes on all three OSes and in the FreeBSD 15.1 VM; on FreeBSD the busy-loop child is flagged after exactly `hot_window`, and a grep test asserts `jcode-process` contains no `rctl` or `racct` call. |
| L09-05 | R2 | `supervisor/governance.rs` (caps part), `supervisor/owners.rs` (+12) | `check_caps` in `register`, `CapExceeded` text of section 4.5, `refused` audit with reason `CapExceeded`, `cap_refused` counter, `CapReached` event after fork growth. | Tests: the 33rd `register` for one session fails with the exact text, starts nothing and writes one `refused` line with `CapExceeded`; a retained record frees one slot; a cap of 0 disables; a fake fork bomb past 512 emits one `CapReached` event and blocks the next `register` without killing anything. With `supervision = false`: `governance::caps_off_allow_spawn_with_would_refuse` (the 33rd `register` succeeds and starts the child, writes one `would_refuse` line naming `processes.max_tasks_per_session`, leaves `cap_refused` at 0 and returns no error; the same for the process cap with `processes.max_processes_per_session`, and after a `CapReached` breach). |
| L09-06 | R2 | `supervisor/retention.rs` (220) | TTL step of `sweep_expired`, `ProcessActivity::RetentionExpired`, `retention_expired` counter, `retain` extension honored. | Tests: a record retained with a 2 s TTL is terminated at the first maintenance pass after expiry, audited `reaped` with `RetentionExpired`, and stays listed as `Reaped` (phase 03 keeps it one hour); a `subscribe()` receiver gets exactly one `RetentionExpired` for it; an extension before expiry moves the deadline; a TTL request above `retained_max_ttl` is clamped; with `supervision = false` the expired record stays `Retained` and one `would_terminate` line is written. |
| L09-07 | R3 | `supervisor/ports/mod.rs` (280), `ports/macos.rs` (280) | Facade, `format_ports`, `ports::refresh`, `ports::holder`, refresh cadence; macOS backend: for each socket descriptor from `snapshot/fds.rs` (K38), `PROC_PIDFDSOCKETINFO` with `#[repr(C)]` `socket_fdinfo` and its nested structs, checking that `proc_pidfdinfo` returns exactly `size_of::<socket_fdinfo>()`. | `tests/ports.rs` on macOS: a child listening on `127.0.0.1:0` and `[::1]:0` reports both ports; a closed listener disappears at the next refresh; an EPERM process sets `partial`. |
| L09-08 | R3 | `ports/linux.rs` (300) | `/proc/<root>/net/tcp` and `tcp6`, state `0A`, inode matching against the `socket:[inode]` descriptors from `snapshot/fds.rs` (K38), one table read per namespace per pass. | Same test on Linux; a parser unit test on captured table lines checks IPv4 and IPv6 address and port decoding (this test settles the byte-order facts marked INFERRED). |
| L09-09 | R3 | `ports/windows.rs` (220); patch to the phase 01 manifest `crates/jcode-process/Cargo.toml`: `windows-sys` feature `Win32_NetworkManagement_IpHelper` | `GetExtendedTcpTable` with `TCP_TABLE_OWNER_PID_LISTENER` for `AF_INET` (2) and `AF_INET6` (23), retrying on `ERROR_INSUFFICIENT_BUFFER`. | Same test on Windows in CI. |
| L09-10 | R3 | `crates/jcode-app-core/src/tool/port_advisory.rs` (190), `port_advisory_tests.rs` (220), `crates/jcode-app-core/src/tool/mod.rs` (+1, after its G2 renewal); patches for the phase 04 integrator (residual result in B2, advisory call after a foreign-port bind failure) | Section 4.6. | Tests: Node, Python, Go and Chrome `EADDRINUSE` messages yield the right port; the three holder cases produce the texts of 4.6.2; a vite "Port 5173 is in use, trying another one" line yields no advisory, because vite recovers by itself. The `tool/mod.rs` extraction decision has the new `sha256` and `max_lines` in the same change, and `python3 -m scripts.architecture.check --changed-from <base>` passes for it. |
| L09-11 | R1, R3 | `tests/governance_cost_probe.rs` (200) | Measures section 4.4 operations with 512 sleeping children; prints a JSON report. Marked `#[ignore]`; phase 13 runs it. | The probe runs on the three CI OSes and in the FreeBSD VM with `--ignored` and emits one JSON line per operation. |
| L09-12 | R1 to R3 | `docs/PROCESS_SUPERVISION.md` section "Resource governance" (phase 10 integrates the file); ownership records and headers through the phase 00 integrator | Reference for hot detection, caps, TTL and ports. | `python3 -m scripts.architecture.check --changed-from <base>` passes for the touched scope. |
| L09-13 | R3 | `supervisor/ports/freebsd.rs` (200), `tests/ports.rs`, `.github/workflows/freebsd-process.yml` (phase 00 file, no edit) | FreeBSD backend: from the `kinfo_file` records of `snapshot/fds.rs`, keep `KF_TYPE_SOCKET` records with domain `AF_INET` or `AF_INET6`, type `SOCK_STREAM`, protocol `IPPROTO_TCP`, a non-empty `kf_sa_local` and an empty `kf_sa_peer`; decode address and port. Check `kf_structsize` of each record against `size_of::<kinfo_file>()` from `freebsd_abi.rs`. A record with a different size, or an EPERM or empty descriptor read, sets `partial`. | `tests/ports.rs` in the FreeBSD 15.1 VM: a child listening on `127.0.0.1:0` and `[::1]:0` reports both ports; a connected client socket is not reported; a closed listener disappears at the next refresh; a setuid-tainted or other-uid child sets `partial`; a forced size mismatch disables the backend with one logged error. |

Order: L09-01, L09-02 and L09-07 to L09-09 and L09-13 start when O3 and X2 are done (L09-13 also after phase 01 L01-27, the FreeBSD descriptor walk); L09-05 and L09-06 start when O5 is also done; L09-03 and L09-10 follow their milestones' supervisor work, and L09-10 also waits for the G2 renewal of `tool/mod.rs`; L09-11 and L09-12 close each milestone.

## 6. Parallel lanes, dependencies and locks

- Three lanes: CPU (L09-01 to L09-04), caps and retention (L09-05, L09-06), ports (L09-07 to L09-10). The port backends can be written in parallel by four people, since each OS has its own file.
- This phase owns no shared file. `supervisor/mod.rs` and `owners.rs` belong to phase 03; both phases are written by the same owner, and L09-02 and L09-05 are small additions after O3. Patches to `bash.rs` go to phase 04, and to the `jcode-process` manifest to phase 01. The one line in `tool/mod.rs` follows the phase 00 G2 decision for that file (section 10).
- B2 (phase 04) and W3 (phase 07) wait for R3. U2 (phase 10) waits for R1, R2 and R3.

## 7. Configuration, migration, rollback and data scope

- Keys used, all defined in O5: `hot_cpu_percent`, `hot_window`, `hot_action`, `max_tasks_per_session`, `max_processes_per_session`, `retained_default_ttl`, `retained_max_ttl`, `scan_interval`. This phase adds no key. The port refresh cadence is fixed at four maintenance passes.
- All keys are live (phase 03 section 7.2). Lowering a cap below the current count refuses new spawns only; it never kills.
- `supervision = false` (D14) makes hot termination and TTL termination write a `would_terminate` audit line and leave the record as it is (phase 03 section 7.2), and turns caps into allow-and-record: a `register` over `max_tasks_per_session` or `max_processes_per_session`, or after a `CapReached` breach, is allowed, starts normally and writes one `would_refuse` audit line with reason `CapExceeded` and the name of the cap, like the K46 refusal of CR-12 (K48, K51); `cap_refused` is not incremented and the tool result carries no cap error. Sampling, port attribution and events continue: `Hot` carries `action: Notified`, and `RetentionExpired` is sent once when the TTL passes. Phase 10's notice text then ends with "Supervision is off, so nothing was stopped." (L10-12).
- Data: sample windows live in memory only. Ports are stored in the record. No command output is read except by `port_advisory`, which reads the tool output the agent already receives.

## 8. Failures, races, cancellation and security

1. **PID reuse during sampling.** Samples are keyed by `ProcessIdentity`; a reused PID is a different key and contributes nothing.
2. **A process exits between listing and query.** ESRCH or ENOENT skips that process for this pass.
3. **Permission errors.** EPERM marks the scan partial; it is never fatal and never retried in a loop within one pass.
4. **Terminate on hot during a reload.** Phase 03's `prepare_handoff`, which phase 05 calls before exec, stops the maintenance task first, so no hot termination or TTL sweep can race a reload. The window history is in memory and starts again in the new image.
5. **Event flood.** One event per record per hot episode, one per session per cap breach, one per expiry; the broadcast is bounded at 256.
6. **Delivery.** This phase sends nothing to clients. Phase 10's notice module delivers through `fanout_live_client_event` only, so a notification is never reported delivered to a session with no live client (K29, K44).
7. **Foreign process details.** `ports::holder` shows a foreign process's pid and redacted command only to the session that hit the conflict. It never signals foreign processes.
8. **FFI layout.** The macOS structs are checked against the byte count returned by the kernel, and the FreeBSD `kinfo_file` against each record's `kf_structsize`. A mismatch disables port attribution on that host with one logged error, instead of reading garbage.

## 9. Surface contracts and acceptance

| Surface | Contract | Proof |
| --- | --- | --- |
| Agent (bash, `bg`) | Cap error text of section 4.5; residual result of 4.6.1; conflict advisory of 4.6.2 | L09-05, L09-10 |
| TUI, SDK, harness | `ProcessActivity` events on `subscribe()`; phase 10 alone turns them into `ServerEvent::Notification` with scope `process_activity`, sent only to live clients (K44) | L09-03, L09-05, L09-06; phase 10 L10-12 |
| `/processes`, `jcode processes`, `bg status` | `OwnedProcessSummary.ports`, `ports_partial`, `cpu_percent`, `rss_bytes`, `hot` | phase 10 tests on R1 and R3 output |
| Watchers and telemetry | `ProcessActivity::Hot`, `RetentionExpired` and `CapReached` on `subscribe()`; counters `hot_notified`, `hot_terminated`, `cap_refused`, `retention_expired` | L09-02, L09-05, L09-06 |
| macOS, Linux, Windows | Governance and port suites execute on all three | L09-04, L09-07 to L09-09 |
| FreeBSD | Governance suite and port suite run in the 15.1 VM; the cost probe runs there too under phase 13 | L09-04, L09-11, L09-13 |

## 10. Header policy and extraction ledger

Every new file carries the version-1 header rendered by `scripts/architecture/render_headers.py`. Ownership records go into `architecture/process-supervision-ownership.json` under owner `phase09-process-governance`.

| Existing file | Lines | Decision | Owner |
| --- | ---: | --- | --- |
| `crates/jcode-app-core/src/tool/bash.rs` | 1486 | Integrator phase 04; L09-10 delivers the advisory call and residual-result patch against its extraction plan. | phase 04 |
| `crates/jcode-process/src/supervisor/mod.rs`, `owners.rs` | new (phase 03) | Under 500 lines after L09-02 and L09-05 (budgets 460 and 470 include them). | phase 03 |
| `crates/jcode-app-core/src/tool/mod.rs` | 1771 | Existing `bounded-exception` in `architecture/extraction-decisions.json` (max 1768, expires 2026-12-08, already exceeded). The phase 00 G2 ledger (phase 00 section 10.1) assigns its renewal to phase 06, whose L06-03 is the first touching change. L09-10 adds one `mod port_advisory;` line only after that renewal, and in the same change refreshes `sha256` and sets `max_lines` to the new count (phase 00 decision 6). | record owner `phase00-crate-jcode-app-core`; decision renewed by phase 06 under phase 00 G2 |

## 11. Handoffs and completion gates

- R1 is complete when L09-01 to L09-04 pass on all three OSes and in the FreeBSD 15.1 VM. Phase 10 (U2) shows CPU and hot state.
- R2 is complete when L09-05 and L09-06 pass. Phase 10 (U2) shows TTLs; phase 04 surfaces the cap error unchanged.
- R3 is complete when L09-07 to L09-10 pass on all three OSes and L09-13 passes in the FreeBSD VM. Phase 07 (W3) uses `ports::holder`; phase 04 (B2) uses the residual port lines.
- Phase 13 runs L09-11, confirms or changes the D12 defaults and the budgets of section 4.4, and traces F32 to L09-02, L09-05, L09-07 to L09-09 and L09-13, and records the FreeBSD port-attribution limit and the rctl decision (F-5, F-7) in its register.
- To phase 10: `ProcessActivity::Hot`, `RetentionExpired` and `CapReached` events (K44), the summary fields of section 2, and the four governance counters. Phase 10 renders, targets and delivers them; this phase has no notifier.
