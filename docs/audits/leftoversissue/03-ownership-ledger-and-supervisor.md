# Phase 03: Ownership ledger and supervisor

Execution mode: parallel.

Depends on: X1 (O1, then O2 and O5), X2 and T1 (O3), T5 (O4). See [milestone-graph.json](milestone-graph.json).

Produces:
- O1: wire DTOs in `crates/jcode-background-types/src/process.rs` and the compiled `ProcessRecord` schema v1 with fixtures.
- O2: the ledger store (per-record locks, instance lease, owner tombstones) and the audit log under `$JCODE_HOME/processes/`.
- O3: the `ProcessSupervisor` service with the full API of [README section 9.2](README.md#92-supervisor-api-replaces-the-list-in-section-33), the `SpawnRegistrar` implementation, the offline ledger (`Ledger::open_offline`), terminal-record retention, and the removal of the dead `session_active_pids.rs`.
- O4: the reconciliation algorithm of README K17 and D13, the reload handoff (`prepare_handoff`, `consume_handoff`), PID-reuse safety and correct behavior under several daemons sharing one `JCODE_HOME`.
- O5: `[processes]` config types, env overrides, the default template and the mapping to `SupervisorPolicy`.

This phase integrates `crates/jcode-base/src/config.rs` and `crates/jcode-base/src/config/` ([README section 6](README.md#6-shared-files-and-integration-owners)).

## 1. Goal, findings covered and limits

Goal: one durable, concurrency-safe record of every process jcode owns, one in-process service that is the only code allowed to change that record or signal what it describes, and one reconciliation algorithm that settles every record left behind by a reload, a stop or a crash.

| Finding | Contract that closes it | Milestone |
| --- | --- | --- |
| F17 `active_pids` is one owner PID per session and `session_active_pids.rs` is dead | The ledger (O2) is the process record. `active_pids` keeps its presence role unchanged; the supervisor reads it only through `SupervisorHost::live_here` (section 4.5). `session_active_pids.rs` is deleted (L03-08). | O3 |
| F37 stored PIDs are signalled without an identity check | Every signal derived from stored state goes through an identity match first (`ProcessIdentity` from X1). A mismatch closes the record `Lost` and sends nothing. The legacy status-file path at `crates/jcode-base/src/background.rs:1575` is converted (L03-14). | O4 |
| F39 several daemons serve one `JCODE_HOME` | Every record names its `daemon_instance` (`identity` plus `instance_token`, README K08). Only the holding instance acts on a record. The instance lease decides whether a holder is alive. Every record mutation happens under that record's lock with a read-check-write step. | O4 |

Contributions to findings owned elsewhere: the API used by phase 04 (F01, F03, F05 to F09), phase 05 (F02, F04, F13 to F16, F19, F38, and F43 through `prepare_handoff`) and phase 06 (F20 to F27), and the legacy discovery that phase 12 (F33) proves on upgraded installs.

Limits, stated once:
- macOS has no pidfd. Between the identity check and `kill` there is a window of microseconds in which a PID could be reused. Linux closes it with a pidfd and Windows with a process handle (X2). Phase 13 reports the macOS window as a residual risk.
- FreeBSD has the same window (D15, limit F-4). Identity is `(pid, ki_start)` and `kill(2)` has a check-then-kill gap. A record with a reaper subtree is terminated through `PROC_REAP_KILL`, which matches by membership and has no such gap. `ki_start` shifts when the clock steps, so the match rule of section 5.3 also accepts equal `ki_start - kern.boottime`. Phase 13 reports the rest as a residual risk.
- A record holds at most 1024 member identities. Beyond that, termination relies on containment (group, job or cgroup) and the marker scan from phase 02, and the record says `members_truncated: true`.
- An exec'd successor has the same PID and start time as its predecessor (K08), so process identity alone cannot tell them apart. The instance token and its lease decide. A record marked for handoff stays out of other daemons' reach for at most `HANDOFF_WINDOW` (60 s, a constant) after `prepared_at`. A successor that has not consumed it by then is treated as dead.

## 2. Evidence and entry conditions

All paths are repository-relative at baseline `314c250d67`, re-read by the writer.

| Claim | Evidence | Mark |
| --- | --- | --- |
| `active_pids` stores one PID per session, written with plain `fs::write`; in server mode it is the daemon PID | `crates/jcode-storage/src/active_pids.rs:1-7`, `:20`, `:60`, `:68` | VERIFIED |
| `active_pids` has many readers that rely on that meaning: crash scan, prewarm, presence UIs, menubar, voice, cloud ops | `crates/jcode-base/src/session/crash.rs:319`, `crates/jcode-base/src/session.rs:9-13`, `crates/jcode-app-core/src/restart_snapshot.rs:140`, `src/cli/commands/menubar.rs:40` | VERIFIED (cited lines), INFERRED (voice and cloud ops, from the sub-agent list) |
| `remove_session_entry` unregisters the marker, so a marker naming this daemon means the session is live here | `crates/jcode-app-core/src/server.rs:191-202` | VERIFIED |
| `session_active_pids.rs` is not compiled: no `mod` in `crates/jcode-app-core/src/lib.rs` (session modules at `:92-98`), no Rust reference anywhere; listed only in `scripts/swallowed_error_budget.json:489` and `architecture/inventory-ledger.json:578` | grep of `crates/`, `src/`, `scripts/`, `architecture/`, `tests/` | VERIFIED |
| The only per-image instance token is `process_instance_token()`, a `OnceLock` UUID, so an exec gets a fresh token while the PID stays | `crates/jcode-base/src/background/model.rs:104-112`; consumed at `crates/jcode-base/src/background.rs:361-376` | VERIFIED |
| `ServerIdentity.id` is regenerated on every start and no token crosses exec; `prepare_server_exec` only unlinks the socket pair, removes `JCODE_READY_FD` and nulls stdio (the exec also carries `JCODE_RELOAD_AUTH_STATUS`, which is not an identity) | `crates/jcode-app-core/src/server/reload.rs:15-29`, `:255-272`; `crates/jcode-core/src/id.rs:222`; `Server::new_with_name` at `crates/jcode-app-core/src/server.rs:636`, `:651-654` | VERIFIED |
| On Windows a reload spawns a replacement process and exits, so the PID changes | `crates/jcode-base/src/platform.rs:485-516` | VERIFIED |
| Two daemons on different sockets share one `JCODE_HOME`; the daemon lock is per socket | `crates/jcode-app-core/src/server/socket.rs:228-245`; incident in research 02 open question 9 | VERIFIED (lock), INFERRED (incident cause) |
| Status files are written with temp-plus-rename but no fsync and live in the OS temp dir | `crates/jcode-base/src/background.rs:69-90`, `crates/jcode-base/src/background/model.rs:21-24` | VERIFIED |
| `jcode-storage` provides `jcode_dir`, `ensure_dir` (0700), durable atomic JSON writes with `.bak` and parent-dir fsync, backup-recovering reads and single-write JSONL append | `crates/jcode-storage/src/lib.rs:163`, `:466`, `:518-529`, `:562-645`, `:665-715`, `:724-737` | VERIFIED |
| On Windows the atomic write moves the primary to `.bak` before renaming the temp file into place, so for a moment the primary is missing while the backup and the temp file exist | `crates/jcode-storage/src/lib.rs:613-623` | VERIFIED |
| jcode already locks shared files with std `File::lock`/`try_lock` on a sibling lock file that is never deleted, and proves a lease owner dead by acquiring its lease | `crates/jcode-telemetry-core/src/concurrency.rs:151-176`, `:177-205`; `crates/jcode-build-support/src/store_lock.rs:61`; `crates/jcode-base/src/usage/disk_cache.rs:95-99` | VERIFIED |
| `jcode_core::id::new_id(prefix)` returns `<prefix>_<ms>_<random u64>` without `uuid` | `crates/jcode-core/src/id.rs:6-10` | VERIFIED |
| The reload-detach wrapper has a fixed argv that identifies legacy wrappers | `crates/jcode-app-core/src/tool/bash.rs:748-760` | VERIFIED |
| A detached status file is cancelled by signalling its stored PID with no identity check | `crates/jcode-base/src/background.rs:1560-1576`, `:1596-1616` | VERIFIED |
| The crash scan labels a session `Closed`, not `Crashed`, when its owner PID died while idle, so the on-disk label cannot tell a real session end from a daemon crash | `crates/jcode-base/src/session/crash.rs:349-368` | VERIFIED |
| A turn in progress is known only in memory through `has_active_turn` | `crates/jcode-app-core/src/turn_cancel_registry.rs:178-183` | VERIFIED |
| A command-line-safe redactor exists in `jcode-base` | `crates/jcode-base/src/message.rs:82-130` (`redact_preview_secrets`) | VERIFIED |
| `jcode-logging` depends only on `jcode-core` and `jcode-storage` | `crates/jcode-logging/Cargo.toml` | VERIFIED |
| Config: root struct, accessor, reload generation, env overrides, template and its parse test | `crates/jcode-base/src/config.rs:686-791`, `:413`, `:627`; `crates/jcode-base/src/config/env_overrides.rs:9`, `:828-844`, `:982-988`; `crates/jcode-base/src/config/default_file.rs:21`, `:907-919`, `:1054` | VERIFIED |
| Config durations are integers with a unit suffix today; `jcode-config-types` depends only on `serde` and `serde_json` | `crates/jcode-config-types/src/session.rs:10`, `crates/jcode-config-types/Cargo.toml` | VERIFIED |
| `JCODE_SCRATCH_RETENTION_DAYS` already exists (default 7, `0` disables) | `crates/jcode-base/src/scratch_maintenance.rs:17-41` | VERIFIED |
| FreeBSD (D15) has no `target_os = "freebsd"` process code. The owner-only permission call (`jcode_core::fs::set_directory_permissions_owner_only`, behind `ensure_private_runtime_dir`) sits under `cfg(unix)`, which FreeBSD satisfies, so the ledger's 0600 and 0700 code compiles and runs there unchanged | `crates/jcode-storage/src/lib.rs:157-160`; research 06 section A.2 | VERIFIED (cfg), INFERRED (runtime; L03-27 proves it in the FreeBSD VM) |
| `is_process_running` is `kill(pid, 0)` plus an ESRCH check. The zombie test is `cfg(target_os = "linux")` only, so on FreeBSD a zombie counts as running and no start time guards PID reuse | `crates/jcode-base/src/platform.rs:251-267` (zombie branch at `:255`) | VERIFIED |
| The exec reload calls `crate::platform::replace_process(&mut cmd)` with no OS branch, so FreeBSD takes the same path. The FreeBSD kernel keeps reaper status across `exec` (same process; `exec` does not touch `P_TREE_REAPER`), so a reaper the daemon acquired survives the reload | `crates/jcode-app-core/src/server/reload.rs:271-272`; research 06 section B.1 (`kern_exec.c`, `kern_procctl.c`) | VERIFIED (call), VERIFIED in FreeBSD source (kernel rule); L03-28 proves it |
| The legacy reload wrapper is built under `cfg(unix)` with fixed argv `bash -lc <script>`, so legacy discovery by argv applies on FreeBSD once argv is read through `KERN_PROC_ARGS` (`PGET_CANSEE` only, research 06 section B.4) | `crates/jcode-app-core/src/tool/bash.rs:748-760` | VERIFIED |

Entry conditions from other phases:
- X1 provides `ProcessIdentity { pid, start_time }` with `Serialize`, `Deserialize`, `Eq`, `Hash` and `identify(pid)`/`matches()`, plus the boot id on Linux, and the `SpawnRegistrar` trait with `Reservation` and `SpawnedRoot` (phase 01 section 4.2).
- X2 provides identity-checked `signal` and `terminate(TerminationPlan) -> TerminationReport`, pidfd use on Linux and handle use on Windows, `ChildControl::set_drop_action` (K03), and on Windows `Job::open_named`, `Job::from_duplicated` and `set_kill_on_close` (K04).
- T1 provides `LineageEvent` so the supervisor can update `members`. T5 provides the periodic scan and marker matching used by O4.

## 3. Decisions taken in this phase

1. **Storage form.** One JSON file per record under `$JCODE_HOME/processes/records/`, not a SQLite table. A directory scan matches the crash-scan model, needs no schema migration runner and survives SQLite lock contention (research 02 Q6 option a).
2. **Concurrency.** Every record has its own lock (README K14, K17), taken with std `File::lock` for one read-check-write of that record. Records are deleted after `CLOSED_RECORD_KEEP` (K09), and a lock file must outlive every contender, so the locks are striped: a record's lock is `processes/locks/<nn>.lock`, where `nn` is the FNV-1a hash of the record id modulo 256. The 256 lock files are created once and never deleted, following `crates/jcode-base/src/usage/disk_cache.rs:95-96`. Two records contend only when they share a stripe.
3. **Holder liveness.** Each process image holds `processes/instances/<token>.lease` with an exclusive lock for its lifetime, taken before its first `register`. An instance is live while its lease is held. This is the telemetry lease rule (`crates/jcode-telemetry-core/src/concurrency.rs:177-205`). A record whose instance is not live but which carries a handoff mark younger than `HANDOFF_WINDOW` counts as held by a live instance (section 5.2, row 0).
4. **Instance token.** `process_instance_token()` moves into `jcode-process` as `DaemonInstance::current()`. The token comes from `jcode_core::id::new_id("inst")`, because K01 gives `jcode-process` no `uuid` dependency. `crates/jcode-base/src/background/model.rs:108` delegates to it, so status files and ledger records agree on one token per image.
5. **Successor handoff (K16).** A successor recognises the records of its predecessor only through `consume_handoff(handoff)`, where the handoff comes from the predecessor's `prepare_handoff()` and travels in `JCODE_PROCESS_HANDOFF=<json>` (phase 05 L05-10). No other variable carries a predecessor.
6. **F17.** `active_pids` stays as it is. It has many readers whose meaning is "which process owns this session", and none of them needs process trees. The ledger never stores data in it. The supervisor asks the host one question that the host answers from it: is this session live in this process (`live_here`). Reconciliation never asks it (section 5.2). `session_active_pids.rs` is deleted.
7. **Redaction.** `jcode-process` cannot depend on `jcode-base`, so the host injects the redactor (`redact_preview_secrets`). When no host is installed, the fallback keeps only the program's basename and the text `[command redacted]`. Redaction therefore fails closed.
8. **Session state without a cycle.** `jcode-process` defines a `SupervisorHost` trait. `jcode-base` implements the durable half (policy mapping, redaction). `jcode-app-core` implements the live half (`busy`, `live_here`) and installs the host. Reconciliation reads owner tombstones (K13), never the session's on-disk status label, because the crash scan labels an idle session `Closed` when its daemon dies (section 2).
9. **Durations in config.** The `[processes]` keys keep the README string form (`"24h"`). One parser, `parse_config_duration`, lives in `jcode-config-types`, so `bg retain <task> [ttl]` (phase 10) and config share it. A bare TOML integer is read as seconds.
10. **Crate dependencies (K01).** `jcode-process` depends on `jcode-core`, `jcode-storage`, `jcode-logging`, `jcode-background-types`, `serde`, `serde_json`, `libc` (Unix) and `windows-sys` (Windows), with an optional `tokio` feature, and nothing else. This phase uses `serde` and `serde_json` for records, `jcode-storage` for atomic writes, `jcode-logging` for warnings, `jcode-background-types` for the DTOs and `tokio::sync::broadcast` (feature `tokio`) for `subscribe`. The phase 01 manifest holds the dependency list.

## 4. Proposed modules and owners

### 4.1 File tree and line budgets

```
crates/jcode-background-types/src/process.rs          230  O1  wire DTOs
crates/jcode-background-types/src/process_tests.rs    220  O1
crates/jcode-process/src/ledger/mod.rs                 90  O2  Ledger facade, layout constants, CLOSED_RECORD_KEEP, HANDOFF_WINDOW
crates/jcode-process/src/ledger/record.rs             360  O1  ProcessRecord v1, DaemonInstance, DaemonInstanceRef, HandoffMark, CommandSummary
crates/jcode-process/src/ledger/store.rs              440  O2  striped locks, lease, CRUD, backup read, quarantine
crates/jcode-process/src/ledger/tombstones.rs         110  O3  owner tombstones (K13)
crates/jcode-process/src/ledger/audit.rs              260  O2  append, daily cap, retention prune, history(record_id)
crates/jcode-process/src/ledger/offline.rs            240  O3  Ledger::open_offline, OfflineLedger (K14)
crates/jcode-process/src/supervisor/mod.rs            460  O3  ProcessSupervisor, SupervisorHost, DefaultHost, SupervisorPolicy, terminate, sweep
crates/jcode-process/src/supervisor/owners.rs         470  O3  owner index, register, transfer, retain, release, adopt_residual, live_members, adopt_orphans
crates/jcode-process/src/supervisor/registrar.rs      200  O3  SpawnRegistrar impl, live ChildControl map (K03)
crates/jcode-process/src/supervisor/events.rs         160  O3  subscribe, ProcessCounters
crates/jcode-process/src/supervisor/handoff.rs        300  O4  prepare_handoff, consume_handoff (K16, K18, K04)
crates/jcode-process/src/supervisor/reconcile.rs      460  O4  decision table, holder classification
crates/jcode-process/src/supervisor/legacy.rs         320  O4  D13 discovery, legacy status-file identity
crates/jcode-process/tests/fixtures/ledger/v1/*.json   n/a O1  golden records
crates/jcode-process/tests/ledger_store.rs            450  O2
crates/jcode-process/tests/supervisor_owners.rs       480  O3
crates/jcode-process/tests/supervisor_lifecycle.rs    480  O3  registrar, live_members, release, adopt_orphans, shutdown, events, sweep
crates/jcode-process/tests/offline_ledger.rs          300  O3
crates/jcode-process/tests/reconcile_table.rs         480  O4
crates/jcode-process/tests/handoff.rs                 420  O4
crates/jcode-process/tests/multi_daemon.rs            450  O4  cross-process lease and claim tests
crates/jcode-process/tests/support/mod.rs             250  O2  fake children, fake host, isolated JCODE_HOME
crates/jcode-config-types/src/process.rs              290  O5  ProcessSupervisionConfig, enums, parse_config_duration
crates/jcode-config-types/src/process_tests.rs        230  O5
crates/jcode-base/src/process_supervision/mod.rs      140  O4  re-exports, redact_command, install helpers
crates/jcode-base/src/process_supervision/policy.rs   270  O5  config to SupervisorPolicy, validation, cached current_policy
crates/jcode-base/src/process_supervision/tests.rs    400  O4, O5
crates/jcode-base/src/config/process_env_overrides.rs 160  O5  JCODE_PROCESSES_* parsing
crates/jcode-base/src/config/process_config_tests.rs  260  O5
crates/jcode-app-core/src/process_host.rs             150  O4  SupervisorHost impl and install
crates/jcode-app-core/src/process_host_tests.rs       200  O4
```

The README tree (section 3.2) lists `ledger/tombstones.rs`, `ledger/offline.rs`, `supervisor/registrar.rs`, `supervisor/events.rs`, `supervisor/handoff.rs` and `supervisor/legacy.rs` beside the original modules. Each is split out because its owner file would pass 500 lines otherwise, and each has its own inputs: tombstones and the offline ledger are storage concerns, the registrar is the phase 01 seam, events serve phase 10, the handoff serves phase 05, and legacy discovery reads argv, scratch paths and temp-dir status files.

### 4.2 Ledger layout

```
$JCODE_HOME/processes/                    0700 (ensure_dir)
├── locks/<nn>.lock                       256 lock stripes, never deleted, 0600
├── instances/<token>.lease               locked by its image for life; removed by a reconciler that acquired it, 0600
├── instances/<token>.json                DaemonInstance { token, pid, start_time, version, socket, started_at }, 0600
├── owners/<owner_key>.ended              owner tombstone (K13), 0600
├── records/<record_id>.json              ProcessRecord, 0600 (write_json_secret), .bak kept by jcode-storage
├── records/quarantine/<record_id>.<ms>.json   primary and backup that are both invalid JSON, 0600
├── transfers/<from_owner_key>.json      transfer intent { from, to, started_at } (phase 13 C4), 0600, deleted when the transfer completes
├── handoff/<instance_token>.json        Windows reload job handles (K40), 0600, named by the predecessor's token; written by phase 05 (L05-10), deleted by consume_handoff
├── audit/<yyyy-mm-dd>.jsonl              UTC day files, 0600
└── legacy-scan.json                      { scanned_at, found } informational, 0600
```

`record_id` is `jcode_core::id::new_id("proc")` (`crates/jcode-core/src/id.rs:6`). `owner_key` is the session id with every byte outside `[A-Za-z0-9_-]` percent-encoded. Tombstones exist only for `Session` owners: a `Server` scope outlives every daemon instance, and its records end through row 6 of section 5.2.

Terminal records (K09). `terminate_owner` and `terminate_record` move a record to `Reaped`, `Exited` or `Lost`, write its audit line, and keep it in `records/` for `CLOSED_RECORD_KEEP` (one hour, a constant), so the UI and `jcode processes show` can report the outcome. `sweep_expired` then deletes it. The audit log is the permanent history, and `Ledger::history(record_id)` reads it for `jcode processes show` once the record is gone.

### 4.3 Schema v1 and compatibility

`ProcessRecord` fields, in addition to the README list (section 3.3):
- `root: Option<ProcessIdentity>`: `None` only between `register` and `commit` of a spawning child (section 4.4).
- `members_truncated: bool`.
- `on_daemon_exec: OnDaemonExec { Preserve, Terminate }`, default `Preserve` (K08). A record whose control pipe is close-on-exec (pooled MCP stdio, LSP stdio, the chatgpt-web DevTools pipe) is `Terminate`, and the successor terminates it after the handoff.
- `daemon_instance: DaemonInstanceRef { identity: ProcessIdentity, instance_token: String }` (K08). An exec'd successor has the same `identity` and a new `instance_token`.
- `handoff: Option<HandoffMark { from_token, prepared_at, prior_drop_action }>`: set by `prepare_handoff`, cleared by `consume_handoff`.
- `resume_state: Option<ProcessState>`: the state restored when an `OrphanPending` record is claimed.
- `orphan_deadline: Option<UnixMillis>`.
- `closed_at: Option<UnixMillis>` and `outcome: Option<ReapOutcome>`, set when the record turns terminal.
- `terminating_reason: Option<ReapReason>`, persisted with `Terminating` before the first signal.
- Timestamps are `UnixMillis` (`i64` milliseconds), so the DTO crate needs no `chrono`.

Rules:
- `schema` is a major version. Adding an optional field keeps `schema: 1`; every new field carries `#[serde(default)]`. No struct uses `deny_unknown_fields`, so older readers ignore fields they do not know.
- Growable wire enums carry a `#[serde(other)] Unknown` unit variant (K10): `ProcessRole`, `ProcessState` and `ReapReason` here, and `ProcessActivity` in phase 10's `process_control.rs`. `ProcessRole::Other` stays a real role; `Unknown` is only what a newer role parses as.
- A record is **foreign** when its JSON is valid but `schema > 1`, its owner kind is unknown (`ProcessOwner` has no catch-all, so the typed parse fails), or its state parses as `ProcessState::Unknown`. A foreign record is listed by `all()` with `state: unknown` and is never signalled, rewritten or deleted. After a downgrade, the older binary leaves newer records alone, and the newer binary settles them when it returns.
- A record is moved to `records/quarantine/` and audited as `quarantined` only when its primary file exists and neither the primary nor its `.bak` is valid JSON. A missing primary with a present `.bak` or temporary file is read from the backup and never quarantined (section 5.2, before row 0). Nothing is signalled for a quarantined record.
- Golden fixtures under `crates/jcode-process/tests/fixtures/ledger/v1/` freeze the v1 wire form. Phase 11 freezes them as the contract.

### 4.4 Interface table

DTOs, in `jcode-background-types`, serde only:
- `ProcessOwner { Session { session_id }, Server { scope }, Retained { origin_session_id, label, expires_at } }`, tagged `kind`.
- `ProcessLifetime { Session, Retained { ttl_ms: Option<u64> }, Server }`.
- `ProcessRole { Shell, BackgroundTask, Residual, McpServer, ProviderCli, Browser, LanguageServer, Hook, Service, Other, Unknown }`.
- `ProcessState { Running, Residual, OrphanPending, Terminating, Exited, Reaped, Lost, Legacy, Unknown }`.
- `ReapReason { TurnCancel, UserCancel, SessionEnded, Timeout, RetentionExpired, OrphanGraceExpired, DaemonStop, DaemonExec, PoolIdle, Idle, Unresponsive, CapExceeded, HotProcess, LegacyReap, Unknown }` (K10).
- `ReapOutcome`, `OnDaemonExec`, `ListeningPort { port, address, pid }`.
- `OwnedProcessSummary` with the fields phase 10 reads (phase 10 section 3.2): `record_id`, `task_id`, `owner`, `lifetime` with `expires_at`, `role`, `state`, `label`, the redacted `command_summary`, `cwd`, `root_pid`, `member_count`, `member_pids` (every live member PID, at most 1024 like the record's member list; phase 14 C5), `members_preview` (at most 16 `{pid, name}`), `ports`, `ports_partial`, `cpu_percent`, `rss_bytes`, `hot`, `created_at`, `daemon_instance`, `held_here`, `outcome`.

`ProcessSupervisor` API. This is the complete list of README section 9.2; consumers outside `jcode-process` call nothing else.

| Item | Signature (Rust, abbreviated) | Notes |
| --- | --- | --- |
| `register` | `(&self, RegisterRequest) -> Result<Registration, SupervisorError>` | `RegisterRequest.root` is `RegisterRoot::Spawning` or `RegisterRoot::Running(ProcessIdentity)`. `Spawning` writes the record durably with `root: None` before the child runs; `commit` fills it. `Running` (K11) accepts a process that already runs, used for crashpad attribution and `inherited_children` claims (phase 06): the identity must pass `matches()` and the record is committed in the same write. A `Running` record's containment is `ContainmentRecord::observed` of the process's `ProcessInfo` (phase 01 section 4.2). Returns `record_id` and the owner marker `JCODE_PROCESS_OWNER=<record_id>`. A `Session` owner's tombstone is deleted after the record is written when the host reports the session `live_here`, because then the new record means a resumed or reused session id (K41, K46, section 5.1 rule 6). When the owner has a tombstone and is not `live_here`, the call comes from a turn that outlived its session (K46): `Spawning` is refused with `OwnerEnded` before anything is written, and `Running` is recorded and terminated at once with `SessionEnded`. With `supervision = false` the `OwnerEnded` refusal does not apply (K48 CR-12): the `Spawning` request is allowed, recorded, and one `would_refuse` audit line names the owner, because D14 restores pre-plan behavior, which never refused a spawn. Refused with `CapExceeded` (phase 09), `ShuttingDown` or `OwnerEnded`. |
| `adopt_residual` | `(&self, &RecordId, owner: ProcessOwner) -> Result<Option<OwnedProcessSummary>, SupervisorError>` | K12. Computes the survivors itself: `live_members(record_id)` minus the root. Returns `None` when nothing survives. Otherwise sets `members` to the survivors, `state = Residual`, `role = Residual` for a `Shell` record, and the given owner (`Session`, or `Retained` for `lifetime: "retained"`). Callers never pass survivors in. Emits `ProcessActivity::ResidualAdopted`. |
| `live_members` | `(&self, &RecordId) -> Vec<ProcessIdentity>` | Phase 04's survivor rule: every live, identity-matched, non-zombie process in the record's group (pgid) or session (sid, Unix), job (Windows), cgroup leaf (Linux), lineage descendants of the root (T1) or carrying the record's markers (T5), plus the root while it lives. Empty means everything has exited. |
| `terminate_owner` | `(&self, &ProcessOwner, ReapReason, budget: Duration) -> TerminationReport` | For a `Session` owner, writes the owner tombstone first (K13). Persists `Terminating` with the reason on each record before its first signal, terminates records in parallel under one deadline, then moves each record to `Reaped`, `Exited` or `Lost` and keeps it for `CLOSED_RECORD_KEEP` (K09). Emits `ProcessActivity::Reaped`. |
| `terminate_record` | `(&self, &RecordId, ReapReason, grace: Duration) -> TerminationReport` | Same rules for one record; writes no tombstone. |
| `transfer_owner` | `(&self, from: &ProcessOwner, to: &ProcessOwner) -> Result<usize, SupervisorError>` | Called once per transfer, by phase 05's continuity code only (K15). Phase 04's `BackgroundTaskManager::transfer_session` re-keys tasks and never calls it. Moves every open record of `from`; an `OrphanPending` one returns to its `resume_state`. Rename is the case of two `Session` owners. Crash-safe (phase 13 C4): it first writes the intent `transfers/<from_owner_key>.json` with `from` and `to`, then moves the records, then deletes the intent. `adopt_orphans(to)` and `transfer_owner` itself complete any intent left by a crash before acting, so after a restart and the new session's resume no two records of one transfer have different owners. |
| `retain` | `(&self, &RecordId, ttl: Option<Duration>) -> Result<OwnedProcessSummary, SupervisorError>` | Owner becomes `Retained`; TTL defaults to `retained_default_ttl` and is clamped to `retained_max_ttl`. A second call extends from now. A live child's `ChildControl` is switched to `Detach`, which on Windows clears `KILL_ON_JOB_CLOSE` (K04), so the processes survive a daemon crash as D7 requires. The daemon keeps the job handle until the job is empty; after a crash the job has no name, so reconciliation finds the processes by ledger identity and marker, not by job name. |
| `release` | `(&self, &RecordId) -> Result<OwnedProcessSummary, SupervisorError>` | Ends retention. The owner becomes `Session { origin_session_id }` and the drop action is restored. If that session has a tombstone, the record is terminated (`SessionEnded`). If the host reports it not `live_here`, the record enters `OrphanPending` for `orphan_grace`, so a resume still claims it. |
| `reconcile_startup` | `(&self, host: &dyn SupervisorHost) -> ReconcileReport` | Table 5.2, then the legacy pass (5.4). Under the `tokio` feature it then starts the maintenance task, which runs the table, `sample` and `sweep_expired` every `scan_interval`. |
| `adopt_orphans` | `(&self, &ProcessOwner) -> Result<usize, SupervisorError>` | Called by phase 05 when a session is published (`session_manager.rs:312`). Claims every `OrphanPending` record of that owner, whichever instance holds it, restores `resume_state` and clears `orphan_deadline`. It does not touch tombstones; only `register` and `sweep_expired` remove them (K41). |
| `owned` / `all` | `(&self, &ProcessOwner) -> Vec<OwnedProcessSummary>` / `(&self) -> Vec<OwnedProcessSummary>` | Include terminal records during `CLOSED_RECORD_KEEP`. `all()` reads every record in the ledger, including those of other daemons and foreign records, and sets `held_here`. |
| `sample` | `(&self) -> SampleReport` | Phase 09 (R1). |
| `sweep_expired` | `(&self) -> SweepReport` | This phase: deletes terminal records older than `CLOSED_RECORD_KEEP`, and deletes an owner tombstone older than `CLOSED_RECORD_KEEP` when no non-terminal record has that owner (K41). Phase 09 (R2) adds retained TTL expiry. |
| `flush` | `(&self) -> Result<(), SupervisorError>` | Writes every coalesced `members` and `ports` update durably. Bounded by 500 ms. |
| `begin_shutdown` | `(&self)` | Refuses every later `register` with `ShuttingDown` and stops the maintenance task. Idempotent. |
| `prepare_handoff` | `(&self) -> Result<ProcessHandoff, SupervisorError>` | K16, K18. Stops the maintenance task, switches every live `ChildControl` to `Detach`, writes a `HandoffMark` (with the prior drop action) on every `Running`, `Residual` and `OrphanPending` record held here, then `flush`. Returns `ProcessHandoff { from: DaemonInstanceRef, prepared_at, handoff_file: Option<PathBuf> }`. On Windows `handoff_file` is `processes/handoff/<from.instance_token>.json` (K40), which phase 05's `replace_process_with` closure writes; elsewhere it is `None`. Phase 05 serialises the handoff into `JCODE_PROCESS_HANDOFF`. |
| `consume_handoff` | `(&self, ProcessHandoff) -> Result<HandoffReport, SupervisorError>` | Row 2 of table 5.2. Called by the successor at the top of `Server::run`, before any spawn. Refused with `LiveInstance` when `from` is another image whose lease is still held. A handoff whose `from.instance_token` is this image's own token (a failed exec, the old runtime keeps serving) is accepted and restores the prior state (K40). Section 5.5 gives the steps. |
| `subscribe` | `(&self) -> tokio::sync::broadcast::Receiver<ProcessActivity>` | Feature `tokio`. Capacity 256; a lagging receiver loses the oldest events. This phase emits `ResidualAdopted`, `Reaped` and `LegacyDiscovered`; phase 09 emits `Hot`, `RetentionExpired` and `CapReached`. The type lives in `jcode-background-types` (K37) and phase 10 section 3.1 lists every variant (K44). |
| `counters` | `(&self) -> ProcessCounters` | Monotonic `u64` counters since start, with phase 10 L10-14's names. This phase increments `records_registered`, `residuals_adopted`, `terminated_session_end`, `terminated_daemon_stop`, `retained`, `legacy_discovered`, `legacy_reaped`, `identity_lost` and `escape_detected` (a member attributed by lineage or marker that is outside the record's group, session, job and cgroup). Phase 09 increments `hot_notified`, `hot_terminated`, `cap_refused` and `retention_expired`. |

Construction and extension points. They are not part of the consumer API:

| Item | Signature (Rust, abbreviated) | Notes |
| --- | --- | --- |
| `ProcessSupervisor::global()` | `-> &'static ProcessSupervisor` | Lazily created with `DefaultHost` and `SupervisorPolicy::default()`; takes the instance lease on first use. |
| `set_host` | `(&self, Arc<dyn SupervisorHost>)` | Called once per process by `jcode-app-core` (L03-13). |
| `impl SpawnRegistrar for ProcessSupervisor` | `type Intent = RegisterRequest`; `reserve`, `commit`, `abandon`, `dropped` (phase 01 section 4.2) | `reserve` is `register` with `RegisterRoot::Spawning`. `commit` writes root and containment before the child runs on (before resume on Windows) and keeps the child's `ChildControl` (K03). `abandon` deletes the reservation and audits `abandoned`. `dropped` removes the kept control and settles the record: `TerminateTree` closes it with the termination outcome, `AdoptResidual` calls `adopt_residual` with the record's owner, `Detach` leaves it open. |
| `ports::refresh` / `ports::holder` | phase 09 section 4.2 | Phase 09's port queries over the held records. |
| `tick` | `(&self, now: UnixMillis) -> TickReport` | Feature `test-support` only. One maintenance pass with an injected clock. |
| `Ledger::open_offline` | `(jcode_home: &Path) -> io::Result<OfflineLedger>` | K14, section 5.6. |
| `Ledger::history` | `(&self, &RecordId) -> Vec<AuditEntry>` | Audit lines of one record, newest day file first; the K09 fallback for `jcode processes show`. |
| `SupervisorHost` | `fn live_here(&self, session_id) -> bool; fn busy(&self, session_id) -> bool; fn redact_command(&self, raw: &str) -> String; fn policy(&self) -> SupervisorPolicy;` | Section 4.5. |
| `DefaultHost` | `live_here -> true`, `busy -> true`, basename-only redaction, `SupervisorPolicy::default()` | See below. |
| `SupervisorPolicy` | plain struct of `Duration`, `u32` and enums mirroring README section 3.4, plus `legacy_roots: LegacyRoots` (the type is defined in `supervisor/legacy.rs`; K48 CR-5) | `Default` equals the mapping of `ProcessSupervisionConfig::default()` (tested), with `LegacyRoots::default()`, which is empty: the legacy pass then finds nothing under scratch, the task directory, the bridge runtime directory or the chatgpt-web profile. |
| `jcode_base::process_supervision::current_policy` | `() -> SupervisorPolicy` | Cached by `config_reload_generation()` (`crates/jcode-base/src/config.rs:627`). It fills `legacy_roots` by calling the free function `jcode_base::process_supervision::legacy_roots()` (phase 12 L12-09, K48 CR-5), the only place that computes the roots. `jcode-process` cannot read phase 08's layout (K01), so the pass reads the roots from `host.policy()`. |
| `jcode_config_types::parse_config_duration` | `(&str) -> Option<Duration>` | Accepts `<integer><ms\|s\|m\|h\|d>`. |

`SupervisorError` variants: `CapExceeded { .. }` (phase 09), `ShuttingDown`, `OwnerEnded` (K46), `NotFound`, `Foreign`, `LiveInstance`, `Ledger(io::Error)`.

What `DefaultHost` changes, and what it does not. It answers `live_here = true` and `busy = true`. So with it, hot detection never fires (every session counts as busy), and `release` never moves a record to `OrphanPending` (every origin counts as live). It does not stop termination. Explicit `terminate_owner` and `terminate_record` calls act, `sweep_expired` acts, and reconciliation terminates through rows 2 (`on_daemon_exec: Terminate`), 4 (tombstone or `Terminating`), 5 (when the orphan deadline passes) and 6 (`Server` record of a dead instance). None of those rows asks the host.

### 4.5 The host interface (no cycle)

`jcode-process` depends on nothing that knows about sessions (decision 10), so it asks the host. The host is implemented in `crates/jcode-app-core/src/process_host.rs`:

- `live_here` is true when `active_pids/<session_id>` holds this process's PID. `remove_session_entry` removes that marker (section 2). Only `release` and `register` (K46) ask it.
- `busy` is `turn_cancel_registry::has_active_turn(session_id)`. Only phase 09's hot detection asks it.
- `redact_command` is `jcode_base::message::redact_preview_secrets`, then the structural bound from section 8.4.
- `policy` is `jcode_base::process_supervision::current_policy()`, which carries the `LegacyRoots` for the legacy pass (5.4).

Reconciliation asks the host nothing about sessions. It decides from records, leases, handoff marks and owner tombstones only (K13).

## 5. Concurrency, reconciliation and PID-reuse safety

### 5.1 Locking protocol

1. Startup: create `processes/` and the 256 lock stripes, take the instance lease, write `instances/<token>.json`, then allow `register`.
2. Every mutation: take the record's lock (blocking `File::lock`, from `spawn_blocking` when called on a runtime thread), read the current file, check `daemon_instance.instance_token` against this image's token (or a claim rule below), write, unlock. Hold time target: at most 5 ms plus one fsync (phase 13 measures).
3. Durable writes (`write_json_secret`, fsync) for `register`, `commit`, owner changes, handoff marks and every state transition. `members` and `ports` updates use the no-fsync path, coalesced to at most one write per record every 250 ms; `flush` forces them out.
4. Claims: a daemon may change `daemon_instance` only (a) for records of a dead instance under rows 3 to 6 of table 5.2, (b) for `OrphanPending` records in `adopt_orphans` and `transfer_owner`, whoever holds them, and (c) for records handed to it through `consume_handoff`. The offline ledger never claims.
5. Before acting on a record from its in-memory index, a daemon re-reads it under the lock. If another instance now holds it, the daemon drops it from its index and does nothing.
6. Tombstones (K13, K41). `terminate_owner` writes the tombstone durably before it marks the first record `Terminating`. `register` writes its record durably and then deletes the owner's tombstone if one exists and the host reports the session `live_here`, since a new record then means a resumed or reused session id. A tombstoned owner that is not `live_here` is a turn that outlived its session: `register` refuses a `Spawning` request with `OwnerEnded` and terminates a `Running` one at once (K46), and the tombstone stays. To close the race with a `register` that runs during termination, `terminate_owner` re-lists the owner's open records after its last termination and, when it finds one, terminates it and writes the tombstone again, within the same budget. `sweep_expired` deletes a tombstone once it is older than `CLOSED_RECORD_KEEP` and no non-terminal record has that owner. Nothing else deletes a tombstone.

### 5.2 Reconcile decision table (README K17)

Holder liveness:
- An instance is **live** while its lease is held.
- A record carrying a `HandoffMark` whose `prepared_at` is less than `HANDOFF_WINDOW` ago counts as held by a live instance: its successor has not consumed it yet. A record with a `HandoffMark` whose `daemon_instance.identity` is still alive is never claimed by another instance, whatever `HANDOFF_WINDOW` says (K48 CR-13).
- An instance is **dead** otherwise. The reconciler that acquires a dead instance's lease removes its lease and instance files after its last record is claimed.

Before the rows, under the record lock:
1. Read the record. If the primary file is missing and a `.bak` or temporary file is present (the Windows atomic-write window, `crates/jcode-storage/src/lib.rs:613-623`), read the backup and never quarantine. If the primary exists and neither it nor `.bak` is valid JSON, quarantine it (`quarantined`) and send nothing.
2. Leave foreign records untouched and list them (section 4.3).
3. Leave terminal records to `sweep_expired` and `Legacy` records to the legacy pass (5.4).
4. Skip records that this instance is terminating right now.
5. A record whose `root` is `None` (crash between `register` and `commit`) asks the T5 marker scan for processes carrying `JCODE_PROCESS_OWNER=<record_id>`. A match is committed as the root.

Then the first matching row wins:

| # | Condition | Action | Reason | Audit event |
| --- | --- | --- | --- | --- |
| 0 | Held by a live instance other than this one (`identity` and `instance_token` both match a running daemon) | Skip | none | none |
| 1 | Identity mismatch: neither the root nor any member matches its stored identity, including a root still `None` after the marker scan | Close `Lost`; send nothing | none | `lost` |
| 2 | Handed off to this instance by `consume_handoff` | Re-adopt unchanged. `on_daemon_exec: Terminate`: terminate. `Session` owner, whose session is not restored in this instance yet: `OrphanPending` until `adopt_orphans` claims it | `DaemonExec` | `adopted`, `reaped`, `orphan_pending` |
| 3 | `Retained` and not expired | Claim; re-adopt | none | `adopted` |
| 4 | An owner tombstone exists, or the state is `Terminating` | Claim; terminate. A `Terminating` record's audit line also carries its stored `terminating_reason` | `SessionEnded` | `signal`, `reaped` |
| 5 | `Session` owner under a dead instance, no tombstone | Claim; `resume_state = state`, `state = OrphanPending`, `orphan_deadline = now + orphan_grace`. `adopt_orphans` or `transfer_owner` within the window restores it (K15). When the deadline passes, the holder terminates it and emits one `ProcessActivity::Reaped` per session. The crash scan's `Closed` label does not count as an end | `OrphanGraceExpired` | `orphan_pending`, `reaped` |
| 6 | `Server` owner of a dead instance, not handed off | Claim; terminate | `DaemonStop` | `reaped` |

Row 2 is applied by `consume_handoff` (section 5.5), which phase 05 calls before `reconcile_startup` (L05-09, step a before step c). A `Retained` record that has expired matches no row; it is claimed under the same claim rule as row 3, and `sweep_expired` terminates it with `RetentionExpired` (phase 09). Records held by this instance and not handed off match only rows 1 and 4 and the row 5 deadline. Phase 05 section 7 implements this same order.

With `processes.supervision = false` (D14), every "terminate" action above, from every path (`terminate_owner`, `terminate_record` with an automatic reason, reconciliation rows, `sweep_expired`, the hot action, the legacy `reap` policy and daemon stop), becomes an audit entry `would_terminate` and the record stays as it is. `terminate_owner` still writes the owner tombstone, so that turning supervision back on applies row 4 within one scan (K48 CR-7). Leases, claims and records keep being written.

### 5.3 PID-reuse rules

- A record's root is signalled only after `ProcessIdentity::matches()` on the stored identity (X2), on Linux through a pidfd opened before the check.
- A process group is signalled by `pgid` only when the leader matches, or when at least one stored member matches and still reports that `pgid`. A PGID cannot be reused while its group has members, so this rule rules out a recycled group (research 04 Q5).
- On Windows the job is reopened by name only while some process still holds a handle to it (K04: a job name disappears when its last handle closes). For a detached or retained record after a daemon crash the name is gone, and this is the normal case: only identity-matched members, found through the ledger identities and the phase 02 marker scan, are terminated through handles.
- On FreeBSD `ProcessIdentity.start_time` is `ki_start` (fork uptime plus boot time). Two identities match when `ki_start` is equal, or when `ki_start - kern.boottime`, both read in the same `identify` call, is equal; the second form survives a clock step, which moves `ki_start` of live processes (research 06 section B.3b). A zombie (`ki_stat == SZOMB`) never matches as live. A record with a reaper subtree (phase 02, `lineage/freebsd_reaper.rs`) is signalled through `PROC_REAP_KILL` by subtree id, never by a stored pid, so a recycled pid cannot be hit. A `GETPIDS` entry that is not a direct child can name a reused pid, so a member taken from it is signalled only after `matches()`. A descendant that changed uid or gid answers EPERM; the record reports it `Unattributed` and nothing is sent to it.
- Legacy status files carry no start time. `legacy::status_identity(pid, started_at)` accepts a live process only when its start time lies within 10 s of the file's `started_at` and its argv equals a wrapper script of `LEGACY_WRAPPER_SCRIPTS` exactly (CR-3; a recycled PID running any other bash fails). Phase 13 confirms the 10 s tolerance (VERIFIED: `started_at` is captured immediately before the spawn, `crates/jcode-app-core/src/tool/bash.rs:1140`, `:1160`, although the status file itself is written only at timeout or reload promotion, `crates/jcode-base/src/background.rs:467-502`).

### 5.4 Legacy discovery (D13)

Runs at every daemon start, inside `reconcile_startup`, on the snapshot that reconciliation already takes (K48 CR-1), and again on `jcode processes reap --legacy` (phase 10). Once per binary version is wrong: after a downgrade and re-upgrade the version is the same, and the old binary may have leaked processes meanwhile. The pass dedupes by identity and never looks at processes that a ledger record already covers, so a second run creates nothing new. `legacy-scan.json` is informational only (last scan time and counts); no decision reads it. The roots come from `host.policy().legacy_roots` (`LegacyRoots`, computed once by `jcode_base::process_supervision::legacy_roots()`, phase 12 L12-09). Sources:
1. Reload wrappers: argv is exactly `bash`, `-lc` and a script byte-equal to an entry of `LEGACY_WRAPPER_SCRIPTS`, the wrapper script of every pinned baseline (CR-10; the baseline script is at `crates/jcode-app-core/src/tool/bash.rs:753`). The pass does not require PPID 1: on Linux a user-manager subreaper adopts orphans, so a leaked wrapper has that manager as its parent. It requires the parent rule of phase 12 section 7.4 instead: the process is not the root or a member of a live record (X2), and is not a jcode runtime process or a child of a live daemon of this home (X3).
2. Scratch users: argv or cwd under `<jcode_dir>/scratch/`, grouped by session id or group id.
3. Stale detached status files (`detached: true`, `status: running`, `pid: Some`) in the OS temp `jcode-bg-tasks` directory whose `status_identity` matches.
4. Browser bridge session daemons (K24): a live PID read from a `browser-session-<name>.pid` file in the runtime directory (`crates/jcode-base/src/browser_session.rs:21-25`) whose identity still matches and that no record covers. Phase 06's `sweep_stale_session_files()` removes the files of dead PIDs and leaves live ones to this pass.
5. Holders of the jcode-private chatgpt-web profile (K24): a process whose argv contains `--user-data-dir=` with the canonical `~/.jcode/chatgpt-web/profile` path (`crates/jcode-base/src/provider/chatgpt_web_instance.rs:63-67`) and that no record covers. Phase 06 also reaps these at launch while `profile.lock` is held, because that profile is never the user's.

On FreeBSD all five sources read argv through `KERN_PROC_ARGS` and cwd through `KERN_PROC_CWD` (phase 02 `snapshot/freebsd.rs`). Argv needs only visibility, so it works for every process of the jail. A process whose cwd cannot be read (other uid, setuid-tainted, trace-disabled; limit F-5) keeps `cwd: None` and can match source 2 only by argv; the pass flags the snapshot `Degraded` and never fails. Legacy processes predate `PROC_REAP_ACQUIRE`, so they are not reaper descendants, and the pass signals them by identity-checked `kill(2)` only.

Each group becomes one record with owner `Server { scope: "legacy" }` and state `Legacy`, with `evidence: strong` or `weak` and the matched items (CR-2). `status_identity` requires argv to equal a wrapper script exactly (CR-3). A bridge pid file matches only when argv is `<jcode_dir>/browser/browser session start <name>` (CR-4). Phase 12 section 7.4 exclusions X3 to X5 apply (CR-11). Policy `notify` emits one `ProcessActivity::LegacyDiscovered { records, processes }` on `subscribe()` only when the pass created at least one new record (CR-1), which phase 10 turns into the single notice (K44). `reap`, `jcode processes reap --legacy` and the `/processes` reap action terminate strong groups only, with reason `LegacyReap`; weak groups stay listed. `ignore` writes no records and audits the count only. This module owns all five sources. Phase 12 (M2) proves them on an install upgraded from a pre-plan release and owns the scratch hand-over from phase 08; it does not add sources.

### 5.5 Reload handoff (K16, K18, K04)

The predecessor's reload path (phase 05 L05-10) calls `prepare_handoff()`, then phase 04's `prepare_live_tasks_for_reload`, then `flush`, then execs. `prepare_handoff()`:
1. It stops the maintenance task, so no hot termination or sweep runs during the exec.
2. It switches every live `ChildControl` to `DropAction::Detach`, so aborting a foreground run never kills its tree (K18). On Windows `Detach` clears `KILL_ON_JOB_CLOSE` and the daemon keeps the job handle in the registry until the job is empty (K04).
3. It writes a `HandoffMark { from_token, prepared_at, prior_drop_action }` durably on every `Running`, `Residual` and `OrphanPending` record it holds, and returns the `ProcessHandoff`. A `Terminating` record gets no mark, so after the exec it is a record of a dead token and row 4 finishes its termination.

On Windows the reload spawns a replacement and exits (`crates/jcode-base/src/platform.rs:485-516`). Phase 05 calls `jcode_process::detached::replace_process_with` with a closure that runs `windows_job::duplicate_all_into(successor)` and writes the handle values to `processes/handoff/<instance_token>.json` (mode 0600), named by the predecessor's `instance_token` and referenced by `ProcessHandoff.handoff_file` (K40). Job handles are passed with `DuplicateHandle` and are never made inheritable, because inheritance would leak them into every child (K04).

The successor calls `consume_handoff(handoff)` before it spawns anything:
1. If `handoff.from.instance_token` is this image's own token, it takes the own-handoff path below. Otherwise it refuses the handoff with `LiveInstance` while the `from` lease is still held. The Windows predecessor exits right after writing the file, so phase 05 retries for up to 2 s.
2. Under each record's lock it claims every record whose `HandoffMark.from_token` equals `handoff.from.instance_token`. It rewrites `daemon_instance` to itself and clears the mark.
3. It applies row 2. `on_daemon_exec: Terminate` records are terminated with `DaemonExec`. `Session` records enter `OrphanPending` with a deadline of `now + orphan_grace`, because no session is restored yet; `adopt_orphans` restores them when phase 05 publishes the session. `Server` and `Retained` records are re-adopted unchanged; their owning service (phase 06) re-attaches or calls `terminate_record`.
4. On Windows it reads `handoff.handoff_file`, adopts each listed job with `Job::from_duplicated`, does not reopen unlisted jobs by name (K04: a job nobody holds has no name; those records are reconciled by identity and marker), and deletes the file (K40). It re-arms `KILL_ON_JOB_CLOSE` unless the record is `Retained` or its `prior_drop_action` was `Detach`.
5. It returns `HandoffReport { adopted, terminated, orphan_pending }`. Session-owned records, foreground runs included, are in `orphan_pending`, because no session is restored yet; `Server` and `Retained` records are in `adopted`. Phase 04's `readopt_persisted_tasks` reads both lists and posts the K18 notice ("`<command>` continued as task `<id>` after reload") once per converted foreground run.

Own-handoff path (K40). When an exec fails and the old runtime keeps serving (phase 05's packaged-upgrade failure path), it calls `consume_handoff` with its own handoff. Under each record's lock it clears every `HandoffMark` whose `from_token` is its own token, restores each kept `ChildControl` to the mark's `prior_drop_action` (re-arming `KILL_ON_JOB_CLOSE` on Windows where that action was not `Detach`), deletes the handoff file if one was written, and restarts the maintenance task. No record changes owner or state, and every one is reported in `adopted`.

On FreeBSD the reload is an in-place `exec` as on Linux and macOS, so `handoff_file` is `None`. The daemon's reaper status survives the `exec` (same process), so every descendant stays owned and `consume_handoff` has no reaper step. `prepare_handoff` never releases the reaper. The successor does not acquire it again; a second `PROC_REAP_ACQUIRE` returns EBUSY, which it treats as "already acquired". A failed exec leaves the old image and its reaper in place (own-handoff path).

Records that the successor never consumes stay held by the predecessor's dead token. After `HANDOFF_WINDOW` they fall through to rows 1 to 6, and phase 05's startup step (L05-09 d) deletes a handoff file older than `HANDOFF_WINDOW`.

### 5.6 Offline ledger (K14)

`Ledger::open_offline(jcode_home)` serves the CLI when no daemon answers: `jcode processes` (phase 10) and the `jcode server stop --force` fallback sweep (phase 05 L05-07). It takes no instance lease and claims nothing. It takes the same per-record locks as a daemon. Operations:
- `list() -> Vec<OwnedProcessSummary>`, with `held_here: false` and whether each record's instance is live.
- `instances() -> Vec<DaemonInstanceInfo { token, pid, start_time, socket, live }>`, so the stop sweep can match a socket.
- `history(&RecordId)`, the same audit read as `Ledger::history`.
- `terminate(&RecordId, ReapReason, TerminationPlan) -> Result<TerminationReport, SupervisorError>`. It refuses with `LiveInstance` when the record's instance is live, including a pending handoff mark. Otherwise it persists `Terminating`, terminates identity-checked, and closes the record.

It never touches a record of a live instance.

## 6. Tasks and sequencing

| Task | Milestone | Files touched (line budget) | Work | Acceptance check |
| --- | --- | --- | --- | --- |
| L03-01 | O1 | `crates/jcode-background-types/src/process.rs` (230), `process_tests.rs` (220), `src/lib.rs` (+3) | DTOs of section 4.4. `#[serde(other)] Unknown` on `ProcessRole`, `ProcessState` and `ReapReason` (K10). `ReapReason` has exactly the K10 variants. | `cargo test -p jcode-background-types process` passes: round-trip of every variant; an unknown role, state or reason parses as `Unknown`; `ProcessRole::Other` round-trips as `Other`; an unknown owner kind fails to parse. |
| L03-02 | O1 | `crates/jcode-process/src/ledger/record.rs` (360), `tests/fixtures/ledger/v1/` | `ProcessRecord` v1 with the section 4.3 fields, including `on_daemon_exec` and `daemon_instance { identity, instance_token }` (K08); `DaemonInstance` (moved token, from `new_id("inst")`); `HandoffMark`; `CommandSummary` (control characters removed, whitespace collapsed, 240 characters); `RecordId`. | `cargo test -p jcode-process ledger::record` passes. Golden fixtures parse and re-serialize byte-identically. A fixture without `on_daemon_exec` reads as `Preserve`. A record with `schema: 2`, an unknown owner kind or an unknown state returns `Foreign`. |
| L03-03 | O2 | `ledger/store.rs` (440), `tests/ledger_store.rs` (450), `tests/support/mod.rs` (250) | Layout of 4.2, 256 lock stripes, instance lease, CRUD with read-check-write, backup read, quarantine, coalesced writes. | Tests with an isolated `JCODE_HOME`: two `Store` handles in one process contend on one record's stripe and not on another stripe; a corrupt primary recovers from `.bak`; a missing primary with a present `.bak` is read from the backup and not quarantined; a primary and backup that are both invalid JSON land in quarantine; files are 0600 and the directory 0700 on Unix. Every file the store creates under `processes/` is 0600 on Unix and carries an owner-only ACL on Windows (C2). |
| L03-04 | O2 | `ledger/audit.rs` (260) | Append with `append_json_line_fast`; 8 MiB cap per day file with one `audit_capped` line; prune files older than 14 days and oldest-first above 64 MiB in total, at startup and on day rollover; `history(record_id)`. | Tests: the cap stops growth at 8 MiB plus one line; prune keeps 14 days and the total bound; concurrent appenders from two threads produce only whole lines; `history` returns a deleted record's lines across two day files, newest first. |
| L03-05 | O2 | `ledger/mod.rs` (90), `crates/jcode-base/src/background/model.rs` (+3, -4) | Facade and constants. `process_instance_token()` delegates to `DaemonInstance::current().token()`. | `cargo test -p jcode-base background` passes unchanged; a test asserts both calls return the same token. |
| L03-06 | O3 | `supervisor/mod.rs` (460), `ledger/tombstones.rs` (110) | Service, `SupervisorHost`, `DefaultHost`, `SupervisorPolicy`, `register` (both `RegisterRoot` forms), `terminate_owner` with the tombstone of K13, `terminate_record`, terminal-record keep of K09, `ProcessActivity::Reaped` events, maintenance task started by `reconcile_startup`. | `tests/supervisor_owners.rs`: `terminate_owner` on fake children (a `sleep` tree plus a TERM-ignoring child) ends all of them within `grace + 1 s`, writes the tombstone and then `Terminating` before the first signal, leaves the records `Reaped` with their outcome and writes `reaped` audit lines; a `register` injected between two terminations is terminated by the final re-list and the tombstone is present afterwards; with the fake host's `live_here` true, a later `register` for that owner succeeds and deletes the tombstone (K41); with `live_here` false, `register(Spawning)` returns `OwnerEnded`, writes no record and keeps the tombstone, and `register(Running)` of a live `sleep` records it and terminates it with `SessionEnded` (K46); with `supervision = false`, `terminate_owner(.., SessionEnded, ..)` writes the tombstone and `would_terminate` lines and signals nothing, `sweep_expired` of an expired `Retained` record and the `reap` legacy policy each write `would_terminate` and signal nothing, `terminate_record(.., UserCancel, ..)` terminates, and with `live_here` false and a tombstone, `register(Spawning)` succeeds, writes the record and one `would_refuse` line instead of returning `OwnerEnded` (K48 CR-7, CR-12, section 7.3). Setting `supervision = true` again and running one `tick` terminates the owner's records under row 4 (the re-enable case). With the record directory made read-only after `register`, `terminate_owner` still ends the tree within budget, and once the directory is writable again the final state and one `ledger_write_failed` audit line are written (C1). |
| L03-07 | O3 | `supervisor/owners.rs` (470) | Owner index, `transfer_owner` (including rename and the `OrphanPending` claim), `retain` with clamping and `Detach`, `adopt_residual` through `live_members` (K12), `owned`, `all`. | Tests: rename moves every open record; `/clear`-style transfer moves records to the new session; `retain(None)` sets 24 h and `retain(30d)` is clamped to 7 d; `all()` lists another store's records with `held_here: false`; `adopt_residual` on a shell whose leader exited with a `sleep` grandchild returns that grandchild only (root and a zombie member excluded), and returns `None` when nothing survives. A failpoint between two record moves of `transfer_owner`, then a restart and `adopt_orphans(to)`, leaves every record of the transfer with owner `to` and no intent file (C4). |
| L03-08 | O3 | delete `crates/jcode-app-core/src/session_active_pids.rs` (-47); `scripts/swallowed_error_budget.json` (-5); `architecture/inventory-ledger.json` row through the phase 00 integrator | F17 dead code removed. | `cargo build -p jcode-app-core` passes; `python3 scripts/check_swallowed_error_budget.py` passes after `--update`; `rg session_active_pids crates src scripts architecture` is empty. |
| L03-09 | O3 | `tests/supervisor_owners.rs` (480), `tests/supervisor_lifecycle.rs` (480) | Fake-child suites with `JCODE_TEST_SESSION=1` and an isolated `JCODE_HOME`, run on macOS, Linux, Windows and FreeBSD (the `vmactions/freebsd-vm@v1` job of phase 00, release 15.1) by the phase 00 CI jobs. | Both suites execute, not only compile, on all four OSes in CI. |
| L03-10 | O4 | `supervisor/reconcile.rs` (460), `tests/reconcile_table.rs` (480) | Table 5.2 in exactly the K17 order, holder liveness with the handoff window, the pre-row steps, PID-reuse rules 5.3, kill-switch behavior. | One test per row 0 to 6 and per pre-row step (backup read with a missing primary, quarantine, foreign, marker-scan root). A `Session` record of a dead instance whose session's on-disk label is `Closed` but which has no tombstone gets row 5, not row 4. The PID-reuse test stores a live unrelated `sleep` PID with a wrong start time: the record closes `Lost` and the process survives. |
| L03-11 | O4 | `supervisor/legacy.rs` (320) | Discovery of 5.4 (all five sources, including K24), `status_identity`, `legacy_orphans` policy. | Tests with fake legacy processes (the wrapper argv, a process with cwd under a fake scratch dir, a fake status file, a live `sleep` named by a fake `browser-session-x.pid`, a process whose argv carries `--user-data-dir=` with a fake chatgpt-web profile path): `notify` creates `Legacy` records and exactly one `LegacyDiscovered` event; `reap` terminates strong groups with `LegacyReap` and leaves a weak-only scratch group listed; `ignore` writes none. Cadence: a second `reconcile_startup` in the same binary version runs the pass again, creates no duplicate record and emits no event; a new leaked process added between the two starts creates one record and one event (CR-1). A wrapper whose parent is a live subreaper process (not PID 1) is found; a wrapper that is a member of a live record is not (X2). |
| L03-12 | O4 | `crates/jcode-base/src/process_supervision/mod.rs` (140), `tests.rs` (400), `crates/jcode-base/src/lib.rs` (+1) | `redact_command` and re-exports of `jcode_process` types. No session-status probe: reconciliation reads tombstones (K13). | Tests: redaction removes `DB_PASSWORD=hunter2`, an `Authorization: Bearer` value, URL credentials, an `sk-` key, and the value after `--password`, `--token`, `--secret` and `--api-key` in both the spaced and the `=` form (phase 13 C3); output is at most 240 characters with no control characters. |
| L03-13 | O4 | `crates/jcode-app-core/src/process_host.rs` (150), `process_host_tests.rs` (200), `crates/jcode-app-core/src/lib.rs` (+1); patches for the phase 05 integrator: `set_host` before `inherited_children::start()` (`crates/jcode-app-core/src/server.rs:1986`, against phase 05's L05-01 extraction), and the headless run path in `src/cli/commands.rs` | Host implementation and installation. In the daemon path, right after `set_host` and before `inherited_children::start()`, the host installer calls `jcode_process::lineage::start(Mode::Daemon { instance })` once (phase 02 sections 4.2 and 4.4: subreaper, cgroup root, tracker threads) and keeps the returned `LineageTracker` for `track` calls at `commit`, `register` and re-adoption. The headless path installs the host but never calls `start`, so it is not a subreaper. | Unit tests: `busy` follows a registered turn; `live_here` follows the `active_pids` marker; `redact_command` delegates to `redact_preview_secrets`. Linux, in a re-exec harness: after the daemon install path `PR_GET_CHILD_SUBREAPER` reads 1 and a second install call returns the same tracker; after the headless install path it reads 0. |
| L03-14 | O4 | patch for the phase 04 integrator: `crates/jcode-base/src/background.rs:1571-1576` | The detached cancel path calls `legacy::status_identity` and signals only through `jcode_process` identity-checked termination. A mismatch marks the task Failed with "process no longer exists" and sends nothing. | Phase 04 test: a status file naming a live unrelated PID is cancelled without signalling it. `rg -n "terminate_detached_groups\(&\[pid\]" crates` is empty. |
| L03-15 | O4 | `tests/multi_daemon.rs` (450) | Cross-process tests: the test binary re-executes itself as a fake daemon. | (a) Two live daemons never act on each other's records. (b) After `SIGKILL` (Windows: `TerminateProcess`) of daemon A, daemon B terminates A's records of an owner with a tombstone, moves an active session's records to `OrphanPending`, re-adopts a retained record and terminates A's `Server` records. (c) A simulated exec (same process identity, new token, `prepare_handoff`, then `consume_handoff` from `JCODE_PROCESS_HANDOFF`) adopts every record, while daemon B, reconciling during the gap, skips the marked records. (d) Concurrent startup of two daemons claims each dead record exactly once (audit has one `adopted`, `orphan_pending` or `reaped` per record). |
| L03-16 | O5 | `crates/jcode-config-types/src/process.rs` (290), `process_tests.rs` (230), `src/lib.rs` (+3) | `ProcessSupervisionConfig` with the 17 README keys, including `mcp_idle_timeout` (K30) (durations as `String`, enums `HotAction` and `LegacyOrphanPolicy` through `lenient_enum`), `parse_config_duration`. | Tests: defaults equal README section 3.4; `"90s"`, `"15m"`, `"24h"`, `"7d"` and integer `30` parse; `"soon"` is rejected; an unknown enum value falls back to the default. |
| L03-17 | O5 | `crates/jcode-base/src/config.rs` (+3), `config/env_overrides.rs` (+1), `config/process_env_overrides.rs` (160), `config/default_file.rs` (+55), `config/process_config_tests.rs` (260), `config/config_transaction.rs` (+25) | `pub processes: ProcessSupervisionConfig` on `Config`, 17 `JCODE_PROCESSES_*` overrides with `parse_env_bool` style tolerance, `JCODE_SCRATCH_RETENTION_DAYS` honored as an alias when `JCODE_PROCESSES_SCRATCH_RETENTION` is unset, a commented `[processes]` block. `Config::save_snapshot` merges into the existing `toml_edit` document and keeps top-level tables that `Config` does not know (K48 CR-8). | `default_config_template_parses` passes with new asserts on `[processes]`; each env var overrides its key; a bad env value leaves the file value; a top-level table that `Config` does not know survives `save_snapshot` byte-identical. |
| L03-18 | O5 | `crates/jcode-base/src/process_supervision/policy.rs` (270) | Mapping and validation (section 7.2), one `logging::warn` per invalid key per generation, `current_policy()` cache. Until phase 12 L12-09 lands, `legacy_roots` is `LegacyRoots::default()`; L12-09 adds the one call to `legacy_roots()`. | Tests: `SupervisorPolicy::default() == map(ProcessSupervisionConfig::default())`; each out-of-range value falls back to its default with a warning; `hot_window` below twice `scan_interval` is raised to it; `retained_default_ttl` above the max is clamped; `browser_idle_timeout = "0s"` falls back to 10 min with a warning; `mcp_idle_timeout = "0s"` is accepted. |
| L03-19 | O5 | `docs/PROCESS_SUPERVISION.md` sections "Configuration" and "Ledger and audit files" (the phase 10 integrator owns the file) | Reference for keys, env vars, validation, file layout, tombstones, terminal-record retention, redaction and the kill switch. | Phase 10 review; every key in the doc exists in `ProcessSupervisionConfig` (a test in `process_config_tests.rs` compares the doc's key table to the struct fields). |
| L03-20 | O1 to O5 | `architecture/process-supervision-ownership.json` and `architecture/extraction-decisions.json` through the phase 00 integrator | Ownership records and rendered version-1 headers for every new file; extraction decisions of section 10. | `python3 -m scripts.architecture.check --changed-from <base>` passes for the touched scope. |
| L03-21 | O3 | `supervisor/registrar.rs` (200) | `impl SpawnRegistrar for ProcessSupervisor` (K03): `reserve`, `commit` (keeps the `ChildControl`), `abandon`, `dropped`; `register` with `RegisterRoot::Running` (K11). | `tests/supervisor_lifecycle.rs`: an `OwnedCommand` spawn through the supervisor writes the record before the child runs and commits its root; a spawn that fails leaves no record and one `abandoned` audit line; dropping an `OwnedChild` with `AdoptResidual` and a live grandchild yields a `Residual` record; `register` with `Running` for a live `sleep` commits at once, and with a wrong start time fails and writes nothing. |
| L03-22 | O3 | `supervisor/owners.rs` (within 470) | `live_members`, `release`, `adopt_orphans`. | Tests: `live_members` lists the root and a setsid'd child carrying the owner marker and omits a zombie; `release` of a retained record whose origin is live gives `Session` and `Running`, whose origin has a tombstone terminates it, and whose origin is not live gives `OrphanPending`; `adopt_orphans` restores `resume_state` for records held by a dead instance's token and leaves any tombstone in place. |
| L03-23 | O3 | `supervisor/events.rs` (160), `supervisor/mod.rs` (within 460) | `begin_shutdown`, `flush`, `subscribe`, `counters`. | Tests: after `begin_shutdown` a `register` returns `ShuttingDown` and the maintenance task has stopped; `flush` makes a coalesced `members` update visible to a second `Store` within 500 ms; a subscriber receives `ResidualAdopted` and `Reaped` in order; `counters()` after one register, one residual and one session-end reap reports 1, 1 and 1 and never decreases. |
| L03-24 | O4 | `supervisor/handoff.rs` (300), `tests/handoff.rs` (420) | `prepare_handoff` and `consume_handoff` of section 5.5, including the Windows job adoption of K04. | Tests: `prepare_handoff` switches every kept `ChildControl` to `Detach` and marks every held record; `consume_handoff` in a second supervisor with a new token claims them, terminates an `on_daemon_exec: Terminate` record with `DaemonExec`, puts a `Session` record into `OrphanPending` and re-adopts `Server` and `Retained` records; a handoff whose `from` lease is held by another image returns `LiveInstance` and claims nothing; a supervisor that consumes its own handoff gets every mark cleared, every kept `ChildControl` back at its prior drop action and no owner or state change; an unconsumed mark older than `HANDOFF_WINDOW` falls to row 5; a `Terminating` record is not marked. Windows CI: a job-contained child survives the handoff, its job has `KILL_ON_JOB_CLOSE` set again afterwards, and the handoff file `<instance_token>.json` is gone. |
| L03-25 | O3 | `ledger/offline.rs` (240), `tests/offline_ledger.rs` (300) | `Ledger::open_offline` and `OfflineLedger` of section 5.6 (K14). | Tests: with a live fake daemon holding its lease, `list()` shows its records as live and `terminate` returns `LiveInstance` without signalling; after that daemon is killed, `terminate` ends its record identity-checked and the record closes `Reaped`; a record with a fresh handoff mark is refused; `instances()` names the socket of each instance file. |
| L03-26 | O3 | `supervisor/mod.rs` (within 460), `ledger/tombstones.rs` (within 110) | `sweep_expired` part of this phase (K09, K41): terminal records after `CLOSED_RECORD_KEEP`, tombstones older than `CLOSED_RECORD_KEEP` whose owner has no non-terminal record. | Tests with the `test-support` clock: a `Reaped` record is listed by `all()` with its outcome for 59 min and is gone after 61 min, while `Ledger::history` still returns its lines; a tombstone older than 61 min whose owner has only terminal records is deleted, and one whose owner still has a `Running` record is kept. |
| L03-27 | O2 | `tests/ledger_store.rs` (within 450), `tests/support/mod.rs` (within 250) | FreeBSD run of the ledger store tests. The 0600 and 0700 code is the shared `cfg(unix)` code, so no FreeBSD source is added. The test asserts the modes with `std::os::unix::fs::PermissionsExt` and exercises `std::fs::File::lock` striping on FreeBSD's `flock`. | `cargo test -p jcode-process --test ledger_store` passes in the FreeBSD 15.1 VM job and on 14.5: every file under `processes/` is 0600 and every directory 0700, including lock stripes, leases, instance files, audit day files and `legacy-scan.json`; two handles contend on one stripe and not on another; a second process holding a lease makes the instance read as live and, after `SIGKILL`, as dead. |
| L03-28 | O4 | `tests/multi_daemon.rs` (within 450), `tests/reconcile_table.rs` (within 480), `tests/handoff.rs` (within 420), `supervisor/reconcile.rs` and `supervisor/legacy.rs` (within budgets) | FreeBSD cases of section 5. Handoff: the fake daemon acquires the reaper with `PROC_REAP_ACQUIRE`, forks a setsid'd grandchild, `exec`s itself and then still lists the grandchild through `PROC_REAP_GETPIDS`; `consume_handoff` adopts the records with no second acquire. Reconcile and PID reuse: a stored identity with a wrong `ki_start` closes `Lost` and the process survives; an identity whose `ki_start` differs by a simulated clock step but whose `ki_start - kern.boottime` is equal still matches; a zombie never matches. Legacy discovery: a fake legacy wrapper is found by its argv from `KERN_PROC_ARGS`, and a process whose cwd cannot be read (a setuid-tainted helper) is found by argv with `Degraded` set. | The named tests pass in the FreeBSD 15.1 VM job, and the reconcile and handoff tests also on 14.5 (phase 13's FreeBSD 14.5 run). `PROC_REAP_ACQUIRE` in the exec test returns EBUSY on a second call. |

Order: L03-01, L03-02 (O1, after X1), then L03-16 to L03-18 (O5) in parallel with L03-03 to L03-05 (O2), then L03-06 to L03-09 and L03-21 to L03-23, L03-25 and L03-26 (O3, after X2 and T1), then L03-10 to L03-15, L03-24 and L03-28 (O4, after T5; L03-28 also needs phase 02's `lineage/freebsd_reaper.rs`). L03-27 follows L03-03 (O2, plus the phase 00 FreeBSD job). L03-19 and L03-20 accompany each milestone's change.

### 6.1 Parallel lanes, dependencies and locks

The number stays 6.1 so that other phases' references to sections 7 to 11 of this file stay valid.

- Lanes: O1 first; then O2 (L03-03 to L03-05) and O5 (L03-16 to L03-18) in parallel, since they share no file; then O3, where `owners.rs` (L03-07, L03-22), `registrar.rs` and `events.rs` (L03-21, L03-23) and `offline.rs` (L03-25) are separate lanes; then O4, where `reconcile.rs`, `legacy.rs` and `handoff.rs` are separate lanes.
- This phase integrates `crates/jcode-base/src/config.rs` and `config/` (README section 6). Phases 09 and 10 deliver config-related patches against it.
- Patches only, through their integrators: `crates/jcode-base/src/background.rs` (phase 04, L03-14); `server.rs` and `src/cli/commands.rs` (phase 05, L03-13); `architecture/*.json` (phase 00, L03-08, L03-20); the `jcode-process` manifest and `Cargo.lock` (phase 01).
- `supervisor/mod.rs` and `owners.rs` stay owned by this phase; phase 09 adds L09-02 and L09-05 inside their budgets.

## 7. Configuration, migration, rollback and data scope

### 7.1 Data scope

- Records hold owner ids, a redacted command summary, cwd, process identities, ports and timestamps. They never hold environment variables, full argv of members or command output.
- Everything stays under `$JCODE_HOME/processes/`. Tests set `JCODE_HOME` and `JCODE_TEST_SESSION=1`, so they never touch the user's ledger.
- The audit log is bounded to 8 MiB per day and 64 MiB in total and kept for 14 days. Terminal records stay one hour (`CLOSED_RECORD_KEEP`), and a tombstone is deleted once it is that old and its owner has no non-terminal record (K41). These are constants, not settings.

### 7.2 Validation of `[processes]`

| Key | Accepted range | On invalid value |
| --- | --- | --- |
| `supervision` | bool | default `true` |
| `termination_grace_ms` | 0 to 60000 | 3000 |
| `daemon_exit_budget_ms` | 500 to 60000; the grace used at daemon exit is `min(grace, budget - 500 ms)` | 5000 |
| `retained_default_ttl` | 1 min up to `retained_max_ttl` | 24 h, then clamped |
| `retained_max_ttl` | 1 min to 30 d | 7 d |
| `orphan_grace` | 0 to 24 h (0 terminates at the first reconcile) | 15 min |
| `scan_interval` | 5 s to 10 min | 30 s |
| `max_tasks_per_session` | 0 (no cap) to 4096 | 32 |
| `max_processes_per_session` | 0 (no cap) to 65536 | 512 |
| `hot_cpu_percent` | 1 to 6400 (percent of one core) | 80 |
| `hot_window` | 1 min to 24 h, at least twice `scan_interval` | 10 min |
| `hot_action` | `notify`, `terminate` | `notify` |
| `legacy_orphans` | `notify`, `reap`, `ignore` | `notify` |
| `scratch_per_session` | bool | `true` |
| `scratch_retention` | 0 (never prune) to 365 d | 7 d |
| `browser_idle_timeout` | 1 min to 24 h; `0` is rejected, because a managed browser without an idle stop would bring back the incident (K30) | 10 min |
| `mcp_idle_timeout` | 0 to 24 h; `0` stops a pooled server as soon as its last lease is released (phase 06 section 7) | 10 min |

All keys are live, with one exception: phase 02 starts the lineage tracker once at daemon start, so `supervision` turned back on takes effect for the tracker at the next start (D14). The supervisor reads `host.policy()` on every `register` and maintenance pass, and `current_policy()` re-maps when the config generation changes. `processes` is not added to `RESTART_REQUIRED_SECTIONS` (`crates/jcode-base/src/config/change_report.rs:40`).

### 7.3 Migration and rollback

- No existing data is migrated. Old status files stay where they are and are read only by the legacy pass (5.4) and the background manager.
- Kill switch (D14): `supervision = false` turns every automatic terminate into a `would_terminate` audit entry, on every terminate path, and `terminate_owner` still writes the tombstone. The K46 refusal becomes an allowed spawn recorded with a `would_refuse` audit line (K48 CR-12), and so is a spawn over a phase 09 cap (K51). An explicit user stop (`ReapReason::UserCancel`, from `bg cancel`, `/processes` or `jcode processes kill`) still terminates, because pre-plan jcode also stopped what the user asked it to stop, and D14 restores pre-plan behavior. Records, leases, tombstones and the audit log continue, so turning it back on loses nothing.
- Downgrade: an older binary without `jcode-process` ignores `processes/`. A binary with an older schema treats newer records as foreign (4.3). A reload from a pre-plan daemon carries no `JCODE_PROCESS_HANDOFF`; there are no records to hand off. Phase 12 proves all three.

## 8. Failures, races, cancellation and security

1. **Crash between `register` and `commit`.** The record has `root: None`; the pre-row marker scan of 5.2 settles it, and row 1 closes it `Lost` when no process carries the marker.
2. **Crash during termination.** `Terminating` is durable before the first signal; row 4 resumes it.
3. **Exec reload.** `prepare_handoff` marks every held record before the exec. The predecessor's lease is released with its file descriptor (std opens with close-on-exec), and the new image takes its own lease under a new token. Another daemon skips the marked records for `HANDOFF_WINDOW` (row 0), and `consume_handoff` claims them (row 2).
4. **Redaction.** The stored summary is `redact_preview_secrets` output plus the values of the `--password`, `--token`, `--secret` and `--api-key` flags in both forms (phase 13 C3), then control characters removed and the result truncated to 240 characters. Without a host, only the program basename is kept. Legacy discovery redacts foreign argv the same way. Audit lines copy the summary from the record. Tests cover `KEY=value`, `Authorization`, bearer tokens, URL credentials and `sk-` prefixes.
5. **Permissions.** Directories 0700 through `ensure_dir`. Every file under `processes/` is owner-only: records, tombstones, transfer intents and JSON state through `write_json_secret` (0600), and lock stripes, leases, instance files, audit day files, handoff files and `legacy-scan.json` created 0600. On Windows each file gets an owner-only ACL through `jcode_core::fs::set_permissions_owner_only` (`crates/jcode-core/src/fs.rs:11`) (phase 13 C2). On FreeBSD these are the same `cfg(unix)` modes, proved by L03-27. Process enumeration covers the current user's processes only; jcode never signals another user's process. On FreeBSD `kern.proc.all` lists every process of the jail (`security.bsd.see_other_uids` defaults to 1), so the supervisor filters by `ki_uid`/`ki_ruid` equal to its own before it records or signals anything, and `PROC_REAP_KILL` returns EPERM for any other uid. A handoff names only an instance token; `consume_handoff` acts only on records under this `JCODE_HOME` that carry that token's mark.
6. **Lock starvation.** Lock waits run on blocking threads. A wait longer than 2 s is logged with the holder's instance file, and the operation retries rather than proceeding without the lock.
7. **Clock changes.** TTL, orphan, handoff and keep deadlines use wall-clock `UnixMillis` because they must survive restarts. A backwards clock jump delays expiry. A forward jump expires early, which is safe because the owner is notified; a handoff mark that expires early falls to row 5, which keeps the processes running for `orphan_grace`.
8. **Disk full.** A failed durable write in `register` refuses the spawn with an error naming the ledger path. Nothing is started unowned. A failed write never blocks a stop: when `terminate_owner` or `terminate_record` cannot persist `Terminating` or the final state, it terminates from the in-memory record anyway, keeps the pending state change in memory, and writes it together with one `ledger_write_failed` audit line as soon as a write succeeds again (phase 13 C1). Refusing to stop a tree because the disk is full would recreate the incident.
9. **Spawn after session end.** A spawn that races `terminate_owner` is caught by its final re-list (5.1 rule 6). A spawn after `terminate_owner` returned comes from a turn that outlived its session: the session is no longer `live_here`, so `register` refuses a `Spawning` request with `OwnerEnded` and terminates a `Running` one at once, and the tombstone stays (K46). With `supervision = false` that spawn is allowed and recorded with a `would_refuse` audit line (CR-12). A resumed or reused session id is `live_here` before its first turn, so its `register` deletes the tombstone (K41).
10. **Windows atomic-write window.** A reader that finds the primary missing reads `.bak` (5.2 pre-row step 1), so a concurrent write never makes a record vanish or land in quarantine.

## 9. Surface contracts and acceptance

| Surface | Contract from this phase | Proof |
| --- | --- | --- |
| macOS, Linux, Windows, FreeBSD | L03-09, L03-10, L03-15, L03-24, L03-27 and L03-28 run on all four in CI (FreeBSD in the VM job) | phase 00 G1 jobs |
| Server | Host installed before `inherited_children::start()`; `consume_handoff`, `reconcile_startup`, `adopt_orphans`, `begin_shutdown`, `flush` and `prepare_handoff` called by phase 05 (S2, S3, S4) | phase 05 tests |
| bash, `bg` | `OwnedCommand` through the `SpawnRegistrar`, `adopt_residual`, `live_members`, `retain` used by phase 04 | phase 04 tests |
| CLI, TUI, SDK | `all()`, `owned()`, `release`, `subscribe`, `counters`, `OwnedProcessSummary` and the offline ledger used by phase 10; the offline ledger also by phase 05 L05-07 | phase 10 and phase 05 tests |
| Config UI | `display_summary.rs` (`crates/jcode-base/src/config/display_summary.rs:4`) is a hand-written view that omits most sections, so phase 10 (U3) adds a `[processes]` block to it; this phase provides the typed keys of 7.2 | phase 10 U3 test |

## 10. Header policy and extraction ledger

Every new file carries the version-1 header rendered by `scripts/architecture/render_headers.py`. Ownership records go into `architecture/process-supervision-ownership.json` under owner `phase03-process-ledger`.

| Existing file | Lines | Decision | Owner |
| --- | ---: | --- | --- |
| `crates/jcode-base/src/config.rs` | 1221 | Size exemption. Cohesion reason: `Config` is the single serde aggregate of every section. Boundary: new sections live in `jcode-config-types` and add one field and one re-export here. Re-review trigger: any change that adds logic rather than a field. | phase 03 |
| `crates/jcode-base/src/config/env_overrides.rs` | 996 | Extract per section going forward. This change adds `process_env_overrides.rs` and one call line. Re-review trigger: the next section added inline. | phase 03 |
| `crates/jcode-base/src/config/default_file.rs` | 1167 | Size exemption. Cohesion reason: one hand-written template string plus its parse tests; splitting the string would break its review as one file. Re-review trigger: the template passes 1300 lines. | phase 03 |
| `crates/jcode-config-types/src/lib.rs` | 1686 | Size exemption for this change: only a `mod` line and a `pub use` line are added; the section lives in `process.rs`. Re-review trigger: any inline struct added to `lib.rs`. | phase 03 |
| `crates/jcode-base/src/background.rs` | 1863 | Integrator phase 04; L03-14 is a patch against its extraction plan. | phase 04 |
| `crates/jcode-app-core/src/server.rs` | 2192 | Integrator phase 05; L03-13 delivers the `set_host` patch against phase 05's L05-01 extraction. | phase 05 |
| `src/cli/commands.rs` | 3482 | Integrator phase 05 for the headless run hook; L03-13 delivers a one-line patch. | phase 05 |
| `crates/jcode-base/src/background/model.rs` | 287 | Under 500; header added. | phase 03 |
| `crates/jcode-base/src/lib.rs`, `crates/jcode-app-core/src/lib.rs`, `crates/jcode-background-types/src/lib.rs` | 244, 120, 203 | Under 500; one `mod` line each; header added where missing. | phase 03 |
| `crates/jcode-storage/src/active_pids.rs` | 550 | Not touched (decision 6). | none |

## 11. Handoffs and completion gates

- O1 is complete when L03-01 and L03-02 pass. Phases 08 (D1) and 10 (U1) start on it.
- O2 is complete when L03-03 to L03-05 and L03-27 pass. Phase 08 (D2) uses the store for ledger-aware pruning.
- O3 is complete when L03-06 to L03-09, L03-21 to L03-23, L03-25 and L03-26 pass on all four OSes. Phases 04, 05, 06, 07 and 09 start on it, and phase 10 (U3) uses `subscribe` and `counters`.
- O4 is complete when L03-10 to L03-15, L03-24 and L03-28 pass and the patches of L03-13 and L03-14 are accepted by the integrators of phases 05 and 04. Phase 05 wires `consume_handoff` and `reconcile_startup` (S3) and `prepare_handoff` (S4). Phase 12 proves legacy discovery on a real upgraded install (F33).
- O5 is complete when L03-16 to L03-18 pass. Phases 08 (D1), 09 (R2) and 10 (U1, U3) start on it.
- Phase 11 freezes the v1 fixtures, the `SupervisorHost` trait, the supervisor API of README section 9.2 and the `[processes]` keys as contracts.
- Handoff to phases 01 and 05 (K04): on Windows an exec-style reload spawns a replacement and exits (`crates/jcode-base/src/platform.rs:485-516`). Phase 05 calls `jcode_process::detached::replace_process_with`, whose closure duplicates every job handle into the successor with `windows_job::duplicate_all_into` and writes the handoff file `processes/handoff/<instance_token>.json` (K40). Job handles are never made inheritable. `consume_handoff` adopts the jobs (section 5.5). Phase 01 also needs `SpawnedRoot` to hand `commit` the child's `ChildControl` (K03).
- Handoff to phase 05: `JCODE_PROCESS_HANDOFF` is the only variable that crosses an exec for process ownership (K16); phase 05's section 7 table follows table 5.2. After a failed exec the old runtime calls `consume_handoff` with its own handoff (K40, section 5.5). `register` refuses a `Spawning` registration for a tombstoned owner that is not `live_here` with `OwnerEnded` (K46; with supervision off it is allowed and writes a `would_refuse` line, D14), and `adopt_orphans` does not remove tombstones (K41).
- Handoff to phase 09: `sample`, the TTL step of `sweep_expired`, the `subscribe()` broadcast for its `ProcessActivity` events (K44; this phase has no notice queue) and the governance counters.
