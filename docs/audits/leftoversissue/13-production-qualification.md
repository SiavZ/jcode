# Phase 13: Production qualification

Execution mode: serial. One qualification lead runs the phase; suites inside it run in parallel lanes (section 6).
Depends on: M3 ([milestone-graph.json](milestone-graph.json)), and through it F1, M1, M2 and every parallel milestone G0 to U3.
Produces:
- Q1: a qualification report (`docs/audits/leftoversissue/qualification/report.md` plus `report.json`) that shows, on macOS, Linux, Windows and FreeBSD (D15, release 15.1 and 14.5 in a VM): every finding F01 to F44 traced to the tasks that close it and to named tests that executed and passed on the stated OS; the fault-injection, security, performance, escape-rate and soak suites of this file passing their bars; every proposed default of README section 3.4 and D12 confirmed or changed with a measurement attached; the real-machine checks recorded in the evidence format of section 9.7; and the sign-off of section 11.1.
Artifacts: the `failpoints` seam in `jcode-process`, the `qual_*` real-binary suites in `tests/e2e/`, the `qual_*` crate tests, `scripts/qualification/`, and `.github/workflows/qualification.yml`. Phase 14 (P1, P2) reuses the workflow and the soak harness for canary checks.

Contracts: [README](README.md) decisions D1 to D16 and rulings K01 to K51, [FINDINGS](FINDINGS.md), and the phase files [00](00-engineering-standards-and-governance.md) to [10](10-user-client-and-api-surfaces.md). Phases [11](11-contract-convergence-and-integration.md), [12](12-migration-compatibility-and-legacy-cleanup.md) and [14](14-rollout-and-operations.md) are cited by milestone only.

Planning baseline: `314c250d67`. Every `path:line` below was re-read at that commit by this writer (VERIFIED) or is reasoning, or a fact about a phase file that is still changing (INFERRED). Phase file citations were re-read in the current plan files on 2026-12-01.

## 2. Goal, findings covered and limits

Phase 13 owns no finding. It proves that every finding's owner closed it, with checks that do not trust the owner's own tests alone: each finding gets at least one real-binary check that runs against a private daemon, a private `JCODE_HOME` and a process oracle that is independent of jcode's own markers (section 4.3).

| Scope | What Q1 proves | Section |
| --- | --- | --- |
| F01 to F44 | Each row has closing tasks, named owner tests that ran and passed on their OS, and a named Q1 real-binary check | 9.1 |
| Faults | Daemon SIGKILL at 16 lifecycle points, exec reload during a foreground run (K18), disk-full and read-only ledger, corrupt and partial records (K17 rule 1), PID reuse, two daemons on one `JCODE_HOME` (F39), clock jumps, TERM-ignoring and stopped processes (F40), escapes, spawn after session end (K46), the kill switch (D14) | 8.1 |
| Security | Identity-matched signals only, file permissions, redaction, CDP loopback and origin policy, offline CLI (K14), user-handoff never signalled (K23), owner checks on every control surface (F41) | 8.2 |
| Performance | Spawn overhead, supervisor CPU and memory, scan cost, tracker cost, ledger size and IO, daemon stop time | 9.2 |
| Escape rate | `escape_rate` at N = 10000 on macOS, Linux and FreeBSD (15.1 and 14.5), stressed and unstressed, with and without a cgroup leaf, and the K42 `Unattributed` rate | 9.3 |
| Defaults | Every key of README 3.4 and every D12 default, and the constants handed to phase 13 by phases 02, 03, 05, 06 and 09 | 9.4 |
| Soak | Incident replay for 5 h per OS in CI and 24 h to 72 h on real machines (9.5); zero unowned jcode-started processes | 9.5 |
| Real machines | Windows console close, logoff and shutdown (K20, K43); macOS hardened runtime; the REA check (phase 07); the FreeBSD real-browser run (R7); multi-user CDP exposure; screen readers | 9.6, 9.7 |
| TUI | Phase 10 surfaces at every width, without color, by keyboard only, without animation | 9.8 |

Limits (stated, implemented to the strongest mechanism, and measured):
- **macOS unmarked double fork (D10).** A process that double-forks with `setsid`, a scrubbed environment and a cwd outside its session scratch, whose intermediate exits before the tracker lists it, is not attributable. Q1 measures the rate (section 9.3) and publishes it as a residual risk. The soak bar stays zero because real workloads keep their cwd marker; the escape harness is the worst case by construction.
- **macOS PID-reuse window.** macOS has no pidfd, so a microsecond window exists between the identity check and `kill` ([03](03-ownership-ledger-and-supervisor.md) line 29). Q1 measures the window length (L13-13) and records it as a residual risk.
- **Windows processes created outside the job.** A process started through WMI (`Win32_Process.Create`), the Task Scheduler or COM activation is created by a system service, not by the job member, so it is never in the record's job (INFERRED from how those services create processes). Q1 measures whether the argv and cwd markers still find it (L13-17) and reports the result to the root as a residual risk; the D10 Windows mechanism does not claim to cover it.
- **Logoff and shutdown on Windows (K43).** Only services receive these events. Q1 proves the K43 outcome on a real desktop: jobs die through `KILL_ON_JOB_CLOSE` and the next start closes the records as `Lost`.
- **FreeBSD limits F-1 to F-9 (D15).** FreeBSD gives every guarantee through `PROC_REAP_*`, `KERN_PROC_*` sysctls and `kill(2)`, with nine limits: no kill-on-reaper-death (F-1), a non-atomic `PROC_REAP_KILL` on 14.x and 15.0 (F-2), unreachable uid-changed and pre-ACQUIRE descendants (F-3), reused pids and a shifting `ki_start` (F-4), unreadable ENV, CWD and FILEDESC for tainted children (F-5), a lossy `NOTE_TRACK` (F-6), rctl off by default (F-7), no process descriptors (F-8) and managed-browser prerequisites (F-9). Each has a test or measurement in section 9.10 and a row in the register of 11.3. A FreeBSD guest cannot run a 72 h soak inside a hosted job (the release build alone is allowed 180 minutes, `release.yml:779-786`), so CI soaks 2 h and a FreeBSD 15.1 VM host runs 24 h.
- **CI hardware.** GitHub-hosted jobs stop at 6 hours (https://docs.github.com/en/actions/reference/limits, INFERRED for the current limit), so the multi-day soak runs on the real machines of section 9.6, not in CI.

## 3. Evidence and entry conditions

### 3.1 Code facts this phase relies on

| Fact | Evidence | Status |
| --- | --- | --- |
| The debug socket executes a tool directly, creates and destroys headless sessions and triggers a reload, so a qualification driver needs no model for shell workloads | `crates/jcode-app-core/src/server/debug_help.rs:29` (`tool:<name> <json>`), `:69` (`create_session`), `:72` (`destroy_session:<id>`), `:78` (`reload`) | VERIFIED |
| The e2e harness already builds a private home: temp `JCODE_HOME`, `JCODE_RUNTIME_DIR`, `JCODE_TEST_SESSION=1`, `JCODE_DEBUG_CONTROL=1` | `tests/e2e/test_support/mod.rs:70-100` | VERIFIED |
| A real-binary e2e test launches `CARGO_BIN_EXE_jcode serve` on a private socket with `JCODE_TEMP_SERVER=1` and `JCODE_SERVER_OWNER_PID` | `tests/e2e/binary_integration.rs:139-180` | VERIFIED |
| e2e modules are declared in one file, with a Windows-only module behind `#[cfg(windows)]` | `tests/e2e/main.rs:6-20` | VERIFIED |
| A model-free swarm needs a provider; an OpenAI-compatible endpoint can be logged in with `--api-base` | `docs/AGENT_LOGIN.md:19` | VERIFIED |
| `freebsd-smoke.yml` is the only workflow that boots FreeBSD (`vmactions/freebsd-vm@v1`, release 15.1, `mem: 6144`, `cpu: 4`); it builds `-p jcode --bin jcode` and runs only `jcode-base` tests named `platform`, so no process suite has run on FreeBSD at the baseline. | `.github/workflows/freebsd-smoke.yml:49-56`, `:84`, `:91-97` | VERIFIED |
| The `vmactions/freebsd-vm` action supports releases 13.2 to 13.5, 14.0 to 14.5, 15.0 and 15.1, installs packages in `prepare`, and syncs the workspace by rsync (`cache-after-prepare` caches the image). | research 06 section B7 | VERIFIED (README of the action) |
| `libc` 0.2.191 has `procctl` and `PROC_REAP_*` but not the reaper structs or `kinfo_file` with its socket addresses, so phase 01's `freebsd_abi.rs` declares them and a unit test pins their sizes on the 15.1 VM. | research 06 section B1, libc source | VERIFIED |
| The platform zombie check is Linux only, so a zombie counts as running on FreeBSD at the baseline. | `crates/jcode-base/src/platform.rs:251-267` | VERIFIED |
| The CI build matrix runs `ubuntu-latest` and `macos-latest`; Windows tests run in `windows-build-test` with a 150-minute cap | `.github/workflows/ci.yml:258`, `:545`, `:548` | VERIFIED |
| No workflow runs `--ignored` tests, and no crate has a `benches/` directory or `criterion` | `rg -n -- '--ignored' .github/workflows` is empty; `find crates -type d -name benches` and `rg -l criterion -g Cargo.toml` find nothing | VERIFIED |
| Existing stress and bench scripts are client-side: `scripts/stress_test_40.sh` (40 TUI clients), `scripts/bench_reload_storm.py` (resume storm), `scripts/benchmark_swarm.py` (real-provider swarm) | the three files, first 25 lines each | VERIFIED |
| On Windows the atomic write removes the primary before renaming the temp file, so a reader can find only `.bak` | `crates/jcode-storage/src/lib.rs:618-622` | VERIFIED |
| An exec reload aborts live tasks, then execs; test mode skips the exec | `crates/jcode-app-core/src/server/reload.rs:217-219`, `:272`, `:160-171` | VERIFIED |
| The Windows daemon is spawned with plain `cmd.spawn()` | `src/cli/dispatch.rs:1498` | VERIFIED |
| `bg cancel` passes an explicit `task_id` through without an owner check | `crates/jcode-app-core/src/tool/bg.rs:390-411` | VERIFIED |
| The soft descriptor limit is raised to 8192, which bounds Linux pidfds | `src/cli/startup.rs:145` | VERIFIED |
| `set_permissions_owner_only` sets 0600 on Unix and an owner-only ACL on Windows | `crates/jcode-core/src/fs.rs:11-22` | VERIFIED |
| `xdg-open` and `gio` are resolved by name, so a PATH shim can stand in for the opener on Linux | `crates/jcode-desktop-open/src/lib.rs:202` | VERIFIED |
| Rust's `File::sync_all` on Apple platforms issues `F_FULLFSYNC`, which costs milliseconds per call, so every durable ledger write on macOS pays it | https://github.com/rust-lang/rust/blob/master/library/std/src/sys/fs/unix.rs (`os_fsync`) | INFERRED |
| Ubuntu 23.10 and later restrict unprivileged user namespaces through AppArmor (`kernel.apparmor_restrict_unprivileged_userns`) | https://ubuntu.com/blog/ubuntu-23-10-restricted-unprivileged-user-namespaces | INFERRED |
| Windows delivers `CTRL_LOGOFF_EVENT` and `CTRL_SHUTDOWN_EVENT` only to services and ends a process 5 s after `CTRL_CLOSE_EVENT` | https://learn.microsoft.com/en-us/windows/console/handlerroutine | INFERRED |

### 3.2 Items handed to phase 13 by the phase files

| From | Item | Placed in |
| --- | --- | --- |
| [02](02-lineage-tracking.md) lines 89, 202-208, 247, 311 | `escape_rate` at N = 10000; proposed bars; the 500 ms sweep, 1024 member cap, 4096-event channel and 256-zombie warning | 9.3, 9.4 |
| [03](03-ownership-ledger-and-supervisor.md) lines 29, 235, 276 | macOS PID-reuse window; record-lock hold time (at most 5 ms plus one fsync); the 10 s legacy start-time tolerance | L13-13, 9.2, 9.4 |
| [04](04-shell-execution-ownership.md) lines 296, 440 | S-rows as qualification checks for F01, F03, F05 to F09 and F25; the macOS unmarked double-fork measurement | 9.1, 9.3 |
| [05](05-session-and-server-lifecycle.md) lines 33, 190, 252, 303 | L05-15 suites; how long CLI-SIGKILL survivors live; the reload-deferral window; Windows console close, logoff and shutdown on a VM | 9.1, 9.4, 9.6 |
| [06](06-service-and-provider-processes.md) lines 26, 107, 310, 358, 436 | crashpad attribution false-positive and miss rates; the hardening-flag effect; `mcp_idle_timeout`; the L06-09 real-Chrome test | L13-22, 9.4 |
| [07](07-managed-browser-endpoint.md) sections 1, 8 and 9.4 | REA manual check; multi-user CDP exposure; Windows renderer sandbox | 8.2, 9.6 |
| [08](08-scratch-isolation-and-retention.md) sections 1, 7 and 11 | race stress of the busy-check-to-rename window; nested `jcode` from a macOS tool shell; F18 trace | L13-22, L13-09 |
| [09](09-resource-governance.md) lines 31, 117, 202, 256 | `governance_cost_probe` with 512 children on the 18-core Mac; D12 defaults; Chrome `ports_partial` rate; F32 trace | 9.2, 9.4 |
| [10](10-user-client-and-api-surfaces.md) sections 1, 9 and 10 | F31 and F41 traces; a soak check that no client disconnects over the stray-line budget while process events flow | 9.1, 9.5 |
| README K46, D14, phase 03 L03-11 | a spawn from a turn that outlived its session is refused and leaves the tombstone; the kill switch turns automatic terminates into `would_terminate` while `UserCancel` still terminates; with the switch off, that spawn is allowed and audited as `would_refuse`, and marked escapees of the off period are recovered after re-enable; legacy discovery of all five sources | 8.1, 9.1 |

### 3.3 Entry conditions

1. M3 is done: [milestone-graph.json](milestone-graph.json) shows Q1 depends only on M3.
2. F1 left no `pending` raw-spawn allowlist entry (K39) and the checker enforces.
3. Phase 00 G1 cohorts run on `ubuntu-latest`, `macos-latest` and `windows-latest` with the zero-test guard, and the `cgroup-delegated` and `user-manager` steps pass (L00-08, L00-10).
4. The real machines of section 9.6 exist and are reserved for the run: the 18-core audit Mac (README section 1), one Linux VM with a systemd user manager and a desktop session, one Windows 11 VM with an interactive desktop, and one second macOS user account on the audit Mac.
5. A Chrome or Chromium binary is installed on every CI runner image (`JCODE_REQUIRE_CHROMIUM=1` already requires it for L07-07).
6. FreeBSD (D15): the `freebsd` job of L13-30 boots 15.1 and 14.5 through `vmactions/freebsd-vm@v1`, and the lead reserves one FreeBSD 15.1 VM host (4 cores, 8 GiB, `pkg install chromium` working) for the 24 h soak and R7. Phase 11 L11-17 and phase 12 L12-18 pass first, so the VM build recipe is proven.

## 4. Proposed modules and owners

### 4.1 File tree and line budgets

Every new file carries the version-1 header and an ownership record with owner `phase13-production-qualification` in `architecture/process-supervision-ownership.json` (K33), delivered through phase 00 as integrator.

```
crates/jcode-process/
├── Cargo.toml                                   +4   feature `failpoints` (off by default)
├── src/failpoint.rs                             ≤ 160 named points, actions, wall-clock offset
├── src/failpoint_tests.rs                       ≤ 160
└── tests/
    ├── qual_record_corpus.rs                    ≤ 420 corrupt, partial and foreign records; Windows rename window
    ├── qual_pid_reuse.rs                        ≤ 400 forced PID reuse on three OSes; macOS window measurement
    ├── qual_permissions.rs                      ≤ 260 modes and ACLs of everything under processes/
    ├── qual_perf.rs                             ≤ 450 #[ignore] spawn, lock, write, scan, tracker probes
    └── qual_freebsd_fork_race.rs                ≤ 300 #[ignore] F-2: PROC_REAP_KILL passes and escapes (FreeBSD only, L13-31)
crates/jcode-base/tests/
├── qual_crashpad_rate.rs                        ≤ 300 #[ignore] K25 attribution error rates, hardening flags
└── qual_scratch_race.rs                         ≤ 260 #[ignore] busy-check-to-rename race (phase 08)
crates/jcode-tui/src/.../dialog_processes_qual_tests.rs  ≤ 300 beside phase 10's dialog_processes_tests.rs
tests/e2e/
├── main.rs                                      +20  qual modules behind #[cfg(feature = "qualification")]
├── test_support/qual.rs                         ≤ 450 private daemon with failpoints, oracle, ledger reader
├── qual_shell.rs                                ≤ 450 F01, F03, F05 to F09, F25
├── qual_session_end.rs                          ≤ 480 F02, F14 to F17, F19, F44, K46
├── qual_daemon_exit.rs                          ≤ 400 F04, F13, F38, F42 (CI part), D14 (switch tests, would_refuse spawn, off-period escapees)
├── qual_services.rs                             ≤ 480 F20 to F24, F26, F27
├── qual_browser.rs                              ≤ 400 F18, F29, F30, phase 08 nested run
├── qual_surfaces.rs                             ≤ 350 F31, F32
├── qual_faults_kill.rs                          ≤ 480 SIGKILL at each lifecycle point
├── qual_faults_reload.rs                        ≤ 400 K18, F43, K40 exec failure
├── qual_faults_storage.rs                       ≤ 400 disk full, read-only ledger
├── qual_multi_daemon.rs                         ≤ 400 F39 with real binaries
├── qual_clock.rs                                ≤ 300 clock jumps
├── qual_unresponsive.rs                         ≤ 300 F40
├── qual_escapes.rs                              ≤ 450 F10, F11, crashpad, WMI
├── qual_security.rs                             ≤ 450 redaction, CDP, offline CLI, user handoff
├── qual_owner_checks.rs                         ≤ 400 every control surface, F41
└── qual_freebsd.rs                              ≤ 450 F-1, F-3 to F-9 and the zombie sweep (FreeBSD only, L13-31)
scripts/qualification/
├── qualify.py                                   ≤ 450 trace, signals, measure and gate subcommands
├── test_qualify.py                              ≤ 300
├── bars.json                                    ≤ 200 every bar of sections 9.2 to 9.5 (created by L13-04; L13-23 changes values only)
├── traceability.json                            ≤ 500 the matrix of 9.1 as data
├── soak.py                                      ≤ 500 incident replay driver
├── test_soak.py                                 ≤ 200
├── scripted_provider.py                         ≤ 250 OpenAI-compatible endpoint with scripted tool calls (L13-29)
├── test_scripted_provider.py                    ≤ 150
└── daemon_overhead.py                           ≤ 250 supervision on versus off, 512 owned processes
.github/workflows/qualification.yml              ≤ 300
docs/audits/leftoversissue/qualification/        written by the run: report.md, report.json, measurements/, evidence/, defaults.md (written by L13-23)
```

The `jcode-tui` path is the directory that holds phase 10's `dialog_processes_tests.rs` (INFERRED until U2 lands). The root package gains the feature `qualification = ["jcode-process/failpoints"]`, delivered through phase 01 as integrator of `Cargo.toml` (README section 6).

### 4.2 Failpoints (`failpoint.rs`)

- With the feature off, `failpoint!(name)` expands to nothing and `wall_clock_now()` is `UnixMillis::now()`. The release build check of L13-01 proves the string `JCODE_FAILPOINTS` is absent from the release binary.
- With the feature on, `JCODE_FAILPOINTS=<point>=<action>[,<point>=<action>]` is read once at startup. Actions: `kill` (`kill(getpid(), SIGKILL)` on Unix, `TerminateProcess(GetCurrentProcess(), 137)` on Windows, so no destructor runs, like a real crash); `err:<enospc|erofs|eio>` (the store write at that point returns that `io::Error`); `sleep:<ms>`; `hits:<n>:<action>` (act on the n-th hit).
- `wall_clock_now()` adds the offset in `$JCODE_HOME/processes/qual-clock-offset-ms` (re-read at most once per second). Monotonic `Instant` is never offset, which is what L13-15 checks.
- With the feature on, every OS signal sent by `signal.rs`, `terminate.rs` and `containment/windows_job.rs` appends one line to `$JCODE_HOME/processes/qual-signals.jsonl`: `{ pid, start_time, signal, record_id, identity_matched, caller }`.

Points FP01 to FP16 (constants in `failpoint.rs`, one call line each at the site, through the owning phase's integrator):

| Id | Point | Site owner |
| --- | --- | --- |
| FP01 | `register.after_reserve` (record durable, child not spawned) | phase 03 `supervisor/registrar.rs` |
| FP02 | `register.after_spawn` (child running, `commit` not written) | phase 03 |
| FP03 | `adopt_residual.before_write` | phase 03 |
| FP04 | `terminate.after_terminating_write` (no signal sent yet) | phase 03 |
| FP05 | `terminate.mid_grace` (TERM sent, KILL not sent) | phase 01 `terminate.rs` |
| FP06 | `terminate_owner.after_tombstone` | phase 03 |
| FP07 | `transfer_owner.after_first_record` | phase 03 |
| FP08 | `retain.before_write` | phase 03 |
| FP09 | `prepare_handoff.after_mark` (before exec) | phase 03 `supervisor/handoff.rs` |
| FP10 | `consume_handoff.after_first_record` (successor) | phase 03 |
| FP11 | `reconcile_startup.after_first_rule` | phase 03 `supervisor/reconcile.rs` |
| FP12 | `graceful_stop.after_begin_shutdown` (drain running) | phase 05 |
| FP13 | `sweep_expired.after_first_delete` | phase 03 |
| FP14 | `session_ended.before_terminate_owner` | phase 05 |
| FP15 | `store.write` (with `err:` actions) | phase 03 `ledger/store.rs` |
| FP16 | `reload.before_exec` (with `err:` to simulate a failed exec) | phase 05 `reload.rs` |

### 4.3 The process oracle

Q1 never decides "leaked" by asking jcode. Every workload the suites and the soak start carries a qualification token in argv (`--qual-token=<run uuid>`, or `QUALTOKEN_<uuid>` in the command text for shell commands), independent of jcode's own markers. The oracle in `test_support/qual.rs` and `soak.py` enumerates every process of the user (`ps -axwwo pid,ppid,lstart,command` on Unix, FreeBSD included, `Get-CimInstance Win32_Process` on Windows), selects those carrying the token, and compares them with `jcode processes list --json` of every live daemon on the home. A process is **unowned** when it carries the token and is not a member of a non-terminal record whose owner is live (an open session, an unexpired `Retained` record, a `Server` scope of a live daemon, or `OrphanPending` inside its window). A process is **settled-unowned** when it has been unowned for longer than `termination_grace_ms + scan_interval + 5 s`. Every bar below counts settled-unowned processes.

### 4.4 Interfaces

| Interface | Shape | Consumer |
| --- | --- | --- |
| `qualify.py trace --cohort-summaries <dir> --test-lists <dir>` | exit 0 when every `traceability.json` row resolves to test functions that exist in `cargo test -- --list` output for that OS and appear as passed in that OS's cohort or qualification summary | L13-04, L13-28 |
| `qualify.py signals <home>...` | exit 0 when every `qual-signals.jsonl` line has `identity_matched: true` and a `record_id` present in that home's ledger or audit | L13-18 |
| `qualify.py measure <json>...` | merges measurement JSON lines into `report.json`; exit 1 on a line that lacks a field of the measurement line shape | created by L13-04; used by L13-13, L13-17, L13-20 to L13-23 |
| `qualify.py gate` | applies `bars.json` to `report.json`; prints one line per bar with value, bar and verdict; exit 0 only when all pass | created by L13-04; used by L13-20 to L13-23 and L13-28 |
| Measurement line | `{ "metric", "os", "os_version", "arch", "cores", "host" ("ci" or "reference"), "commit", "unit", "n", "p50", "p99", "max", "value", "params" }` | all measurement tasks |

## 5. Tasks and sequencing

All tasks are milestone Q1. "Three OSes" means `ubuntu-latest`, `macos-latest` and `windows-latest` in `qualification.yml`. FreeBSD runs in the separate `freebsd` job (L13-30, section 9.10), on release 15.1 and 14.5. Real-binary suites run with `cargo test --features qualification --test e2e qual_` and each test starts its own daemon on a private socket and home.

| Task | Files (budget) | Work | Acceptance |
| --- | --- | --- | --- |
| L13-01 | `crates/jcode-process/src/failpoint.rs` (160), `failpoint_tests.rs` (160), `crates/jcode-process/Cargo.toml` (+4), root `Cargo.toml` (+2, through phase 01; request C5), one call line per point of 4.2 (through each site's integrator) | Section 4.2. | Three OSes: `failpoint_tests::unset_points_do_nothing`, `failpoint_tests::kill_action_ends_process_without_destructors` (a child process with a `Drop` that writes a file never writes it), `failpoint_tests::err_action_returns_kind`, `failpoint_tests::clock_offset_moves_wall_clock_only`, `failpoint_tests::signal_log_records_every_send`. `cargo build --release` then `rg -a -c JCODE_FAILPOINTS target/release/jcode` prints nothing. |
| L13-02 | `tests/e2e/test_support/qual.rs` (450), `tests/e2e/main.rs` (+20) | `QualDaemon::start(opts)` (private socket and home, `--features qualification` binary, env overrides `JCODE_PROCESSES_*`, failpoints), `restart`, `sigkill`, `debug(cmd)`, `bash(session, command)` through `tool:bash`; the oracle of 4.3; `ledger_json()` through `jcode processes list --json`, which returns the `ProcessListJson` object (`supervision_enabled`, `lineage`, `processes`; the oracle reads records from `processes`, and `QualDaemon::supervision_enabled()` reads the boolean); fixture path of `jcode-process-fixture` ([01](01-process-primitives-crate.md) L01-15). | Three OSes: `qual_harness_selftest` (in `qual.rs`): `ledger_json()` parses as an object whose `supervision_enabled` equals the `JCODE_PROCESSES_SUPERVISION` override; a token `sleep` started through `tool:bash` is found by the oracle and shown owned while its session is open; a token `sleep` the test starts itself, outside jcode, is reported settled-unowned after the settle time; the test then kills it. |
| L13-03 | `.github/workflows/qualification.yml` (300) | `workflow_dispatch` (input `ref`) and a weekly schedule. Jobs: `suites` (three OSes, 240 min), `escape-rate` (macOS; Linux with and without the L00-10 delegated leaf), `perf` (three OSes), `soak` (three OSes, 330 min), `freebsd` (L13-30, FreeBSD 15.1 and 14.5 VMs), `report` (merges artifacts and runs `qualify.py gate`). Linux steps that need them: `sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0` (L13-13), `sudo mount -t tmpfs` (L13-12), `sudo timedatectl set-ntp false` (L13-15). | A dispatch on the Q1 candidate commit shows every job green and uploads `qualification-<os>` artifacts; `python3 -m scripts.architecture.check --only .github/workflows/qualification.yml` exits 0. |
| L13-04 | `scripts/qualification/traceability.json` (500), `scripts/qualification/bars.json` (200), `qualify.py` (`trace`, `measure`, `gate`; 450), `test_qualify.py` (300) | Encode sections 9.1 and 9.1b. For owner tests given only as files and lettered cases, the lead writes the implemented function name of each case into the row from the M3 tree; a case with no function fails the check. Create `bars.json` with every bar of sections 9.2 to 9.5 at its proposed value and the 8.2 row 1 caller list, and build `measure` and `gate` as described in 4.4. | `python3 -m unittest scripts/qualification/test_qualify.py` passes; `qualify.py trace` exits 0 on the Q1 run artifacts and fails on a fixture where one row's test ran zero times on its OS (the F12 and F36 failure mode). `measure` then `gate` on a fixture measurement set passes; the same set with one value over its bar makes `gate` exit 1 and print that bar's line; a measurement line missing `os` makes `measure` exit 1. |
| L13-05 | `tests/e2e/qual_shell.rs` (450) | One real-binary test per shell finding, named in 9.1 (F01, F03, F05 to F09, F25). | Three OSes, each test asserts zero settled-unowned processes and the expected record states. |
| L13-06 | `tests/e2e/qual_session_end.rs` (480) | F02, F14 to F17, F19, F44 and K46, named in 9.1. Swarm workers are driven by `scripted_provider.py` (L13-29) logged in through `jcode login --provider openai-compatible --api-base` in the private home. | Three OSes pass. `qual_spawn_after_session_end_is_refused` (K46): FP14 is set to `sleep:2000`, a turn's `tool:bash` is issued during the sleep, the session's records end, the bash call returns `OwnerEnded`, the oracle finds no process with its token, and `owners/<key>.ended` still exists. |
| L13-07 | `tests/e2e/qual_daemon_exit.rs` (400) | F04, F13, F38, the CI part of F42, and the kill switch (D14). | Three OSes pass, including `qual_kill_switch_blocks_automatic_terminate_only`: with `JCODE_PROCESSES_SUPERVISION=false`, session end, retention expiry and orphan-grace expiry leave the tree alive and write `would_terminate` audit lines; `jcode processes kill <id>` and `bg cancel` (`UserCancel`) still terminate it. `qual_kill_switch_allows_spawn_for_ended_session_with_would_refuse` (K46 with the switch off, CR-12): FP14 is set to `sleep:2000`, a turn's `tool:bash` is issued during the sleep after the session's records end, the bash call succeeds, the oracle finds the token process, the audit holds one `would_refuse` line with reason `OwnerEnded`, and `owners/<key>.ended` still exists. `qual_kill_switch_off_period_escapees` (D14): with the switch off, a session starts a marked `setsid` escapee and an `env -i` unmarked double-fork escapee outside any cgroup leaf, then ends; after the switch is set back on, the marked escapee is gone within two `scan_interval` and the oracle finds none with its token. The unmarked one is measured, not asserted: `measurements/escapes-<os>.json` gets `off_period_unmarked_survivors`, which feeds the residual-risk register. |
| L13-08 | `tests/e2e/qual_services.rs` (480) | F20 to F24, F26, F27. MCP, LSP and hook fixtures are the phase 06 fixtures; the Claude CLI is a PATH shim that starts a token-carrying MCP child and a bash child. | macOS and Linux all tests; Windows all except the bridge (F22) and chatgpt-web (F23), which phase 06 does not build on Windows. |
| L13-09 | `tests/e2e/qual_browser.rs` (400) | F18, F29, F30, and the phase 08 nested-run check. | Three OSes; `qual_nested_jcode_from_tool_shell_works` runs `jcode --version` and a private-socket `jcode run` from a macOS tool shell (macOS only). |
| L13-10 | `tests/e2e/qual_surfaces.rs` (350) | F31 and F32 end to end. | Three OSes. |
| L13-11 | `tests/e2e/qual_faults_kill.rs` (480) | Section 8.1 table A, one test per point. | Three OSes, every row's expected outcome. |
| L13-12 | `tests/e2e/qual_faults_reload.rs` (400), `tests/e2e/qual_faults_storage.rs` (400), `crates/jcode-process/tests/qual_record_corpus.rs` (420) | Section 8.1 tables B and C, plus the reload-deferral measurement of 9.4 group B (the `Starting` phase length over 100 reloads). | Three OSes; the Windows rename-window stress passes 10000 iterations. `qual_faults_reload::qual_reload_deferral_window` runs 100 reloads and writes `measurements/reload-deferral-<os>.json` (9.4 group B). |
| L13-13 | `crates/jcode-process/tests/qual_pid_reuse.rs` (400) | Section 8.1 row "PID reuse"; the macOS window measurement. | Three OSes pass; `measurements/pid-reuse-window-macos.json` is written. |
| L13-14 | `tests/e2e/qual_multi_daemon.rs` (400) | Section 8.1 row "Two daemons". | Three OSes. |
| L13-15 | `tests/e2e/qual_clock.rs` (300) | Section 8.1 row "Clock jumps". | Three OSes with the offset file; the real `date -s` case on Linux only. |
| L13-16 | `tests/e2e/qual_unresponsive.rs` (300) | Section 8.1 row "Unresponsive" (40 members: `qual_unresponsive_members_are_killed`) and the separate `qual_daemon_stop_with_512_processes` (10 sessions, 512 owned token processes, 20 of them TERM-ignoring; daemon stop timed). | Three OSes. The 512 test writes `measurements/stop512-<host>-<os>.json` (`host` is `ci` or `ref`) and its stop time is within `daemon_exit_budget_ms` + 600 ms. |
| L13-17 | `tests/e2e/qual_escapes.rs` (450) | Section 8.1 row "Escapes". | Three OSes; measured cases write `measurements/escapes-<os>.json`. |
| L13-18 | `qualify.py` (`signals`) | Section 8.2 row 1. | `qualify.py signals` exits 0 over every home kept by L13-05 to L13-17 and the soak; it fails on a fixture line with `identity_matched: false`. The static check of 8.2 row 1 prints nothing. |
| L13-19 | `tests/e2e/qual_security.rs` (450), `tests/e2e/qual_owner_checks.rs` (400), `crates/jcode-process/tests/qual_permissions.rs` (260) | Section 8.2 rows 2 to 7. | Three OSes, except the CDP Host and Origin cases, which run wherever Chromium is installed (all three runners, `JCODE_REQUIRE_CHROMIUM=1`). |
| L13-20 | `crates/jcode-process/tests/qual_perf.rs` (450), `scripts/qualification/daemon_overhead.py` (250) | Section 9.2. Runs phase 09's `governance_cost_probe` (L09-11) with `--ignored`. | `measurements/perf-ci-<os>.json` on the three CI runners (`perf-ci-macos.json`, `perf-ci-linux.json`, `perf-ci-windows.json`) and `measurements/perf-ref-macos.json` on the reference Mac exist; `qualify.py measure` merges them and `qualify.py gate` passes the 9.2 bars (CI bars on the `perf-ci-*` files, ref bars on `perf-ref-macos.json`). |
| L13-21 | `crates/jcode-process/tests/escape_rate.rs` (patch, stays within its 260 budget, phase 02 owner record; request C6) | Add `unattributed_reported` and `signals_to_unattributed` to the JSON (K42), then run the 9.3 matrix. | The JSON files of the six 9.3 runs (one per host for runs 1 and 2) exist and pass their bars. |
| L13-22 | `crates/jcode-base/tests/qual_crashpad_rate.rs` (300), `crates/jcode-base/tests/qual_scratch_race.rs` (260) | The handed-off measurements of 9.4 group B. | `measurements/crashpad-rate-<os>.json` (macOS, Linux) and `measurements/scratch-race-<os>.json` exist and pass their bars. |
| L13-23 | `scripts/qualification/bars.json` (values only), `docs/audits/leftoversissue/qualification/defaults.md` (written by the run) | Section 9.4: run `qualify.py measure` over every file of the 9.4 group B output list and over `pid-reuse-window-macos.json` (L13-13) and `escapes-<os>.json` (L13-17), then apply each decision rule and write `defaults.md` (one row per 9.4 row: decision, value, measurement file). A changed default lands in one change that edits README 3.4, the default config template, the owning phase's validation and phase 10's docs (L10-13), with the measurement linked. | Every 9.4 row has a decision and a linked measurement; `qualify.py gate` passes with the decided values. |
| L13-24 | `scripts/qualification/soak.py` (500), `test_soak.py` (200) | Section 9.5, using `scripted_provider.py` from L13-29. Stage 0 gets the baseline binary from phase 12's `scripts/compat/fetch_baselines.py --os <os> --out <dir>` (key `b0`). `soak.py` also accepts `--binary <path>` and `--hours <n>` and then runs against a sandbox home with that release binary (phase 14 C2, K50): the canary has no `qualification` feature (L13-01), so the `qualify.py signals` bar is reported as `not_applicable` and every other soak bar applies unchanged. Writes `measurements/soak-<ci\|real>-<os>.json` and, in stage 0, `measurements/legacy-tolerance-<os>.json` (9.4 group B). | `python3 -m unittest scripts/qualification/test_soak.py` passes (schedule generation, oracle diff, checkpoint JSON); a 20-minute smoke soak, including stage 0 with the B0 binary, passes on three OSes; a run with `--binary <release build without the feature> --hours 1` reports `signals` as `not_applicable` and every other bar as pass or fail, never as an error. |
| L13-25 | none (runs) | Section 9.5 runs: 5 h per OS in CI (2 h on FreeBSD 15.1 in the `freebsd` job); 72 h on the reference Mac and the Linux VM; 24 h on the Windows VM and on the FreeBSD 15.1 VM host. | Every checkpoint has zero settled-unowned processes and every 9.5 metric within its bar. |
| L13-26 | `qualification/evidence/*.json` (written by the run) | Section 9.6 procedures. | One passing evidence file per procedure and OS. |
| L13-27 | `dialog_processes_qual_tests.rs` (300) | Section 9.8. | `cargo test -p jcode-tui dialog_processes_qual` passes on three OSes; the two screen-reader evidence files of 9.6 R5 pass. |
| L13-28 | `qualification/report.md`, `report.json` (written by the run), `implementation/STATE.md` (Q1 entry, through phase 00) | Run `qualify.py measure`, `trace`, `signals` and `gate`; write the report; collect sign-off (11.1). | `qualify.py gate` exits 0 on the final run and the three sign-offs are recorded. |
| L13-29 | `scripts/qualification/scripted_provider.py` (250), `test_scripted_provider.py` (150) | An OpenAI-compatible endpoint (`/v1/chat/completions`, streaming) that plays a JSON script of turns: tool calls (name and arguments) and text, one item per request, in order; an unexpected request gets HTTP 500 and is recorded. Used by L13-06, the F15 check and the soak. | `python3 -m unittest scripts/qualification/test_scripted_provider.py` passes (ordered turns, tool-call framing, HTTP 500 on an extra request). Three OSes: `jcode login --provider openai-compatible --api-base http://127.0.0.1:<port>/v1` in a private home, then one `jcode run` turn whose script calls `bash` with `echo ok`; the transcript holds `ok`. |
| L13-30 | `.github/workflows/qualification.yml` (+70, within its 300: job `freebsd`), `tests/e2e/main.rs` (+1, `qual_freebsd`) | Run the Unix qualification suites in FreeBSD VMs (D15). Job `freebsd` has a matrix `release: ["15.1", "14.5"]`, uses `vmactions/freebsd-vm@v1` (`usesh: true`, `mem: 6144`, `cpu: 4`, `cache-after-prepare: true`), and `prepare` installs `rust cmake gmake pkgconf bash git python3 chromium` (a failed `chromium` install writes the `chrome=stub` script of phase 11 L11-17), sets `sysctl kern.ipc.shm_allow_removed=1`, creates the user `qual` (`pw useradd qual -m`) and installs the setuid fixture `install -o root -m 4755 target/debug/jcode-process-fixture /usr/local/bin/qual-suid-fixture`. The suites run as `qual`, never as root, because root ignores EPERM and reads every process (section 9.10). The step runs `cargo test --features qualification --test e2e qual_` and the `qual_*` crate tests of L13-11 to L13-19 as `qual`. The OS-specific methods are in section 8.1b. F22 and F23 run only where phase 06 builds the bridge and chatgpt-web on FreeBSD; where it does not, `traceability.json` carries `not_applicable` with that reason for the FreeBSD row. | A dispatch of `qualification.yml` shows the `freebsd` job green on both releases, `uname -r` in each log is `15.1-RELEASE` or `14.5-RELEASE`, `id -u` of the test step is not 0, and `qualify.py trace` resolves every FreeBSD row of 9.1 and 9.1b to a test that passed on its release. |
| L13-31 | `tests/e2e/qual_freebsd.rs` (450), `crates/jcode-process/tests/qual_freebsd_fork_race.rs` (300) | Section 9.10: one test or measurement for each of F-1, F-3 to F-9 in `qual_freebsd.rs`, F-2 in `qual_freebsd_fork_race.rs`, plus `adopted_zombies_are_reaped` and `reload_keeps_reaper`. Each writes its `measurements/freebsd-f<n>-<release>.json` line (4.4 shape). | `cargo test --features qualification --test e2e qual_freebsd` and `cargo test -p jcode-process --test qual_freebsd_fork_race -- --ignored` pass as user `qual` on 15.1 and 14.5; all nine `freebsd-f<n>-<release>.json` files exist for both releases and `qualify.py measure` accepts them; `qualify.py gate` applies the 9.10 bars. |
| L13-32 | `crates/jcode-process/tests/escape_rate.rs` (patch, within its 260), `crates/jcode-process/tests/qual_perf.rs` (patch, within its 450), `scripts/qualification/bars.json` (FreeBSD bars), `scripts/qualification/soak.py` (`--os freebsd`, within its 500) | In the `freebsd` job: run 7 on 15.1 and run 8 on 14.5 of section 9.3 (`JCODE_ESCAPE_RATE_N=10000`, `--ignored`, a second pass with `--argv-marker`, `cpu` stress by a `sh` loop on every core); `qual_perf` and `daemon_overhead.py --io` on 15.1 into `perf-ci-freebsd.json`; the 2 h soak of section 9.5 on 15.1 with stage 0 from `scripts/compat/fetch_baselines.py --os freebsd --out <dir>` (phase 12 L12-18; key `b0`). | `escapes-freebsd-15.1.json` and `escapes-freebsd-14.5.json` pass their bars (9.3 runs 7 and 8: 0 missed, `unattributed_reported` 0); `perf-ci-freebsd.json` passes the CI bars of 9.2; the 2 h soak ends with zero settled-unowned processes at every checkpoint and `qualify.py signals` passes on its home. |

Order: L13-01 and L13-02 first, then L13-03, L13-04 and L13-29. L13-05 to L13-19 run in the lanes of section 6. L13-20 to L13-22 run on the same commit as the suites. L13-23 runs after L13-20 to L13-22. L13-24 starts after L13-29; L13-25 and L13-26 run on the release candidate commit after L13-23 has fixed the defaults. L13-27 runs with the suites. L13-30 and L13-31 run with the suites, and L13-32 on the same commit as L13-20 to L13-22. L13-28 is last.

## 6. Parallel lanes, dependencies and locks

| Lane | Tasks | Needs | Notes |
| --- | --- | --- | --- |
| Seam | L13-01, L13-02, L13-03, L13-04, L13-29 | M3 | Everything else waits on L13-01 and L13-02. |
| Findings | L13-05 to L13-10 | Seam | One author per file. |
| Faults | L13-11 to L13-17 | Seam | L13-11 and L13-12 share the restart helper in `qual.rs`; changes to it go through the seam owner. |
| Security | L13-18, L13-19 | Seam | L13-18 reads every home the other lanes keep, so those lanes keep their homes as CI artifacts. |
| Measurement | L13-20 to L13-23 | Seam | Runs on idle runners; no other job shares the runner. The reference Mac runs nothing else during a run (load average recorded before and after). |
| Soak and real machines | L13-24 to L13-26 | Seam, L13-23 for the final runs | The real machines are locked for the run. |
| FreeBSD | L13-30 to L13-32 | Seam, L13-05 to L13-17 for their test names | One author. Uses the VM images only; no other lane shares them. |
| TUI | L13-27 | M3 | Independent of the seam. |
| Report | L13-28 | all | Single owner: the qualification lead. |

Locks: the qualification lead is the only writer of `scripts/qualification/bars.json` and `traceability.json`. Site call lines of failpoints (4.2) are patches to files owned by phases 01, 03 and 05 and are reviewed by those integrators. No Q1 task edits a phase file.

## 7. Configuration, migration, rollback and data scope

- **Configuration.** No new `[processes]` key. Tests use the existing `JCODE_PROCESSES_*` overrides (README 3.4) to shorten windows, for example `JCODE_PROCESSES_ORPHAN_GRACE=5s`, `JCODE_PROCESSES_SCAN_INTERVAL=2s`, `JCODE_PROCESSES_RETAINED_DEFAULT_TTL=30s`. L13-23 may change defaults (section 9.4).
- **Build feature.** `qualification` and `failpoints` are never enabled in release, preview or canary builds. L13-01 proves it, and phase 14 P1 repeats the `rg -a` check on the shipped binary.
- **Migration.** Q1 runs the phase 12 upgrade path once more as the first stage of every soak (section 9.5 stage 0), so the soak starts from a home that the baseline `314c250d67` binary has already leaked into.
- **Rollback.** Q1 runs the kill-switch test (L13-07) and the soak stage 6 (supervision off and on again with the ledger intact, D14).
- **Data scope.** Every test and soak uses a private `JCODE_HOME`, a private socket and `JCODE_TEST_SESSION=1` (AGENTS.md). Nothing reads or writes the user's `~/.jcode` or daemon. Homes are kept as CI artifacts for 14 days for L13-18 and then deleted. Real-machine runs use a dedicated macOS user, Linux user and Windows user, never the owner's account, except the multi-user CDP check, which needs a second account by design.

## 8. Failures, races, cancellation and security

### 8.1 Fault-injection suite

Every fault test ends with the oracle: zero settled-unowned processes, and every surviving token process is a member of a record in the state the row names. "Restart" means a new daemon on the same home without failpoints.

**Table A: daemon SIGKILL at each lifecycle point (L13-11).** Setup for each row: one session with a fixture tree (`tree 3` plus a token `sleep`), unless the row says otherwise.

| Point | Trigger | Expected after restart |
| --- | --- | --- |
| FP01 `register.after_reserve` | `tool:bash` | The record has `root: None`; the marker scan finds nothing; the record closes `Lost`. No token process exists, because the child never ran. |
| FP02 `register.after_spawn` | `tool:bash` | The marker scan finds the child; the record becomes `OrphanPending` (K17 rule 5); resuming the session in the window transfers it; a second run without resume terminates it at `orphan_grace` (`OrphanGraceExpired`). |
| FP03 `adopt_residual.before_write` | foreground `sleep 600 & exit 0` | The residual's members are found by the scan as members of the shell record; `OrphanPending`, then as FP02. |
| FP04 `terminate.after_terminating_write` | `destroy_session` | Rule 4: terminated at start (`SessionEnded`) within `termination_grace_ms + 1 s` of the reconcile. |
| FP05 `terminate.mid_grace` | `destroy_session` with an `ignore-term` member | Rule 4: the survivor is killed at start; the audit has one `reaped` line per record. |
| FP06 `terminate_owner.after_tombstone` | client close | Rule 4 by tombstone: terminated at start. |
| FP07 `transfer_owner.after_first_record` | `/clear` with two records | After restart and resume of the replacement session, both records are owned by it and alive; at no point after the restart are the two records owned by different sessions while both sessions exist (contract request C4); nothing is terminated before `orphan_grace`. |
| FP08 `retain.before_write` | `bg retain` | The record stays `Session`; it is not retained; it follows rule 5. The `bg retain` call reported an error to the agent before the kill, or the session sees no success. |
| FP09 `prepare_handoff.after_mark` | `reload` | No successor exists. Rule 0 does not apply (no live instance); rule 2 does not apply (not consumed); rule 5: `OrphanPending`; resume keeps the tree. |
| FP10 `consume_handoff.after_first_record` | `reload` | The next start treats every record of the dead successor token by rule 5; the tree is never signalled before `orphan_grace`. |
| FP11 `reconcile_startup.after_first_rule` | restart after FP02 | A second restart completes reconciliation; each record has exactly one decision line in the audit. |
| FP12 `graceful_stop.after_begin_shutdown` | `jcode server stop` | `Session` and `Server` records: rule 4 or 6 at the next start; `Retained`: re-adopted. |
| FP13 `sweep_expired.after_first_delete` | a closed record past `CLOSED_RECORD_KEEP` (offset clock) | The next sweep deletes the rest; no live process is touched; `jcode processes show` falls back to the audit (K09). |
| FP14 `session_ended.before_terminate_owner` | `destroy_session` | No tombstone exists; the session is not `Closed` by tombstone; rule 5: `OrphanPending`, terminated at `orphan_grace`. |
| FP15 `store.write` (`kill` action, 50th write) | 20 parallel `tool:bash` calls | Every record is in a state reachable by K17; zero settled-unowned after `orphan_grace`. |
| FP16 `reload.before_exec` (`kill`) | `reload` during a foreground run | As FP09, and the foreground run's tree is alive and `OrphanPending` (K18 made it `Detach` before the abort). |

**Table B: exec reload and storage (L13-12).**

| Case | Method | Expected |
| --- | --- | --- |
| Reload during a foreground run (K18, F43) | Session A runs `sleep 20; echo done` with a token child `sleep 600 &`; session B sends `reload` after a random delay of 0 to 2 s; 50 iterations per OS | Every iteration: the same identities after exec; one record owned by A; A receives the notice "`<command>` continued as task `<id>` after reload" exactly once; the task settles `Completed`, exit 0 (Unix) or `unknown` (Windows, K05). |
| Failed exec (K40) | FP16 `err:eio` | The old runtime keeps serving; every control is back on its previous drop action; `bg cancel` then kills the tree; the handoff file is deleted. |
| Windows reload | `reload` with a job-contained token child | The child is alive and owned after the successor starts; the job's `KILL_ON_JOB_CLOSE` is set again on the re-adopted record. |
| Disk full at `register` | Linux: `processes/` on a 2 MiB `tmpfs`; macOS: a 4 MiB RAM disk (`hdiutil attach -nomount ram://8192`, `diskutil erasevolume HFS+`); Windows: a 16 MiB fixed VHD made with `diskpart` (the runner user is an administrator); fill it with a ballast file | `tool:bash` fails with an error naming the ledger path; the oracle finds no token process (nothing started unowned, [03](03-ownership-ledger-and-supervisor.md) section 8 item 8). |
| Disk full during session end | Fill the disk after the tree is running, then `destroy_session` | The tree is terminated from the in-memory record even though the `Terminating` write fails; the audit gets `ledger_write_failed` when space returns. This is contract request C1 (section 11.2). |
| Disk full during member and audit writes | FP15 `err:enospc` on coalesced member writes and audit appends | Sampling and termination continue; no panic; one log line per minute at most. |
| Space returns | Delete the ballast | The next `tool:bash` succeeds without a restart. |
| Read-only ledger at start | `chmod 0500 processes` (Unix); a deny-write ACE through `icacls` (Windows) | The daemon serves; one notification names the path; every spawn is refused with that error; nothing starts unowned. |

**Table C: corrupt and partial records (L13-12, `qual_record_corpus.rs`).** A valid v1 record whose `root` matches a live token process is written in each form below; `reconcile_startup` runs with the real host.

| Form | Expected |
| --- | --- |
| Truncated at every byte offset of the valid record (generated in the test) | Valid `.bak` present: read from the backup. No `.bak`: quarantined; the live process is never signalled. |
| Zero-length primary | As truncated. |
| Primary missing, `.bak` present (the Windows window, `crates/jcode-storage/src/lib.rs:618-622`) | Read from `.bak`, never quarantined (K17 rule 1). |
| Primary and `.bak` both invalid | Quarantined under `records/quarantine/`; audited `quarantined`; nothing signalled. |
| Only a temporary file | Ignored; no record; the marker scan reports the process as unattributed, never signalled. |
| `schema: 2` record, or an unknown `owner` kind | Foreign: never signalled, rewritten or deleted. |
| v1 with unknown extra fields | Accepted; the fields are preserved on rewrite. |
| `owner_key` with `../` or `%2F` | Percent-encoded path stays inside `owners/`; no file outside `processes/` is created. |
| Windows rename-window stress | A writer thread rewrites one record 10000 times while a reader loads it 10000 times: zero not-found results and zero quarantines, on all three OSes. |

**Other fault rows.**

| Row | Method | Expected |
| --- | --- | --- |
| PID reuse (L13-13, F37) | Linux: the test re-executes itself under `unshare --user --map-root-user --pid --fork`, records a child, kills and reaps it, writes the old PID minus one to `/proc/sys/kernel/ns_last_pid`, and starts an unrelated `sleep`, which gets the old PID. macOS and Windows: start and reap short processes until the old PID recurs (bounded at 250000 spawns; the attempt count is recorded). | `reconcile_startup` closes the record `Lost`; `terminate_record`, `bg cancel` and offline `jcode processes kill` send nothing; the unrelated process is alive; `qual-signals.jsonl` has no line for it. |
| macOS check-to-kill window (L13-13) | 100000 `send` calls on live identities, timing from the identity read to the `kill` return | `measurements/pid-reuse-window-macos.json` with p50, p99 and max in microseconds, plus the observed PID reuse interval under a fork loop; both go to the residual-risk register (11.3). |
| Two daemons (L13-14, F39) | Two `jcode serve` on one home with two sockets | (a) Each lists the other's records as foreign; stop, retain and kill on a foreign record are `Refused`. (b) After SIGKILL of daemon A, daemon B's periodic pass applies K17 rows 4, 5, 3 and 6 to A's records. (c) 100 concurrent starts of two daemons over a home with 20 dead-instance records: the audit has exactly one decision line per record. (d) `jcode server stop` of A leaves B's records and processes alone. (e) A exec-reloads while B reconciles: B skips the marked records (row 0). |
| Clock jumps (L13-15) | Offset file: +8 d, +1 h, -1 d, +1 h during a grace period. Linux only: `sudo date -s @<now+90000>` with NTP off, restored after. | +8 d: retained records expire with one `RetentionExpired` notice each (early expiry is allowed and notified, [03](03-ownership-ledger-and-supervisor.md) section 8 item 7). +1 h: `OrphanPending` records end with `OrphanGraceExpired`. -1 d: nothing expires; a new retention is still capped at `retained_max_ttl` from the jumped clock. Jump during grace: the grace length stays within ±200 ms of `termination_grace_ms`. A handoff mark that expires early falls to rule 5, never rule 4. |
| Unresponsive (L13-16, F40) | `qual_unresponsive_members_are_killed`: 20 `ignore-term` and 20 `stop-self` members in one session; Windows: a console child that ignores Ctrl+Break and a GUI-subsystem child | Session end, retention expiry, `hot_action = "terminate"` and daemon stop each leave zero members within `termination_grace_ms + kill_reserve + 250 ms`; daemon stop completes within `daemon_exit_budget_ms + 600 ms` (S2 gate). The 512-process claim of 9.2 is tested by `qual_daemon_stop_with_512_processes`: 10 sessions, 512 owned token processes in all, 20 of them `ignore-term`; daemon stop completes within `daemon_exit_budget_ms + 600 ms` and the oracle finds zero settled-unowned processes. |
| Escapes (L13-17, F10, F11) | Through the real bash tool: `setsid sleep 600` (Linux), `perl -MPOSIX -e 'POSIX::setsid(); exec "sleep", "600"' &` (macOS), `( (sleep 600 &) & )`, `nohup sleep 600 & disown`, `env -i` variants, a Python double fork with `os.setsid()`, the same with `cd /` before the second fork; Windows: `start /B`, a breakaway request, and `wmic process call create` or `Invoke-CimMethod Win32_Process Create`; the incident command (headless Chrome with a fixed `--remote-debugging-port=9222` and its crashpad handler) where Chrome exists | Asserted: every marked or cwd-marked case is owned and dies at session end on its OS; the unmarked cases are asserted on Linux with a cgroup leaf and on Windows for job-created processes; Chrome and every `chrome_crashpad_handler` whose `--database` is under the profile are gone 3 s after session end. Measured: the macOS unmarked `cd /` case and the Windows WMI case (owned, reported unattributed, or missed), written to `measurements/escapes-<os>.json`. |
| Spawn after session end (K46) | L13-06 `qual_spawn_after_session_end_is_refused` | No process survives and the tombstone stays. |
| Kill switch (D14) | L13-07 `qual_kill_switch_blocks_automatic_terminate_only` | Automatic terminates become `would_terminate`; `UserCancel` still terminates. L13-07 `qual_kill_switch_allows_spawn_for_ended_session_with_would_refuse`: the K46 spawn is allowed and audited as `would_refuse`. L13-07 `qual_kill_switch_off_period_escapees`: marked escapees of the off period are terminated after re-enable; unmarked ones are measured. |

### 8.1b FreeBSD methods (L13-30)

The tables of 8.1 apply on FreeBSD with these method changes. Expected outcomes are unchanged.

| Row | FreeBSD method |
| --- | --- |
| PID reuse (F37, F-4) | As macOS: start and reap short processes until the old pid recurs (bounded at 250000 spawns; the attempt count is recorded). The test also steps the clock by +1 h with `date` and asserts that a live process still matches by `ki_start - kern.boottime`, and that a process with a different `ki_start - kern.boottime` and the same pid does not match. |
| Check-to-kill window (F-4) | The macOS 100000-call measurement, for `kill(2)` sends only, into `pid-reuse-window-freebsd.json`. Sends through `PROC_REAP_KILL` are not timed, because they match by membership. |
| Disk full at `register` | `mdconfig -a -t malloc -s 4m` gives `md0`, then `newfs -U /dev/md0`, `mount /dev/md0 <processes dir>` and a ballast file (INFERRED from the man pages; the test checks that `mount` succeeds and fails the setup otherwise). |
| Read-only ledger | `chmod 0500 processes`, as on the other Unix systems; the test user is not root, so the mode is enforced. |
| Clock jumps | The offset file, plus a real `date` step with `date <yyyymmddHHMM.ss>` run by the job as root outside the `qual` user, restored after. Run only in the VM, never on a shared host. |
| Escapes | `( (sleep 600 &) & )`, `nohup sleep 600 & disown`, `env -i` variants, and a `python3` double fork with `os.setsid()`, with and without `cd /` before the second fork. There is no `setsid` or `perl` assumption. Asserted: every case, marked or not, is a member of its record's reaper subtree and dies at session end. |
| Unresponsive | 20 `ignore-term` and 20 `stop-self` members; `PROC_REAP_KILL` with `SIGKILL` ends stopped processes too. |
| Two daemons (F39) | Two `jcode serve` as `qual` on one home; the second `PROC_REAP_ACQUIRE` is in its own process and does not conflict. |
| Reload during a foreground run (K18) | As Unix; the test asserts `procctl(PROC_REAP_STATUS)` of the daemon pid reports the reaper still owned after the `exec`. |

### 8.2 Security review

| # | Property | Check | Bar |
| --- | --- | --- | --- |
| 1 | Signals reach only identity-matched owned processes | L13-18: `qualify.py signals` over every kept home; the static check `rg -n "libc::kill\b\|killpg\|TerminateProcess\|TerminateJobObject\|send_unchecked\|signal_group_unchecked" crates src --glob '!crates/jcode-process/**' --glob '!**/*_tests.rs' --glob '!**/tests/**'` | Every signal line has `identity_matched: true` and a ledger `record_id`; the static check prints nothing; inside `jcode-process`, every `send_unchecked` and `signal_group_unchecked` caller is listed with its reason in `bars.json` and the list does not grow. |
| 2 | Ledger and handoff permissions | `qual_permissions.rs` after a full lifecycle (register, terminate, reload, audit rotation) | Unix: `processes/` and every subdirectory 0700; every regular file (records, `.bak`, tombstones, instances, leases, locks, audit, handoff, `legacy-scan.json`) 0600. Windows: every file's DACL grants access only to the owner SID, `SYSTEM` and `Administrators`, and no ACE names `Everyone`, `Users` or `Authenticated Users`. Phase 03 states modes only for records, tombstones and directories, so this is contract request C2 (11.2). |
| 3 | Command-line redaction | `qual_security.rs`: commands carrying `DB_PASSWORD=qualsecret1`, `Authorization: Bearer qualsecret2`, `https://u:qualsecret3@example.invalid/`, `sk-qualsecret4`, `--password qualsecret5` and `--token=qualsecret6`; then a byte search of the home, the daemon log, `jcode processes list --json`, `show`, captured wire events, notification payloads and the telemetry payload capture | Zero occurrences of `qualsecret1` to `qualsecret6`. Phase 03 redacts the first four forms; the two flag forms are contract request C3 (11.2). |
| 4 | CDP endpoint | `qual_security.rs` with the managed browser: list the browser's listening sockets (`lsof -nP -iTCP -sTCP:LISTEN`, `ss -ltnp`, `Get-NetTCPConnection -State Listen`); connect to `[::1]:<port>` and the LAN address; send `Host: evil.example`; open a WebSocket with `Origin: https://evil.example`, with no `Origin` and with the same origin; read the browser argv; stat the profile | Listener only on `127.0.0.1`; the other addresses refuse; the Host request is rejected; the evil Origin gets 403 and the other two get 101; argv has none of `--remote-allow-origins`, `--remote-debugging-address`, `--remote-debugging-pipe`, `--no-sandbox`; the profile is 0700 on Unix and owner-only on Windows ([07](07-managed-browser-endpoint.md) section 8). The multi-user exposure is checked on a real machine (9.6 R4). |
| 5 | Offline CLI safety (K14) | `qual_security.rs`: with a live daemon, run `jcode processes kill <id>` with `--socket` pointing at a missing path and the same home; run `jcode server stop --force`'s fallback sweep while a second live daemon owns records; then SIGKILL the first daemon and run the offline kill | The first two refuse with `LiveInstance` and signal nothing (signal log empty for those records); the last terminates identity-checked and the record reads `Reaped`. |
| 6 | User-handoff processes are never signalled (K23) | Static: every `user-handoff` entry in `scripts/raw_spawn_allowlist.json` names a site that does not call `register`. Runtime on Linux: a PATH shim `xdg-open` (resolved by name, `crates/jcode-desktop-open/src/lib.rs:202`) that starts a token `sleep 600` and exits; open a file from a session, end the session, stop the daemon, restart, run `jcode processes reap --legacy` | The token process is alive at the end, appears in no record and in no legacy list, and has no signal line; the test then kills it itself. |
| 7 | Owner check on every control surface (F41) | `qual_owner_checks.rs`: sessions A and B each own a token tree. From A as an agent: `bg cancel`, `bg retain`, `bg release`, `bg status` with B's task id; the runtime `background_cancel` command. As a user client of A: `/processes` stop on B's record (allowed by design, [10](10-user-client-and-api-surfaces.md) section 3.2). Over the wire, the harness API, the Rust SDK and the TypeScript SDK: stop on a record of a second live daemon. `ShutdownServer` on the debug socket. | Agent actions on B's records are refused with an error that names `/processes`, the tree is alive, and the audit has `refused`; user actions on B's records succeed; actions on a live foreign instance's records are `Refused` on every surface; `ShutdownServer` is accepted only on the owner-only main socket; the main socket file is 0600 (Unix). |

## 9. Surface contracts and acceptance

### 9.1 Traceability matrix

Columns: the owner milestone and closing tasks (from [FINDINGS](FINDINGS.md) and the owner phase), the owner's named tests (phase file and line; "cases" means lettered cases that L13-04 binds to function names), the Q1 real-binary check, and the OS. "3" means macOS, Linux and Windows. Every Q1 check is in `tests/e2e/` unless a crate path is given. `qualify.py trace` (L13-04) fails Q1 when any listed test did not run and pass on its OS.

| ID | Owner, closing tasks | Owner tests | Q1 check | OS |
| --- | --- | --- | --- | --- |
| F01 | B2: L04-06, L04-07, L04-23; L01-14, L03-07 | S1 `ownership::foreground_grandchild_becomes_session_residual`, S1w `bash_windows_tests::foreground_job_member_becomes_residual`, S2 to S4 ([04](04-shell-execution-ownership.md) section 9) | `qual_shell::qual_cmd_amp_child_becomes_residual_and_dies_at_session_end` | 3 |
| F02 | S1: L05-02 to L05-04; L04-12, L03-06 | `cancel_session_stops_only_that_sessions_tasks`, `cancel_session_is_bounded_by_its_budget` ([04](04-shell-execution-ownership.md) L04-12); cases of L05-02 to L05-04 ([05](05-session-and-server-lifecycle.md) lines 176-178) | `qual_session_end::qual_every_session_end_path_stops_owned_tree` (every D2 and K22 path a daemon serves: client close, `/quit`, worker stop, idle reap, `destroy_session`, `jcode run` exit, `jcode repl` exit, group-transfer eviction, inline subtask end, ambient cycle end, overnight end, crash confirmed) | 3 |
| F03 | B3: L04-08 to L04-10 | S6 `turn_streaming_mpsc_handoff_tests::turn_cancel_kills_a_running_bash_tree`, S7, S21 | `qual_shell::qual_turn_cancel_kills_foreground_tree_and_keeps_background` | 3 |
| F04 | S2: L05-05, L05-16 | cases of L05-05 (`server/shutdown_tests.rs`) | `qual_daemon_exit::qual_sigterm_idle_and_temp_exit_stop_owned_trees` (SIGTERM, SIGINT, SIGHUP, idle exit, `JCODE_TEMP_SERVER` exit; `Retained` survives) | 3 (signals: macOS, Linux; Windows: Ctrl+Break) |
| F05 | B3: L04-11, L04-24; L03-24 | S8, S9, S20 ([04](04-shell-execution-ownership.md) section 9) | `qual_shell::qual_reload_keeps_idle_auto_backgrounded_bash_owned` | 3 |
| F06 | B1: L04-05 | `background/tests/ownership.rs::every_registration_path_records_its_processes` | `qual_shell::qual_every_task_record_has_root_identity` (every record from `tool:bash`, `bg`, batch and `!cmd` has `root` with a start time) | 3 |
| F07 | B4: L04-13 | S15 `detached_cancel_after_leader_exit_kills_the_group`, `planted_status_file_pid_is_never_signalled`, `legacy_status_files_are_never_signalled` | `qual_shell::qual_detached_records_expire_and_follow_group` | 3 |
| F08 | B4: L04-14 | S12 `background::timeout_kills_term_ignoring_children`, S13 `background::retained_*`, `null_lifetime_means_session` | `qual_shell::qual_run_in_background_default_lifetime_is_session` | 3 |
| F09 | B1: L04-04; L01-14 | S10 `ownership::aborting_the_call_before_any_await_kills_the_tree`, `spawn_contain::record_reserved_before_child_runs` | `qual_shell::qual_aborted_tool_future_kills_tree` (client disconnect before the first poll) | 3 |
| F10 | T5: L02-12 to L02-15; L04-22 | `escapes::*`, `linux_subreaper::unmarked_double_fork_attributed_by_cgroup`, `lineage_macos::late_track_misses_only_unmarked_setsid_grandchild` ([02](02-lineage-tracking.md) section 5) | `qual_escapes::qual_shell_escapes_are_owned_and_ended`, plus section 9.3 | 3 |
| F11 | X2: L01-09, L01-11, L01-12, L01-14 | `windows_job::terminate_kills_tree`, `windows_job::kill_on_close_fires_when_owner_process_dies`, `windows_job::breakaway_request_does_not_escape` ([01](01-process-primitives-crate.md) section 5) | `qual_escapes::qual_windows_job_contains_tree_and_breakaway` | Windows |
| F12 | G1: L00-05, L00-06, L00-08, L00-10; L04-23 | `bash-process` cohort shows `cancelling_a_timeout_promoted_shell_stops_its_children` ran ([00](00-engineering-standards-and-governance.md) section 9.3) | `qualify.py trace`: every row of this table executed on its OS | 3 |
| F13 | S3: L05-08, L05-09, L05-15 | cases of L05-09 (`process_lifecycle_faults.rs`) | `qual_daemon_exit::qual_restart_after_sigkill_reconciles_records`, and table A | 3 |
| F14 | S1: L05-03, L05-09, L05-11 | cases of L05-03 and L05-09 | `qual_session_end::qual_bypass_paths_end_sessions` (unclaimed detached source, disk-only close, crash relabel, idle reaper busy lock) | 3 |
| F15 | S5: L05-13, L05-14 | cases of L05-13 and L05-14 | `qual_session_end::qual_overnight_and_ambient_error_paths_end_sessions` (scripted provider: normal end, cancel, `record_event` error, lost claim) | 3 |
| F16 | S4: L05-10, L05-11, L05-17; L04-12 | `transfer_session_rekeys_tasks_without_touching_the_ledger`; cases of L05-11 | `qual_session_end::qual_resume_and_clear_carry_ownership` | 3 |
| F17 | O3: L03-08, L03-13 | none named; L03-08 is a build and `rg session_active_pids` check ([03](03-ownership-ledger-and-supervisor.md) section 6) | `qual_session_end::qual_server_mode_records_every_process_per_session` (two sessions on one daemon each own distinct records with their own roots; `rg -n session_active_pids crates src scripts architecture` is empty) | 3 |
| F18 | D2: L08-04 to L08-06 | cases of L08-04 to L08-06 ([08](08-scratch-isolation-and-retention.md) section 5) | `qual_browser::qual_scratch_is_per_session_and_prune_respects_live_holders`; `qual_scratch_race.rs` (9.4) | 3 |
| F19 | S5: L05-03, L05-12 | cases of L05-12 | `qual_session_end::qual_swarm_worker_end_stops_worker_tree` (coordinator stop, idle reap with a busy lock, inline subtask Ok and Err) | 3 |
| F20 | V1: L06-01 to L06-05 | cases of L06-02, L06-04, L06-05 ([06](06-service-and-provider-processes.md) V1 completion gate, section 11) | `qual_services::qual_pooled_mcp_stops_at_idle_and_after_crash` (K27 idle stop with no lease; SIGKILL then restart: rule 6) | 3 |
| F21 | V2: L06-06 | cases (a) to (d) of L06-06 | `qual_services::qual_claude_cli_tree_ends_with_session` | 3 |
| F22 | V3: L06-07 | cases of L06-07 | `qual_services::qual_bridge_daemon_stops_on_session_close` | macOS, Linux |
| F23 | V3: L06-08, L06-09 | cases of L06-08, L06-09 | `qual_services::qual_chatgpt_web_chrome_and_crashpad_reaped`; `qual_crashpad_rate.rs` (9.4) | macOS, Linux |
| F24 | V3: L06-10 | case of L06-10 (`tool/lsp_tests.rs`) | `qual_services::qual_lsp_grandchild_dies_with_server` | 3 |
| F25 | B5: L04-16 | S16 `input_shell_*` | `qual_shell::qual_input_shell_is_owned_and_bounded` | 3 |
| F26 | V3: L06-11 | cases of L06-11 | `qual_services::qual_observer_hook_is_bounded_and_owned` | 3 |
| F27 | V3: L06-12 to L06-15, L06-17 | cases of L06-12 to L06-14; `check_raw_spawns.py --report --json` | `qual_services::qual_low_risk_spawn_sites_are_owned` (selfdev build queue, debug testers, SDK launch); the enforcing raw-spawn checker has zero `pending` entries (K39) | 3 |
| F28 | X3: L01-16 to L01-21 | `manifest::no_process_helper_copies`, `legacy_platform::*` | `cargo test -p jcode-process --test manifest no_process_helper_copies` on the Q1 commit; `python3 scripts/check_raw_spawns.py` exits 0 | Linux (static) |
| F29 | W1, W3: L07-01 to L07-07, L07-10, L07-12 | `managed_browser/live_tests.rs` (L07-07) | `qual_browser::qual_managed_browser_endpoint_is_session_owned` (two sessions get different ports; the browser dies at session end and at idle); 8.2 row 4; REA check 9.6 R3 | 3 |
| F30 | W2: L07-08, L07-09 | `browser_managed_tests.rs`, `bash_browser_advisory_tests.rs` | `qual_browser::qual_hand_launched_browser_gets_advisory` (the incident command gets the advisory; `DEFAULT_SYSTEM_PROMPT` names `cdp_endpoint`) | 3 |
| F31 | U2: L10-06 to L10-11 | `tests/cli_processes.rs`, `dialog_processes_tests.rs` ([10](10-user-client-and-api-surfaces.md) line 659) | `qual_surfaces::qual_processes_cli_and_wire_agree` (CLI `list --json` `processes` array, wire list and `/processes` rows name the same records, and the CLI and wire `supervision_enabled` agree) | 3 |
| F32 | R1 to R3: L09-01 to L09-10 | `tests/governance.rs`, `tests/ports.rs` cases ([09](09-resource-governance.md) line 256) | `qual_surfaces::qual_hot_cap_and_port_governance_end_to_end` (busy loop in an idle session notified after `hot_window`; the 33rd task refused; a listening port shown) | 3 |
| F33 | M2 (phase 12); discovery is phase 03 L03-11 (all five sources, including K24 bridge daemons and chatgpt-web profile holders) | L03-11 fake-legacy tests; M2's upgraded-install tests (deliverable requested in 11.3) | soak stage 0 (9.5): leaks made by the `314c250d67` binary are listed as `legacy` with one notice, never killed by default, and stopped by `jcode processes reap --legacy` | 3 |
| F34 | X2: L01-04 to L01-09, L01-23 | `identity_tests::*`, `snapshot_tests::fixture_tree_enumerated`, `containment_tests::parent_death_kills_child_when_spawner_thread_process_exits` | covered by `qual_pid_reuse.rs` and table A | 3 |
| F35 | G2: L00-09; L01-03, L02-04, L03-20, L04-18 to L04-21 | `python3 -m scripts.architecture.check` scoped commands ([00](00-engineering-standards-and-governance.md) L00-09) | `python3 -m scripts.architecture.check --changed-from 314c250d67` restricted to the files this plan touched prints no `extraction missing`, `exception missing` or header error | Linux |
| F36 | G1: L00-06, L00-08 | `python3 tests/test_ci_workflow_guards.py`; `windows-latest` summary includes `signal_detached_process_group_terminates_descendant_tree` | `qualify.py trace` on the Windows summaries | Windows |
| F37 | O4: L03-10, L03-14; L04-13; L01-04, L01-11 | `spawn_contain::send_refuses_mismatched_identity`, `identity_tests::pidfd_rejects_reused_identity`, `planted_status_file_pid_is_never_signalled` | `qual_pid_reuse::reused_pid_is_never_signalled` (real reuse, 8.1) | 3 |
| F38 | S2: L05-06, L05-07 | cases of L05-07 | `qual_daemon_exit::qual_server_stop_force_sweeps_every_group` (MCP, bash and setsid children in their own groups; a SIGSTOPped daemon is killed after the budget; the drain is not cut) | 3 |
| F39 | O4: L03-15; L03-10, L03-24 | cases (a) to (d) of `tests/multi_daemon.rs` | `qual_multi_daemon::*` (8.1) | 3 |
| F40 | X2: L01-12, L01-14 | `terminate_real::term_ignoring_member_is_killed_after_grace`, `terminate_real::stopped_member_is_killed`, `terminate_real::job_terminated_after_grace` | `qual_unresponsive::*` (8.1) | 3 |
| F41 | U2: L10-10 | `bg_cancel_refuses_other_sessions_task` ([10](10-user-client-and-api-surfaces.md) L10-10 and section 10; phase 04 S14 uses the same name) | `qual_owner_checks::qual_agent_cannot_act_on_another_sessions_record` (8.2 row 7) | 3 |
| F42 | S2: L05-16 | `daemon_does_not_share_the_client_console`, `ctrl_break_runs_graceful_stop`, `close_logoff_shutdown_routine_blocks_until_stopped` | `qual_daemon_exit::qual_windows_daemon_outlives_client_console` (CI); real console close, logoff and shutdown (9.6 R1) | Windows |
| F43 | S4: L05-10; L04-24 | `reload_keeps_foreground_sleep_of_another_session`, `prepare_handoff_precedes_task_abort`, `reload::foreground_sleep_survives_reload_triggered_by_another_session` | table B row 1 (50 iterations), FP16 | 3 |
| F44 | S4: L05-17 | case of L05-17 | `qual_session_end::qual_debug_clear_rekeys_and_keeps_ownership` (the map holds the new id only; the child is owned by the new id and dies when that session ends) | 3 |

### 9.1b FreeBSD traceability rows (D15)

Columns as 9.1. `qualify.py trace` resolves each row on FreeBSD 15.1 and 14.5. "Owner" names the phase and module that carries the FreeBSD branch.

| ID | D15 guarantee | Owner | Q1 check | OS |
| --- | --- | --- | --- | --- |
| FB01 | Identity `(pid, ki_start)`, boottime-delta rule | phase 01 `identity.rs` | `qual_pid_reuse` (8.1b), `qual_freebsd::f4_*` | FreeBSD |
| FB02 | Snapshot: argv, env, cwd, exe, fds through `KERN_PROC_*`; `Degraded` on failure | phase 01 `snapshot/freebsd.rs`, `snapshot/fds.rs` | `qual_freebsd::f5_*`, `qual_shell` | FreeBSD |
| FB03 | Containment by `setsid` and `setpgid` | phase 01 `containment/unix.rs` | `qual_shell`, `qual_escapes` | FreeBSD |
| FB04 | Terminate: TERM then KILL, `PROC_REAP_KILL` loop, EPERM members `Unattributed` | phase 01 `terminate.rs`, phase 02 `lineage/freebsd_reaper.rs` | `qual_freebsd_fork_race::f2_*`, `qual_freebsd::f3_*`, `qual_faults_kill` | FreeBSD |
| FB05 | Lineage: reaper subtree, `GETPIDS` sweep, kqueue exit events, periodic scan | phase 02 `lineage/freebsd_reaper.rs`, `scan.rs` | `qual_escapes`, 9.3 runs 7 and 8, `qual_freebsd::f6_*` | FreeBSD |
| FB06 | Ledger modes 0600 and 0700 | phase 03 | `qual_permissions` | FreeBSD |
| FB07 | Shell runner, residual adoption, per-pid reaping of adopted zombies | phase 04 `bash.rs`, `reap_claims.rs` | `qual_shell`, `qual_freebsd::adopted_zombies_are_reaped` | FreeBSD |
| FB08 | Reload handoff: kqueue `NOTE_EXIT` wait, identity through `jcode_process::identity`, reaper kept across `exec` | phase 05 `reload_state.rs`, `claude_live.rs` | `qual_faults_reload`, `qual_freebsd::reload_keeps_reaper` | FreeBSD |
| FB09 | Session end | phase 05 | `qual_session_end` | FreeBSD |
| FB10 | Managed browser: sysctl check, actionable error, supervision | phase 07 | `qual_browser`, `qual_freebsd::f9_*`, R7 | FreeBSD |
| FB11 | Governance and ports: `ki_runtime`, `ki_rssize`, listening sockets from `kf_sa_local` | phase 09 `governance.rs`, `ports/freebsd.rs` | `qual_perf`, `qual_freebsd::f5_*`, `qual_freebsd::f7_*` | FreeBSD |
| FB12 | Scratch: `open_paths` through `snapshot::fds` | phase 08 `scratch_maintenance.rs` | `qual_scratch_race` | FreeBSD |
| FB13 | Compat, legacy discovery and rollback; no new wire or ledger format | phases 11 and 12 | phase 11 L11-17 run, phase 12 L12-18 to L12-20 runs | FreeBSD |

### 9.2 Performance budgets

How measured: each probe runs 3 times on an idle host; the bar applies to the median of the three p99 values. Every line records `cores`, `os_version` (4.4). Hosts: the GitHub-hosted `ubuntu-latest`, `macos-latest` and `windows-latest` runners (`host: "ci"`, files `perf-ci-<os>.json`; the FreeBSD 15.1 VM of L13-30 writes `perf-ci-freebsd.json`), and the 18-core audit Mac (`host: "reference"`, file `perf-ref-macos.json`). A bar marked "CI" applies on all three runners; "ref" applies on the reference Mac. The baseline for regressions is the `314c250d67` build on the same host.

| Metric | Probe | Bar |
| --- | --- | --- |
| Spawn overhead: `OwnedCommand` with the real registrar and ledger minus raw `Command`, 2000 spawns of the fixture `exit 0` | `qual_perf::spawn_overhead` | p50 ≤ 15 ms and p99 ≤ 40 ms on CI (macOS pays `F_FULLFSYNC` per durable write, 3.1); p50 ≤ 8 ms on ref |
| `tool:bash` `echo hi` round trip through the daemon, 500 calls | `daemon_overhead.py --bash-latency` | p50 regression against the baseline ≤ max(10 %, 15 ms) |
| Supervisor idle cost: 10 sessions, 512 owned sleeping processes, 10 min, supervision on minus off | `daemon_overhead.py` | mean CPU ≤ 0.5 % of one core; worst 10 s window ≤ 3 %; RSS delta ≤ 24 MiB; open descriptors ≤ 2048 + 64 on Linux (pidfd cap, [02](02-lineage-tracking.md) section 8 item 5) and ≤ 64 more elsewhere |
| Phase 09 section 4.4 operations (sample 30 µs per process, `sample()` 15 ms at 512, port scan 200 µs per process and 5 ms per pass on Windows, refresh 100 ms, `CpuWindow` under 2 KiB) | `governance_cost_probe` `--ignored` (L09-11) | each phase 09 budget, CI and ref |
| `scan_once` over the host table plus 2000 fixture sleeps | `qual_perf::scan_cost` | p99 ≤ 100 ms CI, ≤ 60 ms ref; full-detail reads ≤ the candidate count |
| Tracker sweep with 1024 members (the 500 ms sweep) | `qual_perf::tracker_sweep` | p99 ≤ 5 ms per sweep; `stats().sweep_ms_p99` agrees within 1 ms |
| Record-lock hold ([03](03-ownership-ledger-and-supervisor.md) line 235) | `qual_perf::lock_hold` (20 threads, 10000 mutations) | hold p99 minus fsync p99 ≤ 5 ms; no wait over 2 s |
| Record size | `qual_perf::record_size` | ≤ 4 KiB with 16 members; ≤ 128 KiB at the 1024-member cap |
| Ledger IO | `daemon_overhead.py --io` (Linux `/proc/<pid>/io`, macOS `fs_usage` on ref, Windows `GetProcessIoCounters`, FreeBSD `ps -o oublk` of the daemon) | durable writes per `tool:bash` call ≤ 4; zero ledger writes in 10 idle minutes without member change |
| Ledger growth | soak (9.5) | audit stays under its caps (8 MiB per day, 64 MiB total); `records/` ≤ 10 MiB at every checkpoint |
| Daemon stop with 512 processes, 20 of them TERM-ignoring | `qual_unresponsive::qual_daemon_stop_with_512_processes` (L13-16) | ≤ `daemon_exit_budget_ms` + 600 ms |

A missed bar blocks Q1. The owning phase fixes the cause, or the root changes the bar in this file with the measurement and a reason; a bar never changes without a new measurement.

### 9.3 Escape rate

`cargo test -p jcode-process --test escape_rate -- --ignored --nocapture` with `JCODE_ESCAPE_RATE_N=10000` ([02](02-lineage-tracking.md) section 4.7), plus a second pass with `--argv-marker`.

| Run | Host | Stress | Cgroup leaf | Bar |
| --- | --- | --- | --- | --- |
| 1 | `macos-latest` and ref | none | n/a | 0 missed of 10000 |
| 2 | `macos-latest` and ref | `cpu` | n/a | ≤ 10 missed of 10000 (0.1 %) |
| 3 | `ubuntu-latest`, `cgroup-delegated` step | none | yes | 0 missed |
| 4 | `ubuntu-latest`, `cgroup-delegated` step | `cpu` | yes | 0 missed |
| 5 | `ubuntu-latest`, default step | none | no | `caught + unattributed_reported == n`; `signals_to_unattributed == 0` |
| 6 | `ubuntu-latest`, default step | `cpu` | no | as run 5 |
| 7 | FreeBSD 15.1 VM (L13-32) | none | n/a (reaper subtree) | 0 missed of 10000 |
| 8 | FreeBSD 14.5 VM (L13-32) | `cpu` | n/a (reaper subtree) | 0 missed of 10000 after the `PROC_REAP_KILL` loop (F-2 measures the first pass) |
| Marked pass | every run | as the run | as the run | 100 % caught |

On FreeBSD the reaper subtree owns every descendant created after `PROC_REAP_ACQUIRE`, marked or not, so runs 7 and 8 need no `Unattributed` allowance: `unattributed_reported` must be 0 there. The K42 `Unattributed` rate is `unattributed_reported / n` of runs 5 and 6; the report publishes it per host. It has no upper bar because an unmarked escape without a leaf is unattributable by design; the bar is that each one is reported and none is signalled. On Linux the default install has a leaf whenever a user manager exists ([01](01-process-primitives-crate.md) `bootstrap_user_scope`), which the soak checks on the Linux VM (`cgroup_leaf: true` in every soak record).

If a bar is missed: Q1 stops. The JSON and the missed trials' snapshots go to the phase 02 T5 owner, who fixes the tracker and reruns the full N. If run 2 still misses after that fix, the root may raise the macOS stressed bar only by amending README D10 with the measured rate, adding it to the residual-risk register (11.3) and to phase 14's release notes; Q1 never passes on an unrecorded miss.

### 9.4 Defaults and constants

Decision rule for every row: a default is confirmed when its measurement meets the row's rule on all three CI runners and on the reference Mac. Otherwise the default becomes the value the rule computes, in one change (L13-23). Policy rows with no performance meaning are confirmed against the incident data and the soak.

**Group A: README section 3.4 and D12.**

| Key | Proposed | Measurement | Rule |
| --- | --- | --- | --- |
| `supervision` | `true` | soak leak bar and 9.2 | confirmed when both pass |
| `termination_grace_ms` | 3000 | time from SIGTERM to exit, p99, for headless Chrome, a vite or `python -m http.server` dev server, `node`, `cargo build`, and the phase 06 MCP fixtures | grace = max(3000, p99 × 1.5 rounded up to 500 ms), at most 10000 |
| `daemon_exit_budget_ms` | 5000 | stop time of 10 sessions with 5 trees each plus the save drain | budget ≥ grace + `kill_reserve` + drain p99; on Windows the close event cap (4 s, [05](05-session-and-server-lifecycle.md) L05-16) is checked separately in 9.6 R1 |
| `retained_default_ttl`, `retained_max_ttl` | 24h, 7d | incident: leaks ran 2 to 3.5 days (Chrome) and 8 days (wrappers), README section 1; soak retain and extend counts | confirmed when every soak retention ends by TTL or user action and no soak workload needed more than one extension |
| `orphan_grace` | 15m | time from daemon SIGKILL to restart and resume in table A and the soak; the CLI-SIGKILL survivor lifetime ([05](05-session-and-server-lifecycle.md) line 33) | grace ≥ 3 × restart-to-resume p99 and ≤ 60m; the survivor lifetime must be ≤ `orphan_grace` + `scan_interval` + 5 s |
| `scan_interval` | 30s | `scan_once` cost (9.2) and time to find a marked orphan | scan CPU ≤ 0.2 % of one core at the interval on ref; detection ≤ interval + 1 s |
| `max_tasks_per_session`, `max_processes_per_session` | 32, 512 | per-session peaks in the soak and in real workloads (a monorepo dev server plus a managed browser) | default ≥ 2 × the observed p99 peak, and `governance_cost_probe` stays in budget at the default |
| `hot_cpu_percent`, `hot_window` | 80, 10m | false notifications on a legitimate corpus in an idle session (a 15-minute `cargo build`, a test watcher, a dev server under reload); detection time of the incident's spinning Chrome replay | zero false notifications on the corpus and detection within `hot_window` + one sample |
| `hot_action` | `notify` | policy | confirmed |
| `legacy_orphans` | `notify` | phase 12 M2 corpus and soak stage 0 | stays `notify` unless the non-jcode false-positive count is zero on every host, and even then it stays `notify` (D13: never auto-kill by default) |
| `scratch_per_session`, `scratch_retention` | `true`, 7d | scratch size growth in the 72 h soak | confirmed when total scratch stays below 2 GiB and no live entry is pruned |
| `browser_idle_timeout` | 10m | gaps between managed-browser uses within a session in the soak and the scripted research workload; idle Chrome CPU | the shortest value ≥ the p95 reuse gap, within 1m to 24h (K30) |
| `mcp_idle_timeout` | 10m | cold start of the phase 06 fixtures and, on ref, of the locally configured MCP servers; lease gaps in the soak | the shortest value ≥ the p90 lease gap and ≥ 20 × cold-start p99 |

**Group B: constants handed to phase 13.**

| Constant | Owner | Measurement | Rule |
| --- | --- | --- | --- |
| 500 ms sweep, 1024 member cap, 4096-event channel, 256-zombie warning | [02](02-lineage-tracking.md) section 7 | sweep cost, soak peaks, `Resync` and `Truncated` counts | zero `Resync` in the soak outside fork-storm cases; member peak ≤ 50 % of the cap; zombie peak below the warning |
| Lock hold 5 ms plus one fsync | [03](03-ownership-ledger-and-supervisor.md) line 235 | 9.2 | as 9.2 |
| Legacy start-time tolerance 10 s | [03](03-ownership-ledger-and-supervisor.md) line 276 | difference between `started_at` and the process start time for 1000 wrapper spawns of the baseline binary under `cpu` stress | confirmed when the maximum ≤ 2 s; else tolerance = 5 × maximum |
| Reload-deferral window | [05](05-session-and-server-lifecycle.md) line 303 | duration of the `Starting` phase over 100 reloads | p99 ≤ 5 s and no deferred process lost |
| Crashpad attribution | [06](06-service-and-provider-processes.md) lines 26, 358 | `qual_crashpad_rate.rs`: 200 owned and 200 unowned Chrome launches interleaved inside the 5 s window, with and without the hardening flags | false positives 0 of 200 (a false positive would kill the user's crash handler); misses ≤ 2 of 200 and each miss is listed; the hardening-flag result is recorded |
| Chrome `ports_partial` rate | [09](09-resource-governance.md) line 31 | fraction of macOS Chrome samples with EPERM in the soak and on ref | recorded; the UI wording stands when ≤ 50 %, otherwise phase 10 adds a one-line explanation of partial ports |
| Scratch busy-check-to-rename window | [08](08-scratch-isolation-and-retention.md) line 19 | `qual_scratch_race.rs`: 10000 prune passes while a thread starts a process inside a closed-session entry at a random moment | zero entries deleted while a live process had its cwd or an open file inside; renames with a live process are counted and each is restored by the post-rename re-check |

Group B output files (all in `qualification/measurements/`, one measurement line shape of 4.4 each). L13-23 merges every file below with `qualify.py measure` before it applies the rules.

| Row | File | Written by |
| --- | --- | --- |
| Sweep, member cap, channel, zombie warning | `perf-ci-<os>.json`, `perf-ref-macos.json` (sweep cost); `soak-ci-<os>.json`, `soak-real-<os>.json` (peaks, `Resync` and `Truncated` counts) | L13-20; L13-24 and L13-25 |
| Lock hold | `perf-ci-<os>.json`, `perf-ref-macos.json` | L13-20 |
| Legacy start-time tolerance | `legacy-tolerance-<os>.json` | L13-24 (soak stage 0, B0 binary) |
| Reload-deferral window | `reload-deferral-<os>.json` | L13-12 |
| Crashpad attribution | `crashpad-rate-<os>.json` | L13-22 |
| Chrome `ports_partial` rate | `soak-real-macos.json`, `soak-ci-macos.json` | L13-24 and L13-25 |
| Scratch busy-check-to-rename window | `scratch-race-<os>.json` | L13-22 |

L13-13 (`pid-reuse-window-macos.json`) and L13-17 (`escapes-<os>.json`) feed the residual-risk register (11.3), not a 9.4 rule. L13-23 merges them in the same `measure` call, so `report.json` holds the outputs of L13-13, L13-17, L13-20 and L13-22 together.

### 9.5 Soak: incident replay

Driver: `soak.py` against a private daemon on a private home, the scripted provider logged in as an `openai-compatible` profile, and two protocol clients that subscribe to process events. Each worker session runs real tool calls chosen by the scripted provider, so swarm, idle reaping and coordinator stops are real code paths.

Stages:
0. Seed: get the `314c250d67` binary (B0) from `python3 scripts/compat/fetch_baselines.py --os <os> --out <dir>` (phase 12 L12-01, key `b0`; it builds and verifies B0), run it on the same private home with its own `--no-update` flag and socket; through its bash tool start `cmd &` dev servers, a reload wrapper and a hand-launched Chrome in the shared scratch, then stop it. Start the candidate binary.
1. Swarm: one coordinator and six workers. Every 10 min each worker runs a mix: a hand-launched headless Chrome on the fixed port 9222 (collisions intended), the managed browser, `python3 -m http.server 0 &`, a foreground command with a `&` child, a `setsid` or double-fork, a retained task with a 30 min TTL, an `!cmd`, an MCP call and an LSP call.
2. Lifecycle events on a fixed seeded schedule: an exec reload every 20 min (one third of them during a foreground run), a daemon SIGKILL and restart every 90 min with half the sessions resumed, and session ends by rotation (client close, `/quit`, coordinator stop, idle reap, `destroy_session`, `/clear`, debug `clear`).
3. Checkpoint every 5 min: the oracle (4.3), `jcode processes list --json`, daemon CPU, RSS and descriptors, ledger and audit sizes, `qual-signals.jsonl`, client disconnect count.
4. End: close every session, stop the daemon, start it again, wait `orphan_grace` + `scan_interval`, final oracle.
5. Legacy: `jcode processes reap --legacy`; the stage 0 leaks are gone.
6. Kill switch: restart with `supervision = false` for 30 min of stage 1 load, then `true` again; the ledger is intact and the first pass after re-enabling ends everything that should have ended.

Durations: 5 h per OS in the `soak` job (under the 6-hour job limit); 2 h on FreeBSD 15.1 in the `freebsd` job (the VM build takes up to 3 hours of the 6); 72 h on the reference Mac and on the Linux VM; 24 h on the Windows VM and on the FreeBSD 15.1 VM host.

Bars (all must hold at every checkpoint and at the end):
- zero settled-unowned token processes;
- zero client disconnects caused by the stray-line budget while process events flow ([10](10-user-client-and-api-surfaces.md) line 679);
- `qualify.py signals` passes on the soak home;
- daemon RSS at the last checkpoint ≤ RSS at the 1-hour checkpoint + 64 MiB, and descriptors within 9.2;
- after stage 0 the legacy notice is shown once per start and no legacy process is killed before stage 5;
- every bar of 9.2 marked "Ledger growth".

### 9.6 Real-machine checks

Each check records one evidence file per run in the format of 9.7. The operator is the qualification lead or a person named by them.

**R1. Windows console close, logoff and shutdown (F42, K20, K43).** Windows 11 VM with an interactive desktop, the candidate build installed under `%LOCALAPPDATA%\jcode`, a dedicated user.
1. Open Windows Terminal, run `jcode` to start the client and daemon. In the session run `ping -n 600 127.0.0.1` through the bash tool so it is a residual, and a second one with `lifetime: "retained"`.
2. Record `jcode processes list --json` and `Get-Process ping, jcode | Select Id, StartTime, Path`.
3. Close event: close the terminal window with its close button. Wait 10 s. Record the same two outputs from a new terminal.
4. Restart the client. Recreate the session state of step 1. Sign out of Windows. Sign in, start `jcode`, and record the outputs and the audit lines of the day.
5. Recreate it again. Shut down from the Start menu. Power on, sign in, start `jcode`, record.
The close event delivered to the daemon's own hidden console cannot be produced by a desktop user; `close_logoff_shutdown_routine_blocks_until_stopped` covers it on the Windows CI runner (L05-16). Pass: after step 3 the client console's closing did not stop the daemon, the session's residual `ping` ended with its session and the retained one is alive; after steps 4 and 5 no `ping` is alive, every record is `Reaped` (handler) or `Lost` (K17 rule 1), and the retained record is `Lost`. The daemon's close-event stop finished within 4 s (its log timestamps).

**R2. macOS hardened runtime.** The reference Mac with the notarized candidate build (`codesign --display --verbose=4 ~/.jcode/builds/versions/<v>/jcode` shows `flags=0x10000(runtime)`).
1. From a session, start Google Chrome (hardened and notarized) headless through the managed browser, and through bash the incident command.
2. Run `/usr/bin/caffeinate -t 600 &` (a SIP-protected binary) and a Homebrew `node` server.
3. Record `jcode processes show` for each, including `ports` and `ports_partial`.
4. End the session.
Pass: every process is identified with a start time; argv is read or the record says it is unreadable; environment reads of SIP binaries return none without error; Chrome's crashpad handler is attributed (K25); after session end none of them is alive within `termination_grace_ms` + 1 s.

**R3. REA check ([07](07-managed-browser-endpoint.md) line 213).** On the reference Mac, start the managed browser from a session and copy the returned `http://127.0.0.1:<port>`. In a client with the REA MCP server, call `list_browser_targets` with that endpoint. Pass: the list contains the `about:blank` page. Then end the session and call it again; pass: the connection is refused.

**R4. Multi-user CDP exposure ([07](07-managed-browser-endpoint.md) line 20).** On the reference Mac, start the managed browser as the dedicated user; from a second macOS user, run `curl -s http://127.0.0.1:<port>/json/version` and a WebSocket connect with no Origin. Record the result. It is expected to connect (loopback has no user boundary); the evidence goes to the residual-risk register with the mitigations of phase 07 (random port, idle stop, Host and Origin checks, a fresh profile without user cookies). The same check on the Windows VM records the Windows renderer-sandbox result: the managed browser's renderers run and `chrome://sandbox` reports the renderer sandbox on.

**R5. Screen readers (9.8).** macOS VoiceOver in Terminal and Windows Narrator in Windows Terminal read `jcode processes list` with three records (one retained, one legacy, one hot). Pass: the header and every state word are read in row order; no escape sequences are spoken.

**R7. FreeBSD real browser (F-9, INFERRED sandbox need).** The FreeBSD 15.1 VM host with `pkg install chromium`, the candidate build, a dedicated non-root user.
1. Run `sysctl kern.ipc.shm_allow_removed` and record it. With it at 0, start the managed browser from a session; record the error text.
2. Set it to 1. Start the managed browser again, then through bash the incident command with `/usr/local/bin/chrome --headless=new --remote-debugging-port=9222 --user-data-dir=<scratch> about:blank &`. Record `jcode processes show` for each. If Chromium exits for a sandbox reason, record the message and repeat with `--no-sandbox`.
3. End the session.
Pass: step 1 names the sysctl in an actionable error; every Chromium process is a member of its record, none is a crashpad handler (there is none), and all are gone within `termination_grace_ms` + 1 s of step 3 with port 9222 free; the evidence file records whether `--no-sandbox` was needed.

**R6. Linux logout and user manager (F04, K22, cgroup leaf).** The Linux VM with a systemd user manager and a desktop session, the candidate build installed, a dedicated user without lingering.
1. In a terminal emulator run `jcode`. In the session run `sleep 600` through the bash tool with `&` (a residual), a second with `lifetime: "retained"`, and `setsid sleep 601` (an unmarked escape).
2. Record `jcode processes list --json` (each record shows `cgroup_leaf: true`) and `systemd-cgls --user`.
3. Close the terminal window with its close button (SIGHUP to the client). Wait 10 s. Record the same outputs from a new terminal.
4. Recreate step 1. Log out of the desktop session. Wait 30 s, then log in from a text console and record `pgrep -a sleep` and the outputs of step 2.
5. Recreate step 1. Reboot with `sudo systemctl reboot`. Log in, start `jcode`, record.
Pass: after step 3 the daemon is alive, the residual and the `setsid` sleep ended with the session and the retained one is alive; after steps 4 and 5 no `sleep` of the run is alive, and each record is `Reaped` or `Lost` and none is `OrphanPending` past `orphan_grace`.

### 9.7 Evidence format

`docs/audits/leftoversissue/qualification/evidence/<check>/<os>-<yyyy-mm-dd>-<n>.json`:

```json
{
  "check": "R1",
  "procedure_version": 1,
  "commit": "<40-hex>",
  "jcode_version": "<version>",
  "binary_sha256": "<hex>",
  "os": "windows",
  "os_build": "<build>",
  "hardware": "<model, cores, memory>",
  "operator": "<role>",
  "started_at": "<RFC 3339>",
  "steps": [
    { "n": 1, "action": "...", "expected": "...", "observed": "...", "pass": true, "artifacts": ["R1/step1-processes.json"] }
  ],
  "verdict": "pass"
}
```

Artifacts (command outputs, audit excerpts, screenshots for R1 and R5) sit beside the file. `qualify.py gate` fails when a required check has no file with `"verdict": "pass"` for the candidate `binary_sha256`.

### 9.8 TUI accessibility and UI checks (L13-27)

Against phase 10's `/processes` dialog, tasks-dialog row, info-widget row and session-picker badge ([10](10-user-client-and-api-surfaces.md) section 8.1), with fixture states covering all four groups, `retained 2h left`, `legacy`, `hot 95%`, zero records, the kill-switch notice, the old-server message, and labels with CJK and emoji:
- `rows_fit_every_width_from_8_to_160`: every rendered row's display width (cells, not characters) is at most the width, every logical row is one visual row, and truncation ends in `…`.
- `state_is_readable_without_color`: the buffer text alone, with styles dropped, contains each state word next to its glyph.
- `every_action_has_a_key_and_a_hint`: a scripted key sequence reaches stop, retain, release, the legacy reap (`R` twice with the status-line prompt) and back, with no mouse event; the footer names each key.
- `no_animation_when_state_is_unchanged`: two renders 2 s apart with an unchanged model are identical.
- `cli_has_no_ansi_off_terminal`: `jcode processes list` piped to a file contains no `\x1b`, and `--json` parses with the phase 10 schema.

### 9.9 Per-surface acceptance

| Surface | Q1 acceptance |
| --- | --- |
| macOS | All `qual_*` suites, runs 1 and 2 of 9.3, perf on CI and ref, 5 h and 72 h soak, R2 to R5 |
| Linux | All `qual_*` suites including the real PID reuse, real disk full and real clock jump, runs 3 to 6 of 9.3, 5 h CI soak and 72 h VM soak, R6 |
| FreeBSD | 15.1 and 14.5: every Unix `qual_*` suite (F22 and F23 only where phase 06 builds them), 9.1b, 9.10 tests F-1 to F-9, runs 7 and 8 of 9.3, perf on the VM, 2 h CI soak and 24 h VM soak, R7 |
| Windows | All `qual_*` suites except F22 and F23, the rename-window stress, the VHD disk full, 5 h CI soak and 24 h VM soak, R1, R4 (sandbox part), R5 (Narrator) |
| TUI | 9.8 tests on three OSes |
| CLI | 8.2 rows 5 and 7, `cli_has_no_ansi_off_terminal`, F31 row |
| SDK and harness | 8.2 row 7 through the Rust and TypeScript SDKs and the harness API |

### 9.10 FreeBSD qualification (D15)

Hosts: the `freebsd` job of `qualification.yml` on FreeBSD 15.1 and 14.5 (L13-30), and one FreeBSD 15.1 VM host for the 24 h soak and R7. Both run the suites as the non-root user `qual`. As root, `kill(2)` never returns EPERM and every ENV, CWD and FILEDESC read succeeds, so root would hide F-3 and F-5. The setuid fixture `/usr/local/bin/qual-suid-fixture` (owned by root, mode 4755, a copy of `jcode-process-fixture`) makes a child that is uid-changed and `P_SUGID`-tainted without any root step inside a test.

Measurement files are `measurements/freebsd-f<n>-<release>.json` in the 4.4 line shape, with the `os_version` of the VM. F-2 is the only row whose bar differs between releases (15.1 syncs `PROC_REAP_KILL` with in-flight forks, 14.x and 15.0 do not).

| Row | Test and method | Measured | Bar |
| --- | --- | --- | --- |
| F-1 | `qual_freebsd::f1_daemon_sigkill_leaves_descendants_under_init`: a session tree of 8 token processes, SIGKILL of the daemon, then `ps -o ppid` of each; restart on the same home | members alive after the kill and their ppid; time from restart to the last member ended | All 8 alive with ppid 1 after the kill (the limit is real); after restart every one is a member of a record or ended within `orphan_grace + scan_interval`; zero settled-unowned |
| F-2 | `qual_freebsd_fork_race::f2_reap_kill_passes`: 2000 trials, each a subtree whose root forks as fast as it can while `terminate` runs | `passes` per trial (p50, p99, max), `first_pass_escapes` (trials where a descendant survived pass one) and `final_survivors` | `final_survivors` 0 on both releases; on 15.1 `first_pass_escapes` 0; on 14.5 the count is recorded and goes to the register |
| F-3 | `qual_freebsd::f3_uid_changed_descendant_is_unattributed`: the setuid fixture starts under a session; and `f3_pre_acquire_descendant_is_not_owned`: a process from a previous daemon incarnation (F-1 setup) is absent from the new daemon's `PROC_REAP_GETPIDS` | `signals_to_unattributed`, and the record state of both | `signals_to_unattributed` 0; the setuid child is `Unattributed` and alive; the older process is found by marker or scan, not by the reaper |
| F-4 | The 8.1b rows | reuse attempts; window p50, p99, max in microseconds; step-invariant match result | No signal to the reused pid; the stepped-clock process still matches; window numbers published |
| F-5 | `qual_freebsd::f5_tainted_child_reads_degrade`: the setuid fixture, a `proccontrol -m trace -s disable` child, and a child holding an unlinked open file | which fields are `None`; `Degraded` set; `open_paths` and `ports_partial` | No error is returned for any of the three; `Degraded` is set on the first two; the unlinked file is missing from `open_paths`, which reports partial |
| F-6 | `qual_freebsd::f6_track_loss_does_not_lose_members`: 5000 forks in 100 ms under a watched root | `NOTE_TRACKERR` count; members from the kqueue path against members from `GETPIDS` | Members of the record equal `GETPIDS` after one scan interval, whatever the `NOTE_TRACKERR` count; the count is published |
| F-7 | `qual_freebsd::f7_governance_polls_without_rctl`: read `kern.racct.enable`; run the hot-process test of phase 09 | the sysctl value; CPU error against `ps -o time` over 10 s | The test passes with the sysctl at its default (0); CPU within 5 % of `ps` |
| F-8 | `qual_freebsd::f8_no_process_descriptors`: `git grep -n -e pdfork -e pdrfork -e pdwait -e pdkill -- crates src` over production paths; a per-pid `waitid` reaping test | match count; zombies after 3 s | Zero matches outside `freebsd_abi.rs` comments; zero zombies |
| F-9 | `qual_freebsd::f9_managed_browser_needs_shm_allow_removed`: with the sysctl at 0 the launcher returns its error; at 1 the real `chrome` (or the stub) is supervised and gone at session end | error text; process list after end | The error names `kern.ipc.shm_allow_removed`; no process remains; R7 covers the real browser |
| zombie | `qual_freebsd::adopted_zombies_are_reaped`: a residual whose parent exits so the child is adopted, then dies | zombies after 3 s | Zero zombies owned by the daemon |
| reload | `qual_freebsd::reload_keeps_reaper`: exec reload with a running foreground command | `rs_flags` before and after | The reaper is `OWNED` after the reload and the command's pid is unchanged |

A missed bar blocks Q1 like the bars of 9.2 to 9.5. A limit that holds (F-1 and the 14.5 value of F-2) is not a failure: it is recorded in the register of 11.3, and the release notes carry it.

## 10. Header policy and extraction ledger

Q1 creates files only; it changes no existing file over 500 lines except through one-line failpoint call sites in files already split by their owners (phases 01, 03 and 05 extraction ledgers). Every file in 4.1 is new, has a budget of at most 500 lines (K34), carries the version-1 header rendered by `scripts/architecture/render_headers.py`, and gets a record with owner `phase13-production-qualification` in `architecture/process-supervision-ownership.json`. `tests/e2e/main.rs` (20 lines) and `crates/jcode-process/tests/escape_rate.rs` (owned by phase 02) keep their owners. Check: `python3 -m scripts.architecture.check --changed-from <Q1 base>` exits 0 for the Q1 change set.

| Existing file | Lines | Decision | Owner |
| --- | --- | --- | --- |
| `tests/e2e/main.rs` | 20 | add `#[cfg(feature = "qualification")]` module lines | existing record |
| `crates/jcode-process/tests/escape_rate.rs` | ≤ 260 | two JSON fields, stays within its budget | phase 02 |
| `.github/workflows/ci.yml` | over 500 | not changed; the qualification workflow is a separate file | phase 00 |

## 11. Handoffs and completion gates

### 11.1 Q1 exit gate and sign-off

Q1 is complete when, on one candidate commit and its `binary_sha256`:
1. `qualify.py trace` exits 0: all 44 rows of 9.1 and the 13 rows of 9.1b have executed, passing tests on their OS.
2. Every test of L13-05 to L13-19 and L13-27 passes on its OS in `qualification.yml`, and every test of L13-30 and L13-31 passes on FreeBSD 15.1 and 14.5 (L13-31 FreeBSD-only tests on both).
3. `qualify.py signals` exits 0 over every kept home and the static check of 8.2 row 1 prints nothing.
4. `qualify.py gate` exits 0: every bar of 9.2, 9.3 and 9.5 holds, and every 9.4 row has a decision with its measurement.
5. Every real-machine check of 9.6 has a passing evidence file (9.7).
6. The residual-risk register (11.3) is complete, including F-1 to F-9, and each entry is in phase 14's release notes input.
7. Contract requests C1 to C6 (11.2) were accepted by README K47 and are delivered by their owners, and the Q1 rows that depend on them pass.

Sign-off, recorded in `implementation/STATE.md`:
- the qualification lead, who ran the phase and signs the report;
- the root agent, who checks traceability against [FINDINGS](FINDINGS.md) and the rulings;
- the repository owner, who accepts the residual-risk register and releases P1.

A failing item blocks P1. The fix lands through the owning phase, and Q1 reruns every suite on the new commit; partial reruns are not accepted because each candidate commit gets its own `binary_sha256`.

### 11.2 Contract requests (accepted by README K47)

| Id | To | Request | Why |
| --- | --- | --- | --- |
| C1 | phase 03 (O4) | When the `Terminating` write fails, `terminate_owner` and `terminate_record` still terminate from the in-memory record and audit `ledger_write_failed` when writes succeed again. | [03](03-ownership-ledger-and-supervisor.md) section 8 item 8 covers `register` only; refusing to stop a tree because the disk is full would recreate the incident. |
| C2 | phase 03 (O2) | Audit files, lock stripes, instance files, leases, handoff files and `legacy-scan.json` are owner-only (0600 on Unix, owner ACL on Windows through `set_permissions_owner_only`), with a test on Windows. | Phase 03 states modes only for directories, records and tombstones. |
| C3 | phase 03 (O3) | `redact_command` also redacts the value after `--password`, `--token`, `--secret`, `--api-key` and their `=` forms. | 8.2 row 3; today's list covers `KEY=value`, Authorization, bearer tokens, URL credentials and `sk-` keys only. |
| C4 | phase 03 (O3) | `transfer_owner` is resumable after a crash between two records: after the restart and the new session's resume, no two records of one transfer have different owners. | Table A FP07. |
| C5 | root (README 3.2, K02), phase 01 as integrator of `Cargo.toml` | Add `failpoint.rs` and the `failpoints` feature to the `jcode-process` tree, and the `qualification` feature to the root package. | 4.2. |
| C6 | phase 02 (T5) | Accept the two `escape_rate.rs` JSON fields of L13-21. | K42 rate. |

### 11.3 Handoffs and residual-risk register

- **From phase 12:** M2 must deliver named tests that prove legacy discovery of all five L03-11 sources (wrappers, scratch profiles, status files, bridge daemons, chatgpt-web profile holders) on an install upgraded from `314c250d67`, on the three OSes and on FreeBSD (L12-19), and keep `scripts/compat/fetch_baselines.py --os <os> --out <dir>` (L12-01, `--os freebsd` from L12-18) printing `{ "b0": path, "b1": path }`, which soak stage 0 (L13-24) uses to get the `314c250d67` binary. Phase 13 lays out the private home itself in `soak.py`. M1 and M3 must name their cross-version reload and rollback tests so 9.1 can list them under F05 and F43.
- **From phase 11:** F1 must deliver the enforcing raw-spawn checker with zero `pending` entries and the frozen `ProcessRecord` and wire schemas that `qual_record_corpus.rs` and the oracle read.
- **From phases 11 and 12 on FreeBSD:** phase 11 L11-17 (the integration cohorts in the FreeBSD VM) and phase 12 L12-18 to L12-20 (compat, legacy and rollback in the VM) have passed on 15.1; their run links go into the FreeBSD rows of 9.1b.
- **To phase 14:** `qualification.yml`, `soak.py` and `scripted_provider.py` for canary checks (P1); the `rg -a JCODE_FAILPOINTS` check on the shipped binary; the residual-risk register below for the release notes and runbook (P2).

Residual-risk register (each entry names its measurement file or the 9.x row that measures it):

| Risk | Measured by | Mitigation in place |
| --- | --- | --- |
| macOS unmarked double fork with cwd outside scratch | 9.3 runs 1 and 2; `escapes-macos.json` | kqueue tracking, group and orphan sweeps, argv, env and cwd markers, periodic scan |
| Linux without a cgroup leaf: unmarked escapes are `Unattributed` | 9.3 runs 5 and 6 | subreaper reaping, reporting, user-manager leaf by default |
| macOS PID-reuse window | `pid-reuse-window-macos.json` | start-time check immediately before every signal |
| Windows processes created by WMI, Task Scheduler or COM | `escapes-windows.json` | argv and cwd markers, periodic scan |
| CDP port reachable by other local users | 9.6 R4 | random port, idle stop, Host and Origin checks, fresh profile |
| Crashpad attribution is a correlation | `crashpad-rate-<os>.json` | the unowned-main-process guard; false positives must be 0 |
| Windows logoff and shutdown skip graceful stop (K43) | 9.6 R1 | `KILL_ON_JOB_CLOSE`, K17 rule 1 at the next start |
| Kill switch (D14): an escapee started while `supervision = false`, with its marker scrubbed and outside the record's containment (unmarked setsid double fork on macOS, no cgroup leaf on Linux, descendant of a record on FreeBSD, outside the job on Windows), is not recovered after re-enable, because the lineage tracker starts only at daemon start | L13-07 `qual_kill_switch_off_period_escapees`; `escapes-<os>.json` field `off_period_unmarked_survivors` | spawn marker still injected and containment still created while off; `live_members` marker search finds every marked escapee after re-enable; the switch is a one-release rollback lever (D14, M4) |
| CLI processes killed by SIGKILL keep their trees until reconcile | 9.4 `orphan_grace` row | periodic reconcile, `orphan_grace` |
| F-1 FreeBSD: no kill-on-reaper-death; descendants of a crashed daemon sit under init | `freebsd-f1-<release>.json` (9.10) | the next start finds them by ledger, argv, cwd and env marker, and scan, and ends them after `orphan_grace` |
| F-2 FreeBSD 14.x and 15.0: `PROC_REAP_KILL` is not fork-atomic, so one pass can miss a fork in flight | `freebsd-f2-<release>.json`, 9.3 runs 7 and 8 | repeat TERM then KILL until `rk_killed` is 0; 15.1 syncs with forks |
| F-3 FreeBSD: descendants that changed uid or gid return EPERM, and descendants older than `PROC_REAP_ACQUIRE` are not in the subtree | `freebsd-f3-<release>.json` | EPERM members are `Unattributed` and never signalled; the next start finds older ones by marker and scan |
| F-4 FreeBSD: pids are reused, `ki_start` shifts on clock steps, and `kill(2)` has a check-then-kill window | `freebsd-f4-<release>.json`, `pid-reuse-window-freebsd.json` | equal `ki_start` or equal `ki_start - kern.boottime`; `PROC_REAP_KILL` matches by membership, with no window |
| F-5 FreeBSD: ENV, CWD and FILEDESC fail for setuid-tainted, jail-restricted or trace-disabled children, and `kf_path` can be empty | `freebsd-f5-<release>.json` | `None` fields with a `Degraded` flag, never an error; `ports_partial` and partial `open_paths` are reported |
| F-6 FreeBSD: `NOTE_TRACK` can silently drop a subtree on allocation failure | `freebsd-f6-<release>.json` | the reaper table, not kqueue, is the source of truth; a periodic `scan.rs` pass runs |
| F-7 FreeBSD: rctl and racct are off by default and root only | `freebsd-f7-<release>.json` | CPU from `ki_runtime` deltas and RSS from `ki_rssize`, polled; jcode never relies on rctl |
| F-8 FreeBSD: no pdfork or process descriptors (std and tokio cannot use them; `pdwait` needs 15.1) | `freebsd-f8-<release>.json` | identity by `(pid, ki_start)`; reaping by per-pid `waitid` |
| F-9 FreeBSD managed browser: needs `kern.ipc.shm_allow_removed=1`, has no crashpad, may need `--no-sandbox` | `freebsd-f9-<release>.json`, 9.6 R7 | the launcher checks the sysctl first and returns an actionable error; supervision proven with the real browser or the stub |
