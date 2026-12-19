# Phase 11: Contract convergence and integration

Execution mode: serial (the first serial phase; root is the only committer, as `implementation/STATE.md` section 2 of phase 00 requires).
Depends on: G1, G2, X3, T5, O4, B6, S2, S3, S4, S5, V1, V2, V3, W2, W3, D3, R1, R2, R3, U2 and U3, exactly the `depends_on` list of F1 in [milestone-graph.json](milestone-graph.json).
Produces:
- F1: five frozen contracts with golden tests and one review manifest (`ProcessRecord` v1 and the reload handoff JSON, the process wire DTOs and frames, the `[processes]` keys and their env overrides, the `ProcessSupervisor` API with `SupervisorHost`); the raw-spawn checker failing CI with zero pending entries; zero duplicate process helpers beyond the two permanent rows; the architecture gate green on the whole touched scope of the plan; the cross-phase integration suite running on macOS, Linux and Windows CI and in the FreeBSD VM (D15); every shared-file patch verified as landed; every milestone `output` and the `handoff_mapping` filled in `milestone-graph.json`.

Contracts: [README](README.md) decisions D1 to D16 and the binding rulings K01 to K51 of section 9, [FINDINGS](FINDINGS.md) and the [milestone graph](milestone-graph.json). Planning baseline: commit `314c250d67`. Every `path:line` below was re-read at that commit on 2026-12-01. Lines marked VERIFIED were read in the file; lines marked INFERRED are reasoning, or facts about files that phases 00 to 10 create.

## 2. Goal, findings covered and limits

Phases 00 to 10 each prove their own milestone in isolation. This phase proves that their outputs fit together and stay together:
1. The contracts that more than one phase reads are frozen at version 1, pinned by golden tests, and guarded by a review manifest that fails CI when a frozen artifact changes without a recorded review and version decision.
2. The raw-spawn checker moves from report mode to failing CI (K39), and the duplicate-helper test leaves only its permanent rows (F28 closure).
3. Every file the plan created or changed passes the architecture gate, with a header, a record and, for files over 500 lines at baseline, a completed extraction decision.
4. End-to-end tests that cross phase boundaries replay the incident and the lifecycle paths against a real daemon.
5. Every patch that a phase delivered to a shared-file integrator (README section 6) is shown to be in trunk.

This phase owns no FINDINGS row. It closes the enforcement half of rows owned elsewhere:

| Finding | Owner | What F1 adds |
| --- | --- | --- |
| F01, F02, F10, F19, F29, F30, F32 | B2, S1, T5, S5, W1, W2, R1 | The incident replay (L11-10, F1) proves them together on a real daemon. |
| F05, F16, F43, F44 | B3, S4 | The exec reload and continuity tests (L11-11, L11-13, F1). |
| F07, F13, F37, F39 | B4, S3, O4 | The restart and crash tests (L11-12, F1). |
| F12, F36 | G1 | The integration suite joins the cohort runner with a `min_passed` guard on macOS, Linux and Windows (L11-14, F1) and in the FreeBSD VM (L11-17, F1). |
| F28 | X3 | `no_process_helper_copies` holds only its permanent rows (L11-07, F1). |
| F35 | G2 | The touched-scope gate over every plan change (L11-08, F1). |

Limits:
- The raw-spawn checker is lexical (phase 00 section 1). The F1 cross-check (L11-06, F1) widens the net with a `git grep` over production paths, but a spawn hidden behind a macro that names none of the grep terms still escapes both. Phase 13 (Q1) re-runs the cross-check on its qualification commit.
- The macOS double-fork window of D10 stays a residual risk. The incident replay asserts the marker-carrying crashpad child is reaped; it does not measure the escape rate, which phase 02's `escape_rate` harness gives phase 13.
- Hosted runners cannot deliver Windows logoff or shutdown console events (K43). Those checks stay with phase 05 L05-16 and phase 13, on a Windows VM.
- The live Chromium tests depend on the runner images shipping Chrome, as phase 07 L07-07 already does, and fail rather than skip under `JCODE_REQUIRE_CHROMIUM=1`.

## 3. Evidence and entry conditions

### 3.1 Code and CI at the baseline

| Claim | Evidence | Status |
| --- | --- | --- |
| The CI architecture job runs `check --changed-from` with the raw PR base SHA, falling back to the push `before` SHA and to all tracked files when neither exists. It has full history (`fetch-depth: 0`). | `.github/workflows/architecture.yml:31-52` | VERIFIED |
| The full-repository report tolerates exit 1 and fails only on exit 2 or higher. | `.github/workflows/architecture.yml:54-62` | VERIFIED |
| `--changed-from` diffs the base against the worktree with `--diff-filter=ACMRTUXB`, so deleted paths drop out of the scope. | `scripts/architecture/scope.py:20-26` | VERIFIED |
| `scope.apply` keeps global errors, errors on in-scope paths, untracked requested paths and cycles that touch the scope. | `scripts/architecture/scope.py:29-44` | VERIFIED |
| `--only` (repeatable) and `--changed-from` are mutually exclusive; exit 1 on errors, exit 2 on `OSError`, `ValueError` or `TypeError`. | `scripts/architecture/check.py:133-135`, `:159-162` | VERIFIED |
| An extraction decision needs eleven fields, is invalidated by any byte change through `sha256`, and must be `bounded-exception`. | `scripts/architecture/extraction_ledger.py:13-15`, `:43-46` | VERIFIED |
| A path recorded in two ownership fragments stops the gate with a `ValueError` (exit 2). | `scripts/architecture/manifest.py:43-45` | VERIFIED |
| The quality job (`Quality Guardrails`) holds the ratchet and boundary steps, including the SDK parity step. | `.github/workflows/ci.yml:95-196`, `:181-184` | VERIFIED |
| The release-automation job runs the Python script tests. | `.github/workflows/ci.yml:198-232` | VERIFIED |
| The build matrix compiles `--test e2e` (with `provider_matrix`) in a dedicated no-run step and runs it with a 600 s budget. | `.github/workflows/ci.yml:498-522` | VERIFIED |
| The Windows job runs named e2e tests one by one with `--exact`. | `.github/workflows/ci.yml:545-547`, `:669-699` | VERIFIED |
| `freebsd-smoke.yml` runs on `workflow_dispatch`, on a push that touches only that file and on a weekly cron (`0 7 * * 1`), never on a PR. Its one job boots `vmactions/freebsd-vm@v1` release 15.1 (`usesh: true`, `mem: 6144`, `cpu: 4`), installs `rust cmake gmake pkgconf bash git`, builds `-p jcode --bin jcode` and runs only `cargo test -p jcode-base --lib -- platform`. No e2e or process test runs on FreeBSD today. | `.github/workflows/freebsd-smoke.yml:17-30`, `:39-97` | VERIFIED |
| `ci.yml` has no FreeBSD mention, so its quality, build and Windows jobs never see a FreeBSD run. | `.github/workflows/ci.yml` (grep `freebsd`: 0 hits) | VERIFIED |
| The repository has no CODEOWNERS file (`.github/` holds `FUNDING.yml`, `scripts/` and `workflows/`), so review of a contract change cannot be routed by path today. | `ls .github` | VERIFIED |
| The harness API already states its versioning rule: additive changes bump `API_VERSION_MINOR`, breaking ones `API_VERSION_MAJOR` with handshake negotiation; the baseline is 1.13. | `crates/jcode-harness-api/src/lib.rs:13-14`, `:56-58` | VERIFIED |
| Coordinator requests to spawn and stop a worker exist on the wire and are handled by the daemon. | `crates/jcode-protocol/src/wire.rs:852`, `:889`; `crates/jcode-app-core/src/server/comm_session.rs:676`, `:841` | VERIFIED |
| The debug socket runs any tool in a chosen session (`tool:<name> <json>`), which drives bash without a provider. | `crates/jcode-app-core/src/server/debug_command_exec.rs:233-236`; `tests/e2e/test_support/mod.rs:822-873` | VERIFIED |
| The idle worker reaper delay is set by `JCODE_SWARM_IDLE_WORKER_REAP_SECS`. | `crates/jcode-app-core/src/server/swarm.rs:477-483` | VERIFIED |
| `MockProvider::fork` shares one response queue across sessions, so it cannot script several workers deterministically. | `tests/e2e/mock_provider.rs:121-132` | VERIFIED |
| `TestEnvGuard` serialises tests on one lock and sets an isolated `JCODE_HOME`, `JCODE_TEST_SESSION=1` and `JCODE_DEBUG_CONTROL=1`; `reserve_tcp_port` and `wait_for_server_ready` exist. | `tests/e2e/test_support/mod.rs:57`, `:89-102`, `:167`, `:194`, `:239` | VERIFIED |
| A real-binary daemon test starts `CARGO_BIN_EXE_jcode serve` with a private socket, an isolated home, `JCODE_TEMP_SERVER=1` and `JCODE_SERVER_OWNER_PID`, and removes `JCODE_TEST_SESSION` only to exercise the real exec reload. | `tests/e2e/binary_integration.rs:166-180` | VERIFIED |
| Under `JCODE_TEST_SESSION` an exec reload skips the exec and keeps serving. | `crates/jcode-app-core/src/server/reload.rs:161-171` | VERIFIED |
| With no shared-server or stable binary installed, the reload candidate falls back to the running executable. | `crates/jcode-build-support/src/paths.rs:490-507`; `crates/jcode-app-core/src/server/util.rs:119-133` | VERIFIED |
| `tests/e2e/main.rs` registers every e2e module; the target needs no feature. | `tests/e2e/main.rs:6-20` | VERIFIED |
| The root crate already enables a crate's `test-support` feature through `[dev-dependencies]`. | `Cargo.toml:619-630` | VERIFIED |
| Of the six helper patterns that `no_process_helper_copies` greps, the only hit in a permanent row is `active_pids.rs`. | `crates/jcode-storage/src/active_pids.rs:223` | VERIFIED |
| A `CREATE_NO_WINDOW` copy in the hook launcher is not a row of phase 01 section 3.4 and has no owning task. | `crates/jcode-base/src/hooks.rs:356-368` | VERIFIED |

### 3.2 What phases 00 to 10 hand to this phase

| Source | Handoff | Placed in |
| --- | --- | --- |
| [00](00-engineering-standards-and-governance.md) section 11 | Switch the quality step to `--enforce`; run the `git grep` cross-check of its section 8; prove zero `pending` entries (K39). | L11-06 (F1) |
| 00 section 7.2 | The checker blocks nothing until phase 11. | L11-06 (F1) |
| [01](01-process-primitives-crate.md) section 11.1 | Enforce zero `no_process_helper_copies` rows beyond the two permanent ones once the expiring entries are gone. | L11-07 (F1) |
| [03](03-ownership-ledger-and-supervisor.md) sections 4.3 and 11 | Freeze the v1 fixtures, the `SupervisorHost` trait, the supervisor API of README 9.2 and the `[processes]` keys. | L11-01, L11-03, L11-04 (F1) |
| Root update, K46 and D14 | `register` keeps a tombstone unless the session is `live_here`; `OwnerEnded`; kill switch turns automatic terminates into `would_terminate` while `UserCancel` still terminates. | L11-04 (F1) |
| [04](04-shell-execution-ownership.md) section 10 | Re-review the `turn_streaming_mpsc.rs` bounded exception when phase 11 freezes contracts. | L11-08 (F1) |
| [05](05-session-and-server-lifecycle.md) K16, K40 | The handoff JSON in `JCODE_PROCESS_HANDOFF` and the Windows handoff file. | L11-01 (F1) |
| [10](10-user-client-and-api-surfaces.md) section 10 | Milestone outputs for U1 to U3. | L11-16 (F1) |
| [00](00-engineering-standards-and-governance.md) section 11 | Fill `output` for G0 to G2. | L11-16 (F1) |
| README section 6 | Shared-file patches from every phase. | L11-15 (F1), section 6.2 |

Phases 02 and 06 to 09 hand nothing to phase 11 by name; their outputs enter through the integration suite (section 9) and the milestone outputs (L11-16, F1).

### 3.3 Entry conditions

Each is a command run on the F1 base commit and recorded in `implementation/STATE.md` section 5:
- Every milestone in F1's `depends_on` has a row in the STATE.md `Integrated milestone | Commit | Evidence and limit` table.
- `python3 scripts/ci_test_cohorts.py --os <os> --target <triple>` passes on the three CI OSes and, through `freebsd-process.yml`, in the FreeBSD VM at that commit (phase 00 G1).
- `cargo test --locked --workspace` passes on Linux.

## 4. Proposed modules and owners

### 4.1 File tree and line budgets

Every new code file carries the version-1 header (Purpose, Invariants, Outbound module/file tree, Inbound consuming file tree for reusable modules), rendered by `scripts/architecture/render_headers.py`, and a record with owner `phase11-process-integration` in `architecture/process-supervision-ownership.json` (fragment rule of phase 00 section 3). No new file exceeds 500 lines (K34).

```
crates/jcode-process/tests/
├── contract_v1.rs                        <=350  ledger record and handoff JSON freeze (L11-01, F1)
├── api_freeze.rs                         <=320  supervisor API, SupervisorHost, ChildControl, K46, D14 (L11-04, F1)
├── fixtures/handoff/v1/unix.json                ProcessHandoff without a handoff file
├── fixtures/handoff/v1/windows.json             ProcessHandoff naming processes/handoff/<token>.json
├── fixtures/handoff/v1/windows_jobs_file.json   the handoff file body (duplicated job handle values)
├── fixture/incident.rs                   <=200  fixture modes fake-browser and fake-dev-server (L11-09, F1)
└── manifest.rs                           (phase 01, <=120) table reduced to the permanent rows (L11-07, F1)
crates/jcode-background-types/tests/
├── process_contract_v1.rs                <=260  wire DTO freeze (L11-02, F1)
└── fixtures/process/v1/*.json                   one golden per DTO and per growable enum
crates/jcode-harness-api/src/harness_api_tests/
└── process_contract.rs                   <=200  harness frame freeze (L11-02, F1)
crates/jcode-base/src/config/
└── process_contract_tests.rs             <=200  [processes] keys, defaults and env names (L11-03, F1)
scripts/
├── check_process_contracts.py            <=180  contract review manifest checker (L11-05, F1)
├── process_contracts.json                       manifest data
├── test_check_process_contracts.py       <=180
├── raw_spawn_crosscheck.py               <=150  git grep cross-check used by --enforce (L11-06, F1)
├── test_raw_spawn_crosscheck.py          <=150
├── leftovers_touched_scope.py            <=200  touched scope and extraction verification (L11-08, F1)
└── test_leftovers_touched_scope.py       <=200
tests/e2e/process_integration/
├── mod.rs                                <=40   module list
├── harness.rs                            <=450  real daemon, private socket, isolated JCODE_HOME (L11-09, F1)
├── incident_replay.rs                    <=450  (L11-10, F1)
├── continuity.rs                         <=450  residual adoption, /clear, resume (L11-11, F1)
├── managed_browser.rs                    <=300  (L11-11, F1)
├── restart_and_crash.rs                  <=450  retained restart, SIGKILL reconcile (L11-12, F1)
└── exec_reload.rs                        <=350  K18 (L11-13, F1)
docs/PROCESS_SUPERVISION.md               section "Contract versions" (doc, no budget)
.github/workflows/freebsd-process.yml      step `integration`: FreeBSD 15.1 VM cohort run (L11-17, F1; file created by L00-11)
```

### 4.2 Interfaces

| Interface | Contract |
| --- | --- |
| `scripts/process_contracts.json` | `{"version": 1, "contracts": [{"name", "version", "files": [globs], "sha256", "owner", "reviewer", "reviewed", "rule"}]}`. `version` is `"<major>.<minor>"`. `sha256` is the SHA-256 of the sorted list of matched paths, each followed by a NUL byte and the file bytes. |
| `python3 scripts/check_process_contracts.py [--json]` | Exit 0 when every contract's files hash to its `sha256`. Exit 1 naming each changed contract, its changed files and its `rule`. Exit 2 on a schema error: a missing field, an empty `reviewer`, a glob that matches nothing, a duplicate name, or a file matched by two contracts. |
| `python3 scripts/check_process_contracts.py --refresh <name> --reviewer <r> --bump {none,minor,major}` | Rewrites that contract's `sha256`, sets `reviewed` to today and `reviewer`, and raises `version` by the bump. The bump is chosen by the contract's `rule` (section 7.2); the reviewer signs that choice in the same change. |
| `python3 scripts/check_raw_spawns.py --enforce` | Phase 00 semantics (exit 1 on a new site, a stale entry or a pending entry), plus the cross-check of `raw_spawn_crosscheck.py`: exit 1 on an unexplained `git grep` hit. |
| `python3 scripts/leftovers_touched_scope.py --state docs/audits/leftoversissue/implementation/STATE.md [--print or --check]` | `--print` lists the touched scope; `--check` runs the architecture gate on it and the extraction checks of L11-08 (F1). Exit codes as the architecture checker. |
| `tests/e2e/process_integration/harness.rs` | `Daemon::start(Options)`, `restart`, `stop_graceful`, `sigkill`, `exec_reload`, `create_session`, `tool(session, name, json)`, `spawn_workers(coordinator, n)`, `stop_worker`, `destroy_session`, `clear_session`, `resume_session`, `processes_json(scope)`, `audit_lines()`, `marked(marker)`, `wait_gone(marker, budget)`, `wait_port_free(port, budget)`, `fixture()`. |

### 4.3 The five frozen contracts

| Contract | Version at F1 | Frozen artifacts (hashed by the manifest) | Owner record (reviewer source) |
| --- | --- | --- | --- |
| `ledger-record` | 1.0 | `crates/jcode-process/tests/fixtures/ledger/v1/**` (phase 03 L03-02), `crates/jcode-process/tests/contract_v1.rs` | `phase03-process-ledger` |
| `process-handoff` | 1.0 | `crates/jcode-process/tests/fixtures/handoff/v1/**` | `phase03-process-ledger` (phase 05 reviews as the consumer) |
| `process-wire` | 1.0 (carried on the harness API at minor 14, set by phase 10) | `crates/jcode-background-types/src/process.rs`, `crates/jcode-background-types/src/process_control.rs`, `crates/jcode-background-types/tests/process_contract_v1.rs`, `crates/jcode-background-types/tests/fixtures/process/v1/**`, `crates/jcode-protocol/src/protocol_tests/processes.rs`, `crates/jcode-harness-api/src/harness_api_tests/process_contract.rs` | `phase10-process-surfaces` |
| `processes-config` | 1.0 | `crates/jcode-base/src/config/process_contract_tests.rs` | `phase03-process-ledger` |
| `supervisor-api` | 1.0 | `crates/jcode-process/tests/api_freeze.rs` | `phase03-process-ledger` |

The DTO sources are hashed directly because they are small and every byte of them is wire-visible. The other contracts hash their golden tests and fixtures, not their implementation, so a refactor that keeps the wire form passes without a review, and any change to what the goldens assert needs one.

## 5. Tasks and sequencing

Each task is one revertible commit by root, recorded in STATE.md with its `--changed-from` command. A task is done when its acceptance passes in CI on the OSes it names.

### 5.1 Contract freeze

| Task | Milestone | Files (budget) | Work | Acceptance |
| --- | --- | --- | --- | --- |
| L11-01 | F1 | `crates/jcode-process/tests/contract_v1.rs` (350), `crates/jcode-process/tests/fixtures/handoff/v1/` (3 files) | Freeze `ProcessRecord` v1 and the handoff JSON (K08, K16, K40). (a) Every file in `tests/fixtures/ledger/v1/` (phase 03 L03-02) parses and re-serialises byte-identically. (b) A golden list `V1_RECORD_FIELDS` of every top-level record key, including `on_daemon_exec`, `daemon_instance { identity, instance_token }`, `handoff`, `resume_state`, `orphan_deadline`, `closed_at`, `outcome`, `terminating_reason` and `members_truncated`, equals the key set of the fixture `full.json`; a new struct field without a fixture entry fails. (c) A v1 record with one extra unknown key parses and keeps every known value; one with `schema: 2`, an unknown owner kind or an unknown state reads as foreign (phase 03 section 4.3). (d) `ProcessHandoff { from, prepared_at, handoff_file }` fixtures round-trip byte-identically; an extra unknown key is ignored; `handoff_file` is `processes/handoff/<from.instance_token>.json` on Windows and absent elsewhere. (e) The environment variable is the constant `JCODE_PROCESS_HANDOFF`. | `cargo test -p jcode-process --features test-support --test contract_v1` passes on macOS, Linux and Windows; `git grep -n JCODE_PROCESS_PREDECESSOR -- crates src` prints nothing; editing one byte of a fixture copy in the test's tempdir fails (a), proven by a negative test in the same file. |
| L11-02 | F1 | `crates/jcode-background-types/tests/process_contract_v1.rs` (260), `crates/jcode-background-types/tests/fixtures/process/v1/*.json`, `crates/jcode-harness-api/src/harness_api_tests/process_contract.rs` (200), `crates/jcode-harness-api/src/lib.rs` (+3, the `#[cfg(test)] #[path]` module) | Freeze the wire (K10, K31, K37). (a) Golden variant lists, serialised name by name: `ProcessRole`, `ProcessState`, `ReapReason` (exactly the 14 K10 values plus `Unknown`), `ProcessActivity` kinds (`residual_adopted`, `reaped`, `hot`, `retention_expired`, `legacy_discovered`, `cap_reached`, `unknown`), `ProcessScope`, `ProcessTarget`, `ProcessControlAction`, `ServerStopCleanup` (`daemon`, `fallback_sweep`, `none`). A variant may be appended; removing or renaming one fails. (b) Each growable enum decodes an unseen value as `Unknown` with the rest of the value intact. (c) `OwnedProcessSummary` golden with every field of phase 03 section 4.4, including `member_pids` (K50, phase 14 C5), and the `ProcessListJson` golden of `jcode processes list --json` (`supervision_enabled`, `lineage`, `processes`; phase 10 L10-01) with `supervision_enabled` true and false. (d) Harness: `API_VERSION_MAJOR == 1`, `API_VERSION_MINOR >= 14`, the capability string `owned_processes`, and golden frames for `list_processes`, `control_process`, `processes`, `process_control_result` and `process_activity`, decoded through a copy of the 1.13 tag list as `ApiEvent::Unknown`. Daemon frames stay in phase 10's `protocol_tests/processes.rs`, which the manifest of L11-05 (F1) covers. | `cargo test -p jcode-background-types --test process_contract_v1` and `cargo test -p jcode-harness-api process_contract` pass; `cargo test -p jcode-protocol processes` still passes. |
| L11-03 | F1 | `crates/jcode-base/src/config/process_contract_tests.rs` (200), `crates/jcode-base/src/config/process_env_overrides.rs` (+3, the `#[cfg(test)] #[path]` module, so `config.rs` is not touched) | Freeze the `[processes]` keys of README section 3.4 and K30. A golden table of 17 rows `(key, default, env)` with `env = "JCODE_PROCESSES_" + key.to_uppercase()`, plus the alias `JCODE_SCRATCH_RETENTION_DAYS` (L03-17). Asserts: the serialised `ProcessSupervisionConfig::default()` has exactly these keys in this order with these defaults; each env name overrides its key; the commented `[processes]` block of the default template lists exactly these keys; `browser_idle_timeout = "0s"` falls back to `10m` (K30). | `cargo test -p jcode-base process_contract` passes on all three OSes. |
| L11-04 | F1 | `crates/jcode-process/tests/api_freeze.rs` (320) | Freeze the `ProcessSupervisor` API of README section 9.2, `SupervisorHost`, `SpawnRegistrar` and `ChildControl` (K03). (a) One function-pointer binding per API item with its exact phase 03 section 4.4 signature (`register`, `adopt_residual`, `live_members`, `terminate_owner`, `terminate_record`, `transfer_owner`, `retain`, `release`, `reconcile_startup`, `adopt_orphans`, `owned`, `all`, `sample`, `sweep_expired`, `flush`, `begin_shutdown`, `prepare_handoff`, `consume_handoff`, `subscribe`, `counters`), so any signature change stops compilation. (b) `struct FrozenHost` implements exactly `live_here`, `busy`, `redact_command` and `policy` and is used as `Arc<dyn SupervisorHost>`. (c) An exhaustive `match` over `SupervisorError` (`CapExceeded`, `ShuttingDown`, `OwnerEnded`, `NotFound`, `Foreign`, `LiveInstance`, `Ledger`) with no wildcard arm. (d) K46 behaviour: with a tombstone for session `s` and `live_here(s) = false`, `register(Spawning)` returns `OwnerEnded` and starts nothing, `register(Running(identity))` records and terminates the process at once with `ReapReason::SessionEnded`, and the tombstone stays; with `live_here(s) = true` the register succeeds and deletes the tombstone; with `DefaultHost` the K41 behaviour holds. (e) D14: with `supervision = false`, `terminate_owner(.., SessionEnded, ..)` writes a `would_terminate` audit line and leaves the fake child alive, and `terminate_record(.., UserCancel, ..)` terminates it. (f) D14: with `supervision = false` and a tombstone for a non-`live_here` session, `register(Spawning)` succeeds and writes a `would_refuse` audit line (K48 CR-12), and `adopt_residual` still records the residual (CR-6). | `cargo test -p jcode-process --features "tokio test-support" --test api_freeze` passes on macOS, Linux and Windows; `git grep -n "non_exhaustive" crates/jcode-process/src/supervisor` prints nothing. |
| L11-05 | F1 | `scripts/check_process_contracts.py` (180), `scripts/process_contracts.json`, `scripts/test_check_process_contracts.py` (180), `.github/workflows/ci.yml` (quality job +4 lines, release-automation +1 line), `tests/test_ci_workflow_guards.py` (+20), `docs/PROCESS_SUPERVISION.md` section "Contract versions", records and rendered headers | The review manifest with five contracts at version `1.0`: `ledger-record` (`crates/jcode-process/tests/fixtures/ledger/v1/**`, `crates/jcode-process/tests/contract_v1.rs`), `process-handoff` (`crates/jcode-process/tests/fixtures/handoff/v1/**`), `process-wire` (`crates/jcode-background-types/src/process.rs`, `process_control.rs`, `tests/process_contract_v1.rs`, `tests/fixtures/process/v1/**`, `crates/jcode-protocol/src/protocol_tests/processes.rs`, `crates/jcode-harness-api/src/harness_api_tests/process_contract.rs`), `processes-config` (`crates/jcode-base/src/config/process_contract_tests.rs`), `supervisor-api` (`crates/jcode-process/tests/api_freeze.rs`). Owners are the existing record owners (`phase03-process-ledger` for the first, second, fourth and fifth, `phase10-process-surfaces` for the wire). The rules of section 7.2 are copied into each `rule` and into the doc section. CI: a quality-job step `Enforce frozen process contracts` runs `python3 scripts/check_process_contracts.py`; release-automation runs the unittest. A guard in `tests/test_ci_workflow_guards.py` asserts the step exists. | `python3 -m unittest scripts/test_check_process_contracts.py` passes, with fixtures for an unchanged tree (exit 0), one changed golden (exit 1, naming the contract), an empty reviewer (exit 2), a glob that matches nothing (exit 2) and a file in two contracts (exit 2); `python3 scripts/check_process_contracts.py` exits 0 at the F1 commit; `python3 tests/test_ci_workflow_guards.py` passes. |

### 5.2 Enforcement

| Task | Milestone | Files (budget) | Work | Acceptance |
| --- | --- | --- | --- | --- |
| L11-06 | F1 | `scripts/raw_spawn_crosscheck.py` (150), `scripts/test_raw_spawn_crosscheck.py` (150), `scripts/check_raw_spawns.py` (+10, within its 400), `scripts/raw_spawn_allowlist.json`, `.github/workflows/ci.yml` (quality step `--report` to `--enforce`), `tests/test_ci_workflow_guards.py` (+15), STATE.md section 6 | (a) Resolve every entry still carrying `migrate_by` (K39): migrate the site through `OwnedCommand` when its owning milestone promised migration, or give it one K23 class and a reason, with the owning phase's record owner as reviewer. (b) Cross-check of phase 00 section 8: `git grep -nE 'process::Command\|CreateProcess\|posix_spawn\|fork\('` over the checker's scan set (Rust under `src/` and `crates/`, minus `crates/jcode-process/`, `tests/`, `benches/`, `build.rs` and `*_tests.rs`). A hit is explained when it is a `use` item, a type position (`:`, `&`, `&mut ` or `->` before the path), or a line inside a function that has an allowlist entry for the same file; anything else is printed and fails. `--enforce` calls the cross-check after its own checks. (c) The quality step becomes `python3 scripts/check_raw_spawns.py --enforce`, and a workflow guard pins `--enforce`. (d) STATE.md section 6 records the per-class and per-owner counts from `--report --json`, with zero pending. | `python3 scripts/check_raw_spawns.py --enforce` exits 0 on the F1 commit; `python3 scripts/check_raw_spawns.py --report --json \| python3 -c "import json,sys; e=json.load(sys.stdin)['entries']; assert not [x for x in e if 'migrate_by' in x]; assert all(x.get('class') and x.get('reason') for x in e)"` exits 0; `python3 -m unittest scripts/test_check_raw_spawns.py scripts/test_raw_spawn_crosscheck.py` passes with fixtures for an explained `use` hit, a type-position hit, an unexplained `tokio::process::Command::new` inside a macro body (fails) and a stale entry (fails); a CI run on a scratch branch that adds one raw `std::process::Command::new` to `crates/jcode-base/src/lib.rs` fails the quality job. |
| L11-07 | F1 | `crates/jcode-process/tests/manifest.rs` (within 120), `crates/jcode-base/src/hooks.rs` (614, net -6), its extraction decision `sha256` refresh | (a) Reduce the `no_process_helper_copies` table to the two permanent rows of phase 01 section 3.4 (`active_pids.rs` `process_is_running`, `stdin_detect.rs` `direct_children`) and make the test require the hit set to equal exactly the permanent hits; a row with a milestone tag is no longer accepted. (b) Replace the private `CREATE_NO_WINDOW` block at `crates/jcode-base/src/hooks.rs:356-368` with `jcode_process::detached::hide_console_window(&mut cmd)`, which keeps the comment's reason. If phase 06 L06-11 already replaced it, (b) is a no-op proven by the grep. (c) Any other leftover hit is migrated to its phase 01 replacement in this task, never re-listed. | `cargo test -p jcode-process --test manifest no_process_helper_copies` passes on all three OSes and fails when a fixture copy adds `libc::kill(`; `git grep -nE 'libc::kill\(\|killpg\|PR_SET_PDEATHSIG\|libc::setsid\|taskkill\|CREATE_NO_WINDOW' -- crates src ':!crates/jcode-process' ':!*_tests.rs' ':!**/tests/**' ':!**/tests.rs'` prints only `crates/jcode-storage/src/active_pids.rs:<line>`; `cargo check -p jcode-base --target x86_64-pc-windows-msvc` passes in the Windows job. |
| L11-08 | F1 | `scripts/leftovers_touched_scope.py` (200), `scripts/test_leftovers_touched_scope.py` (200), STATE.md section 4, `architecture/extraction-decisions.json` (the `turn_streaming_mpsc.rs` renewal and any decision the check finds interim), records and headers | Compute and prove the touched scope (section 7.3). Checks per path: (1) the architecture gate on the whole scope through repeated `--only`, exit 0; (2) every code path has a record whose owner is the phase 00 section 3 owner or its pre-existing owner (K33) and a version-1 header; (3) every path added since `314c250d67` is at most 500 lines (K34); (4) every code path over 500 lines at `314c250d67` either is now at most 500 lines or has a decision whose `max_lines` is at most its baseline count and whose `rereview_trigger` no longer reads "first change by phase NN" (the G2 interim text, phase 00 L00-09), which proves the owning phase replaced the interim decision with its extraction; (5) every file under `crates/jcode-process/src` other than `*_tests.rs` is named in README section 3.2's tree or in the phase file that added it, and the module tree agrees with the D15 files in both directions: `freebsd_abi.rs`, `snapshot/freebsd.rs`, `lineage/freebsd_reaper.rs` and `supervisor/ports/freebsd.rs` each exist, are at most 500 lines, carry a header and a record, and are named in README section 3.2, and no other `freebsd*` file exists under `crates/jcode-process/src`. Re-review `crates/jcode-app-core/src/agent/turn_streaming_mpsc.rs` (2122 lines at baseline) as phase 04 section 10 requires: confirm `tool_handoff.rs` holds the moved spawn and wait, set `max_lines` to the current count, and renew `expires`. | `python3 -m unittest scripts/test_leftovers_touched_scope.py` passes with fixture repositories for a scope union, a deleted path (excluded), a new 501-line file (fails), an interim decision (fails) and a missing header (fails); `python3 scripts/leftovers_touched_scope.py --state docs/audits/leftoversissue/implementation/STATE.md --check` exits 0 on the F1 commit; `python3 -m scripts.architecture.check --changed-from <F1 base>` exits 0. |

### 5.3 Cross-phase integration suite

| Task | Milestone | Files (budget) | Work | Acceptance |
| --- | --- | --- | --- | --- |
| L11-09 | F1 | `tests/e2e/process_integration/mod.rs` (40), `harness.rs` (450), `tests/e2e/main.rs` (20, +1), `crates/jcode-process/tests/fixture/incident.rs` (200), `crates/jcode-process/tests/fixture/main.rs` (+6, within 300), `Cargo.toml` (+1 dev-dependency `jcode-process` with `test-support`, the same pattern as `Cargo.toml:630`), `Cargo.lock`, records and headers | Harness of section 9.1. Fixture modes: `fake-browser --remote-debugging-port <p> --user-data-dir <dir> [--ignore-term]` binds `127.0.0.1:<p>`, writes `<dir>/DevToolsActivePort` (port, then `/devtools/browser/<id>`), starts two `sleep` children in its group and one crashpad-like child through the existing `double-fork --setsid` mode with argv `--database=<dir>/Crashpad`; `fake-dev-server <p>` starts one child that binds `127.0.0.1:<p>` and serves `HTTP/1.1 200` to any request, as `pnpm dev` starts node and vite. On Windows, `fake-browser` requests breakaway for its crashpad child, which the job refuses (K04). | `cargo test --locked --test e2e process_integration::harness::` passes on all three OSes: the two self-tests of section 9.2 start and stop a daemon, run `tool:bash` with `echo`, read `processes_json("all")`, and prove that `Drop` after a panic leaves no process carrying the test's `JCODE_HOME` in argv, cwd or environment. `cargo build -p jcode-process --bins` passes on all three OSes. |
| L11-10 | F1 | `tests/e2e/process_integration/incident_replay.rs` (450) | The incident of README section 1, scenario 9.2.1 (fake) and 9.2.2 (live Chromium). | Both tests pass on macOS, Linux and Windows CI with the assertions of section 9.2. |
| L11-11 | F1 | `tests/e2e/process_integration/continuity.rs` (450), `tests/e2e/process_integration/managed_browser.rs` (300) | Scenarios 9.2.3 (managed browser), 9.2.4 (residual adoption then session end) and 9.2.8 (`/clear` and resume transfer). | All pass on macOS, Linux and Windows CI. |
| L11-12 | F1 | `tests/e2e/process_integration/restart_and_crash.rs` (450) | Scenarios 9.2.5 (retained across a graceful restart, then TTL expiry) and 9.2.6 (daemon SIGKILL, then reconcile). | Both pass on macOS, Linux and Windows CI. |
| L11-13 | F1 | `tests/e2e/process_integration/exec_reload.rs` (350) | Scenario 9.2.7 (exec reload with a running foreground command, K18). | Passes on macOS, Linux and Windows CI. |
| L11-14 | F1 | `scripts/ci_test_cohorts.json` (two entries), `.github/workflows/ci.yml` (`--skip process_integration::` on the plain e2e run at `.github/workflows/ci.yml:521-522`), `tests/test_ci_workflow_guards.py` (+10), the `ci.yml` decision `sha256` refresh | Entry `process-integration`: package `jcode`, `kind: test`, `test: e2e`, `filters` `process_integration::harness::`, `process_integration::incident_replay::fake_`, `process_integration::incident_replay::coordinator_`, `process_integration::continuity::`, `process_integration::restart_and_crash::` and `process_integration::exec_reload::`, OS linux, macos and windows, `test_threads: 1`, `timeout_s: 900`, `min_passed: 12` (the count of section 9.2), owner `phase11-process-integration`. Entry `process-integration-live-chromium`: `filters` `process_integration::incident_replay::live_` and `process_integration::managed_browser::live_`, the same OSes, `min_passed: 2`, run in the cohort step where L07-07 sets `JCODE_REQUIRE_CHROMIUM=1`. The plain e2e step skips the module so no test runs twice. | On the F1 PR's CI run, the cohort summaries of `ubuntu-latest`, `macos-latest` and `windows-latest` show both entries with `passed >= min_passed` and `0 failed`; `python3 -m unittest scripts/test_ci_test_cohorts.py` passes; `python3 tests/test_ci_workflow_guards.py` passes and fails on a fixture workflow whose plain e2e run lacks the skip. |

### 5.4 Integration and graph

| Task | Milestone | Files (budget) | Work | Acceptance |
| --- | --- | --- | --- | --- |
| L11-15 | F1 | STATE.md sections 2 and 5 | Run every verification command of table 6.2 on the F1 commit and record each result with its patch's task ID. A failing row is fixed in this task by the file's integrator role (section 6.1), never waived. | Every command of table 6.2 exits 0 on the F1 commit; STATE.md section 5 lists each with its result. |
| L11-16 | F1 | `docs/audits/leftoversissue/milestone-graph.json`, STATE.md section 2 | Before F1, the root fills `output` for G0 to U3 from the phase headers. This task verifies that, for G0 to U3 and F1, each `output` equals the text of its milestone in the owning phase's header `Produces:` list, which is the single source (section 11.2; phase 04's header lists B1 to B6 as bullets for this reason, K51), and when a Produces line has changed it updates the line and the `output` together in one change. It fills F1's `output` with its header Produces text, and `handoff_mapping` with one entry per milestone naming its producing tasks. Record F1 in the integrated-milestone table. M1 to P2 and M4 already carry the text of their phase's header Produces item; L11-16 only verifies them, and later phases update the header and the `output` together. | `node docs/audits/leftoversissue/validate-plan.mjs` exits 0 (the script is created by phase 00 L00-03 at G0, and F1 depends on G0 through the graph); for each of G0 to U3 and F1 the STATE.md section 2 entry for L11-16 lists the Produces text and the `output` side by side, equal; `python3 -c "import json; g=json.load(open('docs/audits/leftoversissue/milestone-graph.json')); done=[m for m in g['milestones'] if m['phase']<='11']; assert all(m['output'] for m in done); assert set(g['handoff_mapping'])=={m['id'] for m in done}"` exits 0. |
| L11-17 | F1 | `.github/workflows/freebsd-process.yml` (phase 00 file from L00-11; +30: new step `integration`; `paths` gains `tests/e2e/process_integration/**`), `scripts/ci_test_cohorts.json` (`freebsd` added to the `os` list of both L11-14 entries), `tests/test_ci_workflow_guards.py` (+12) | Run the F1 integration cohorts in the FreeBSD VM (D15). The `integration` step runs in the VM that L00-11 boots (`vmactions/freebsd-vm@v1` release 15.1, `mem: 6144`, `cpu: 4`; `--os freebsd` is accepted by `ci_test_cohorts.py` since L00-11), installs `rust cmake gmake pkgconf bash git python3 chromium`, sets `sysctl kern.ipc.shm_allow_removed=1` (the port's `chrome` wrapper exits 1 without it) and runs `python3 scripts/ci_test_cohorts.py --os freebsd --target x86_64-unknown-freebsd`. The cohort entries are those of L11-14: the 12 non-live tests and the 2 `live_` tests, `test_threads: 1`, same `min_passed`. If `pkg install chromium` fails, the step writes a `chrome` script to `/usr/local/bin/chrome` that execs the fixture's `fake-browser "$@"`, logs `chrome=stub`, and the two `live_` tests still run against it; the real-browser run is phase 13's. The harness needs no FreeBSD code: `&`, `setsid`, `kill` and the Unix socket are the Linux paths (section 9.2). A guard in `tests/test_ci_workflow_guards.py` fails when `freebsd-process.yml` has no `integration` step or when `paths` lacks `tests/e2e/process_integration/**`. | On a dispatch of `freebsd-process.yml` on the F1 branch, the job log shows `FreeBSD 15.1-RELEASE` from `uname -r` and a cohort summary with both entries at `passed >= min_passed` and `0 failed`; `python3 -m unittest scripts/test_ci_test_cohorts.py` passes (its `--os freebsd` and `--os openbsd` cases are L00-11's); `python3 tests/test_ci_workflow_guards.py` passes and fails on a fixture `freebsd-process.yml` without the `integration` step. |

### 5.5 Order

1. L11-01 to L11-04 in parallel, then L11-05, which hashes their files.
2. L11-06 and L11-07 in parallel with step 1.
3. L11-09, then L11-10 to L11-13 in parallel, then L11-14, then L11-17 (it adds `freebsd` to the entries L11-14 writes).
4. L11-15 after steps 1 to 3.
5. L11-08 after every other code task, because the touched scope includes this phase's own changes.
6. L11-16 last. Its merge commit is the F1 commit.

## 6. Parallel lanes, dependencies and locks

### 6.1 Integration ownership

From the F1 base until P2, root is the single integrator of every shared file of README section 6. The integrator named there for the parallel phases becomes the reviewer for its file. These rules applied during phases 00 to 10 and continue here:
1. **Delivery.** A phase that needs a change in another integrator's file delivers it as a patch on top of the integrator's latest merged change, never against baseline line numbers. The patch carries its own acceptance test, and the integrator runs both its own and the patch's checks before merging.
2. **Order.** Patches to one file merge in the topological order of [milestone-graph.json](milestone-graph.json), ties broken by phase number. A patch whose target module does not exist yet waits for the integrator task that creates it; for example, phase 07's advisory goes into phase 04's `bash_output.rs` split (phase 04 section 6), and phase 10's dispatch arm into phase 05's split of `client_lifecycle.rs` (K35).
3. **Textual conflict.** The integrator resolves it and re-runs both sides' acceptance checks. Nothing merges on one side's checks alone.
4. **Contract conflict.** When two patches need incompatible behavior, the integrator stops. Root records a new section 9 ruling in the README and updates every affected phase file in the same change (README section 2), as K01 to K51 were made. From F1 on, a change to a frozen artifact also goes through the manifest of L11-05 (F1).
5. **Fragments.** A duplicate path in `architecture/*.json` stops every gate with exit 2 (`scripts/architecture/manifest.py:43-45`); root resolves it by the fragment rule of phase 00 section 3 before anything else merges.
6. **Locks inside F1.** `ci.yml` is edited by L11-05, L11-06 and L11-14 in one series; `scripts/ci_test_cohorts.json` by L11-14 then L11-17. `Cargo.toml` and `Cargo.lock` change only in L11-09. `architecture/*.json` changes ride with each task's records.

### 6.2 Shared-file patch ledger (verified by L11-15, F1)

| File (integrator) | Inbound patches | Verification command |
| --- | --- | --- |
| `crates/jcode-app-core/src/tool/bash.rs` (04) | L07-09 advisory (W2); L08-02 scratch env (D1); L09-10 residual ports and bind-failure advisory (R3) | `cargo test -p jcode-app-core bash_browser_advisory`; `cargo test -p jcode-app-core port_advisory`; `cargo test -p jcode-app-core bash_utf8_truncation` |
| `crates/jcode-base/src/background.rs` (04) | L03-14 identity-checked detached cancel (O4) | `rg -n "terminate_detached_groups\(&\[pid\]" crates` prints nothing; `cargo test -p jcode-base --lib background` |
| `crates/jcode-app-core/src/server.rs` (05) | L03-13 `set_host` (O4); phase 04 map type and `readopt_persisted_tasks` (B3); L07-05 idle reaper start (W1); phase 10 notifier start (U3); phase 06 stale-session sweep after reconcile (V1); phase 08 prune after reconcile (D2) | `cargo test -p jcode-app-core startup_reconcile`; `cargo test -p jcode-app-core idle`; the L11-12 restart tests |
| `crates/jcode-app-core/src/server/reload.rs` (05) | phase 04 signal fire and `prepare_live_tasks_for_reload` (B3) | `cargo test -p jcode-app-core prepare_handoff_precedes_task_abort` and the L11-13 test |
| `crates/jcode-app-core/src/server/client_lifecycle.rs` (05, K35) | L10-06 dispatch arm (U2); phase 04 map value type (B3) | `cargo test -p jcode-app-core process_requests`; `wc -l` at most 3973 |
| `src/cli/commands/server_stop.rs` (05) | L10-17 `cleanup` and `terminated_records` (U1) | the L11-12 graceful-stop assertion on `jcode server stop --json` |
| `crates/jcode-base/src/config.rs` and `config/` (03) | L08-06 scratch retention alias (D3) | `cargo test -p jcode-base scratch_maintenance`; `cargo test -p jcode-base process_config` |
| `crates/jcode-protocol` wire types (10) | K31 `ShutdownServer` for phase 05 (L10-17) | `cargo test -p jcode-protocol processes` |
| `crates/jcode-base/src/platform.rs` (01) | none from other phases | `cargo test -p jcode-process --test legacy_platform`; `cargo test -p jcode-base platform` |
| `Cargo.toml`, `Cargo.lock` and `crates/jcode-process/Cargo.toml` (01) | L01-20 `jcode-sdk` dependency (X3); L10-02 and L10-03 dependencies on `jcode-background-types` (U1); L09-09 `windows-sys` feature (R3); L11-09 dev-dependency (F1) | `cargo metadata --locked --format-version 1 >/dev/null`; `python3 scripts/check_dependency_boundaries.py` |
| `architecture/*.json` (00) | records and decisions from every phase (L01-03, L03-20, L06-16, L07-11, L08-07 and the rest) | L11-08 `--check` |
| `scripts/raw_spawn_allowlist.json` (00, through root) | L01-21 (X3), L06-15 (V3) | L11-06 `--enforce` |
| `.github/workflows/ci.yml` (00) | L04-23 cohorts (B6), L07-07 Chromium (W1) | `python3 tests/test_ci_workflow_guards.py` |
| `docs/PROCESS_SUPERVISION.md` (10) | L03-19, L07-11, L08-07, L09-12 sections | the L03-19 doc-versus-struct test in `process_config_tests.rs`: `cargo test -p jcode-base process_config` |

The test names in the right column are the names those phases' acceptance checks define; where a phase defined only a filter, the filter is used.

Conflict rule for this ledger: when a row's command fails because two patches disagree on behavior, not text, rule 4 of section 6.1 applies and L11-15 (F1) stays open until root's ruling lands.

### 6.3 Lanes inside F1

Root is the only committer (serial phase), but the work splits into four lanes that touch disjoint files, so root may run them as parallel worktrees and merge them in the order of section 5.5:

| Lane | Tasks | Files it alone edits |
| --- | --- | --- |
| Contracts | L11-01 to L11-05 | the contract tests, fixtures, `scripts/check_process_contracts.py` and its manifest |
| Enforcement | L11-06, L11-07 | `scripts/raw_spawn_*`, the allowlist, `manifest.rs`, `hooks.rs` |
| Integration suite | L11-09 to L11-14 | `tests/e2e/process_integration/`, `fixture/incident.rs`, `Cargo.toml`, `Cargo.lock`, `ci_test_cohorts.json` |
| Audit and graph | L11-08, L11-15, L11-16 | `scripts/leftovers_touched_scope.py`, STATE.md, `milestone-graph.json` |

`ci.yml` and `tests/test_ci_workflow_guards.py` are the only files two lanes edit (L11-05, L11-06, L11-14). They are edited in that order, each on top of the previous merge, under rule 6 of section 6.1.

## 7. Configuration, migration, rollback and data scope

### 7.1 Configuration and data scope

This phase adds no config key, no env variable read by the product, and no on-disk format. It reads these test-only inputs:
- `JCODE_REQUIRE_CHROMIUM=1` (phase 07 L07-07) turns a missing Chromium from a skip into a failure for the `live_` tests.
- The integration harness sets `JCODE_PROCESSES_TERMINATION_GRACE_MS=1000`, `JCODE_PROCESSES_ORPHAN_GRACE=3s`, `JCODE_PROCESSES_SCAN_INTERVAL=1s`, `JCODE_PROCESSES_RETAINED_DEFAULT_TTL=20s` and `JCODE_SWARM_IDLE_WORKER_REAP_SECS=2` on the daemon it starts, so every scenario finishes in seconds. Each override is one of the 17 keys frozen by L11-03 (F1), which keeps the suite honest about the env names.

Data scope: every test writes only below its own temporary `JCODE_HOME` and `JCODE_RUNTIME_DIR`. `setup_test_env()` (`tests/e2e/test_support/mod.rs:167`, VERIFIED) sets the isolated home before the harness starts anything, and the harness refuses to start when `JCODE_HOME` equals the user's real `~/.jcode`. No test reads or changes the user's ledger, scratch, sessions or sockets.

### 7.2 Contract versioning rules

These rules are copied into each manifest entry's `rule` and into the "Contract versions" section of `docs/PROCESS_SUPERVISION.md` by L11-05 (F1). The manifest checker detects a change; the reviewer applies the rule; `--refresh` records the outcome.

| Contract | Compatible change (no major bump) | Breaking change | Required in the same change |
| --- | --- | --- | --- |
| `ledger-record` | A new optional field with `#[serde(default)]`, added to `V1_RECORD_FIELDS` and to `full.json`; minor bump. Older readers ignore it (L11-01 test c). | Removing, renaming or retyping a field, or changing the meaning of a state: `schema: 2`. | A `fixtures/ledger/v2/` directory; the v1 fixtures stay and must still parse (as v1 or as foreign, per phase 03 section 4.3); a phase 12 style cross-version test that an older binary treats v2 records as foreign and never terminates them. |
| `process-handoff` | A new optional field; minor bump. | Any other change: a new env variable `JCODE_PROCESS_HANDOFF_V2`; the old variable keeps its v1 body for one release. An older successor then sees no handoff it understands, and K17 rows 5 and 6 settle the records as if the predecessor crashed. | Updated `fixtures/handoff/v1` stays; new `v2` fixtures. |
| `process-wire` | An appended enum variant, an optional field or a new request; harness `API_VERSION_MINOR` +1 (`crates/jcode-harness-api/src/lib.rs:13-14`, VERIFIED), the TypeScript `protocol.ts` regenerated, a new golden. | Removing or renaming a variant, field or frame: `API_VERSION_MAJOR` +1 with handshake negotiation and a new capability string next to `owned_processes`. | The golden lists of L11-02 (F1) and phase 10's `protocol_tests/processes.rs` updated. |
| `processes-config` | A new key landing with its default, its `JCODE_PROCESSES_*` env name, its template line and its doc row together; minor bump. | Renaming or removing a key: one release that accepts both names and logs a deprecation warning, then a major bump. A changed default is a minor bump that needs phase 13's measurement attached. | The golden table of L11-03 (F1). |
| `supervisor-api` | A new method or a new `SupervisorError` variant with every match updated; minor bump. | A changed signature; major bump. | A reviewer named by the owner record `phase03-process-ledger`, and every caller updated in the same change, because the crate is internal and has no second version. |

The reviewer is the record owner of the contract's files (section 4.3). The repository has no CODEOWNERS file, so the manifest's `reviewer` field and the PR gate carry the review, as `extraction-decisions.json` already does for extraction reviews.

### 7.3 How the touched scope is computed

The touched scope is every path that any task of phases 00 to 11 added or changed. Diffing `314c250d67..HEAD` would also count unrelated upstream commits, so the scope comes from the change ledger instead:
1. Phase 00 requires every change to record its `--changed-from <base>` command in STATE.md section 4. L11-08 (F1) turns that list into the table `Change | Base | Head | Tasks`, taking each row's head from the commit that recorded it.
2. For each row: `git diff --name-only --diff-filter=ACMRTUXB <base> <head>`.
3. The scope is the union, minus paths no longer tracked at HEAD (deleted or renamed away; the new name is in the union already).
4. The F1 change itself is the last row; its base is the F1 base commit and its head is HEAD.

`python3 scripts/leftovers_touched_scope.py --print` prints the scope; `--check` runs the checks of L11-08 on it. A change missing from the table shows up as a path that `git log 314c250d67..HEAD` touched with a plan task ID in its message but that is absent from the scope; `--check` reports such paths and fails.

### 7.4 Migration and rollback

Nothing migrates: v1 is the only ledger schema, and F1 freezes it rather than changing it. Each task is one revertible commit, and none changes runtime behavior except two:

| Change | Rollback |
| --- | --- |
| L11-06 site migrations onto `OwnedCommand` | Revert the task's commit. The reverted sites need entries again, so the same revert restores their allowlist entries; `--enforce` stays on. The runtime kill switch D14 (`supervision = false`) also turns every automatic terminate into a `would_terminate` audit entry without a release, while `UserCancel` still terminates. |
| L11-07 `hooks.rs` console flag | Revert the commit; `hide_console_window` sets the same `CREATE_NO_WINDOW` flag, so neither direction changes behavior. |
| L11-06 `--enforce` flip | Reverting it returns CI to `--report` and voids F1; allowed only as an emergency while the blocking site is fixed, and recorded in STATE.md section 7. |
| L11-05 manifest | A false alarm is fixed by `--refresh` with a reviewer, never by removing the step. |
| L11-10 to L11-14 suite | A flaky scenario is fixed, not skipped. If CI time forces a split, the cohort entry moves to the nightly job of phase 13 in the same change that records it in STATE.md section 7. |

## 8. Failures, races, cancellation and security

| Risk | Where | Handling |
| --- | --- | --- |
| A port picked by binding port 0 and releasing it is taken by another process before the fixture binds it. | L11-09 to L11-12 | The harness picks ports from one `TcpListener` per test, releases them just before the tool call, and retries the scenario step once with fresh ports on `EADDRINUSE` from the fixture's own log. The two-workers-one-port collision in 9.2.1 is deliberate and needs no retry. |
| A failed assertion leaves processes behind and poisons later tests. | L11-09 | `Daemon` holds a marker (its `JCODE_HOME` path). `Drop` stops the daemon, then kills every process whose argv, cwd or environment carries the marker (using phase 01 `markers` and `snapshot`), and fails the test if it found any, so a leak is reported instead of hidden. Tests run with `test_threads: 1` and hold the global lock of `setup_test_env()`. |
| Unix socket path longer than the macOS limit. | L11-09 | The runtime dir is a short directory under `std::env::temp_dir()` named by 8 random hex characters, as `tests/e2e/binary_integration.rs:166-180` (VERIFIED) already does with a private socket. |
| The daemon under test is killed while it holds a record lock. | L11-12 | That is the scenario; reconciliation under phase 03's lock rules must settle it. A second SIGKILL during reconciliation is a phase 13 fault-injection case, not repeated here. |
| Exec reload with `JCODE_TEST_SESSION` set skips the exec (`crates/jcode-app-core/src/server/reload.rs:161-171`, VERIFIED). | L11-13 | That one daemon runs without `JCODE_TEST_SESSION`, as `tests/e2e/binary_integration.rs:173` (VERIFIED) already does for the same reason. The isolated `JCODE_HOME` keeps it out of the user's history and sessions. The reload target falls back to the running executable when no installed binary exists (`crates/jcode-build-support/src/paths.rs:490-507`, VERIFIED). |
| The lexical raw-spawn checker misses a spawn built by a macro or reached through a re-export. | L11-06 | The `git grep` cross-check catches every literal `process::Command`, `CreateProcess`, `posix_spawn` and `fork(`. A spawn through a renamed re-export remains invisible to both; phase 13's escape suite measures behavior, not text, and covers it. This limit is stated in the checker's header. |
| Someone refreshes a contract hash without a real review. | L11-05 | CI cannot prove who reviewed. The refresh diff shows the `reviewer` and the bump in the PR, and the two-review merge gate of the repository applies. A refresh without a version bump on a changed golden list is refused by `--refresh --bump none` when a major marker (a removed golden line) is present. |
| A contract test passes on one OS only because of `cfg`. | L11-01 to L11-04 | The tests are OS-independent except the K40 Windows path assertion, which runs on every OS against the path builder, not the filesystem. |
| The FreeBSD VM lacks `chromium`, or its `chrome` wrapper exits 1 because `kern.ipc.shm_allow_removed` is 0. | L11-17 | The job sets the sysctl before the cohort. When `pkg install chromium` fails it installs the `chrome=stub` script and logs it, so the supervision paths still run and a missing package never makes the `live_` tests skip. The real-browser run stays phase 13's. |
| A FreeBSD-only regression slips in because the VM job never runs on a PR. | L11-17 | `freebsd-process.yml` (L00-11) runs on a pull request touching the process crate, and L11-17 adds the integration module to its `paths`; F1 also requires one dispatch on the F1 branch. |
| Cancellation of a CI job mid-suite. | L11-14 | The cohort runner kills the cargo process tree on timeout (phase 00 L00-06); the CI runner discards the VM. No cleanup state outlives the job. |

Security:
- The fake browser and fake dev server bind `127.0.0.1` only. The live Chromium tests use phase 07's loopback-only endpoint and assert that `Host` and `Origin` checks stay on.
- The incident replay passes `--api-key=sk-test-0123456789abcdef` in the fake dev server's argv and asserts that the `processes` array of `jcode processes list --json` shows the command through the host redactor (`redact_preview_secrets`, `crates/jcode-base/src/message.rs:82-130`, VERIFIED; phase 03 section 4.5), with the key absent.
- The K40 handoff file mode (0600 on Unix, owner-only ACL on Windows) is phase 05's test; L11-01 (F1) freezes only its path and body.
- The touched-scope script and the contract checker run `git` with argument lists, never a shell, and read only the repository.

## 9. Surface contracts and acceptance

### 9.1 The integration harness

`tests/e2e/process_integration/harness.rs` (L11-09, F1) drives the real `jcode` binary, because the incident spans the daemon, the tool layer, swarm, the supervisor and the CLI.
- **Daemon.** `env!("CARGO_BIN_EXE_jcode") --no-update --socket <runtime>/s serve`, with `JCODE_HOME` and `JCODE_RUNTIME_DIR` in a fresh temporary directory, `JCODE_TEST_SESSION=1` (except L11-13), `JCODE_DEBUG_CONTROL=1`, `JCODE_TEMP_SERVER=1`, `JCODE_SERVER_OWNER_PID=<test pid>` and the overrides of section 7.1, the pattern of `tests/e2e/binary_integration.rs:166-180` (VERIFIED).
- **Driving.** A client on the private socket creates sessions; tools run through the debug command `tool:<name> <json>` (`crates/jcode-app-core/src/server/debug_command_exec.rs:233-236`, VERIFIED), so no model provider is needed. Swarm workers are spawned with `CommSpawn` and stopped with `CommStop` from a coordinator session (`crates/jcode-app-core/src/server/comm_session.rs:676`, `:841`, VERIFIED); the worker's commands run through the same debug channel against the worker's session id.
- **Observation.** `jcode processes list --scope all --json` (phase 10 U1; the records are its `processes` array) against the same socket and home, the audit file under `$JCODE_HOME/processes/`, and phase 01 `snapshot` for ground truth by marker.
- **Fixture binary.** `jcode-process-fixture` from phase 01 X1, found next to the test binary's profile directory; when absent, the harness builds it once with `env!("CARGO") build --locked -p jcode-process --bin jcode-process-fixture` and the current target triple.
- **Budgets.** "Gone" means no process carries the marker within `termination_grace_ms + 2000` ms (3000 ms with the override). "Port free" means a `TcpListener::bind` on the port succeeds within the same budget.

### 9.2 Scenarios and OS matrix

All scenario tests run on macOS, Linux and Windows CI and in the FreeBSD 15.1 VM (L11-17). Windows differences are in the last column; FreeBSD differences are in the list below the table. The `live_` tests need Chromium and run under `JCODE_REQUIRE_CHROMIUM=1`.

| Row | Test (`process_integration::`) | Steps | Assertions | Windows difference |
| --- | --- | --- | --- | --- |
| 9.2.1 | `incident_replay::fake_swarm_incident_leaves_nothing` | A coordinator spawns 4 workers. Each worker runs `tool:bash` with `"$FIXTURE" fake-browser --remote-debugging-port=<P_i> --user-data-dir="$JCODE_SCRATCH_DIR/chrome" &` and `"$FIXTURE" fake-dev-server <Q_i> --api-key=sk-test-0123456789abcdef &`, the README section 1 incident with the fixture standing in. Workers 1 and 2 use the same "fixed" port `P_1`. Workers 1 and 2 end by `CommStop`; workers 3 and 4 by the idle-worker reaper. | Each bash result names the residual task id and its listening ports (phase 04 B2, phase 09 R3). Worker 2's result carries the bind-failure advisory naming worker 1's record as the holder of `P_1` (phase 07 W3, phase 09 R3). Each fake browser's crashpad stand-in is a member of its record (K25). After the ends: every marked process gone and every port free within budget; `processes list --scope all --json` shows no open record; each record closed with `SessionEnded` and has `terminate` audit lines; no command string contains the key. | `start "" /b` replaces `&`; the crashpad stand-in's breakaway is refused and it dies with the job. |
| 9.2.1 | `incident_replay::fake_wedged_browser_is_killed_after_grace` | One worker runs `fake-browser --ignore-term`; the worker ends. | Gone within budget, with the audit showing the escalation from the polite signal to the kill. | `TerminateJobObject` is immediate; the test asserts the same end state. |
| 9.2.1 | `incident_replay::coordinator_dev_server_outlives_workers` | The coordinator itself starts `fake-dev-server` in the background, then ends two workers. | The coordinator's server survives the workers' ends (D8, its owner is the coordinator's session) and is gone within budget after the coordinator session is destroyed. | none |
| 9.2.2 | `incident_replay::live_chromium_swarm_incident_leaves_nothing` | As 9.2.1 with the discovered Chromium: `"$CHROME" --headless=new --remote-debugging-port=<P> --user-data-dir="$JCODE_SCRATCH_DIR/chrome" about:blank &`. | Every Chromium process, including crashpad (matched by `--database=<profile>/Crashpad`), gone and the port free within budget; no open record. | `start "" /b`; crashpad is contained by the job. |
| 9.2.3 | `managed_browser::live_managed_browser_ends_with_session` | `tool:browser {"action":"cdp_endpoint"}`, then a hand-launched `fake-browser` on the returned port, then session end. | The list JSON shows a `managed-browser` record with its CDP port (phase 07 W1, W3). The hand-launch result carries the advisory naming the managed record as holder. After session end the browser, its crashpad and the fake are gone and the port is free. | none |
| 9.2.4 | `continuity::residual_adoption_then_session_end` | `tool:bash` with `"$FIXTURE" tree 3 &` and `sleep 1` returning before the tree ends; then a second command; then session end. | The first result names a residual task; the list shows its record owned by the session with 4 members; the second command does not disturb it; after session end all 4 are gone and the record closed `SessionEnded`. | none |
| 9.2.8 | `continuity::clear_transfers_ownership` | Start a residual tree, then `/clear` in the same client. | The record's owner moves to the new session id (phase 05 S4, `transfer_owner`) with a `transfer` audit line; the tree keeps its PIDs; ending the new session ends it; ending the old one earlier does not. | none |
| 9.2.8 | `continuity::resume_transfers_ownership` | Start a residual tree, disconnect the client, resume the session from a new client. | The record stays owned by the session, now `live_here` again; the tree keeps its PIDs; session end ends it. | none |
| 9.2.5 | `restart_and_crash::retained_survives_graceful_restart_then_expires` | `tool:bash` with `lifetime: "retained"` and `"$FIXTURE" sleep 600 &`; `jcode server stop --json`; start a new daemon on the same home. | The stop JSON has `cleanup: "daemon"` and a `terminated_records` list without the retained record (phase 10 L10-17, phase 05 S2). The retained process survives, the new daemon re-adopts it (K17 row 3), and after the 20 s TTL it is gone with `RetentionExpired`. | none |
| 9.2.6 | `restart_and_crash::sigkill_then_resume_claims_orphan` | A session-owned residual; SIGKILL the daemon; start a new one; resume the session within `orphan_grace`. | The record is `OrphanPending` after start and back to `Running` under the resumed session; the process keeps its PID. | The daemon is ended with `TerminateProcess`; kill-on-close ends the session's jobs, so the record closes `Lost` and the resume finds nothing to claim; the retained variant of 9.2.5 is asserted to survive instead. |
| 9.2.6 | `restart_and_crash::sigkill_then_orphan_grace_terminates` | As above without a resume. | Terminated after `orphan_grace` (3 s) with `OrphanGraceExpired`; port free. | as above |
| 9.2.6 | `restart_and_crash::escaped_member_attributed_after_restart` | A residual runs `"$FIXTURE" double-fork --setsid --argv-marker`; SIGKILL; restart. | Phase 02 T5's marker scan attributes the escaped grandchild to the record after restart, and session end kills it. | The fixture's `breakaway` mode replaces the double fork; the breakaway is refused (K04) and the member is in the job. |
| 9.2.7 | `exec_reload::exec_reload_keeps_foreground_command` | A foreground `tool:bash` runs `"$FIXTURE" sleep 600`; the debug channel triggers an exec reload. | Same PID before and after; the server instance token changes; the record is held by the new instance; the session gets the K18 notice "`<command>` continued as task `<id>` after reload"; the process ends at session end. | The duplicated job handle keeps kill-on-close set (K40); the handoff file is consumed and removed. |

FreeBSD differences (D15). No row changes its steps or its assertions, because the harness runs the same shell commands and `kill` as on Linux.
- 9.2.1 and 9.2.2: the fixture's crashpad stand-in is a member through the reaper subtree (phase 02 `lineage/freebsd_reaper.rs`). Real FreeBSD Chromium has no crashpad handler (Crashpad is off on BSD), so the `--database=<profile>/Crashpad` assertion of 9.2.2 matches nothing and is skipped by name when `uname -s` is `FreeBSD`; every other assertion stays.
- 9.2.2 and 9.2.3: the `live_` tests use `/usr/local/bin/chrome` (port `www/chromium`) and need `kern.ipc.shm_allow_removed=1`. If the port does not install, they run against the `chrome=stub` script of L11-17.
- 9.2.6: SIGKILL of the daemon leaves its descendants under init, because FreeBSD has no kill-on-reaper-death (F-1 of D15). The assertions are unchanged: the new daemon finds them by ledger, marker and scan (`escaped_member_attributed_after_restart` covers the setsid and double-forked grandchild) and terminates them after `orphan_grace`.
- 9.2.7: the reaper status survives `exec`, so the same PID keeps its subtree across the reload; the handoff is the Unix one (K16).

The incident also depends on the legacy sweep: processes left by a pre-supervision daemon are discovered from all five legacy sources by phase 03 L03-11, and phase 12 proves that path; this suite starts from an empty home and does not repeat it.

Count: 2 harness self-tests (`harness::harness_start_stop_leaves_no_marked_process`, `harness::harness_drop_after_panic_sweeps_marked_processes`) and 10 non-live scenario tests make 12; 2 `live_` tests. These numbers are the `min_passed` values of L11-14 (F1).

### 9.3 Surfaces

| Surface | What F1 proves |
| --- | --- |
| CLI | `jcode processes list --scope all --json` and `jcode server stop --json` are the observation points of 9.2; their JSON keys are part of the `process-wire` contract through phase 10's goldens. `list --json` is one `ProcessListJson` object (`supervision_enabled`, `lineage`, `processes`), so a harness reads records from `processes`. |
| Tool layer | bash residual text with ports and advisories (9.2.1), `browser` `cdp_endpoint` (9.2.3), `lifetime: "retained"` (9.2.5). |
| SDK and harness | Frozen by L11-02 (F1): the harness frames and the capability string. The TypeScript SDK check `npm run check` runs in the same CI job. |
| TUI | No TUI test here; phase 10's `/processes` tests and phase 13's accessibility checks own it. |
| macOS, Linux, Windows, FreeBSD | Every task's acceptance names its OSes; the suite runs on the first three through L11-14 and in the FreeBSD 15.1 VM through L11-17 (F1). |

## 10. Header policy and extraction ledger

Every new code file of section 4.1 is at most 500 lines and gets a record with owner `phase11-process-integration` and a rendered version-1 header: Purpose, Invariants, Outbound module/file tree, and for reusable modules (the harness, `raw_spawn_crosscheck.py`) an Inbound consuming file tree. Test files that only consume carry Purpose, Invariants and Outbound.

Existing files this phase changes:

| File | Lines at `314c250d67` | Decision | Owner |
| --- | --- | --- | --- |
| `.github/workflows/ci.yml` | 902 (phase 00 decision, `max_lines` 1000) | Bounded exception kept; `sha256` refreshed by L11-05, L11-06 and L11-14, `max_lines` unchanged. | phase 00 owner `phase00-ci` |
| `crates/jcode-base/src/hooks.rs` | 614 | Bounded exception; net shrink of about 8 lines by L11-07; `sha256` refreshed, `max_lines` lowered to the new count. | its existing record owner |
| `crates/jcode-app-core/src/agent/turn_streaming_mpsc.rs` | 2122 | Re-reviewed by L11-08 as phase 04 section 10 requires; `max_lines` set to the current count, `expires` renewed. | its existing agent owner (phase 04 section 10) |
| `tests/e2e/main.rs` | 20 | +1 module line; its record gains the outbound edge to `process_integration/mod.rs`. | its existing record owner |
| `Cargo.toml` | 638 | Bounded exception kept; +1 dev-dependency; `sha256` refreshed. | its existing record owner |
| `crates/jcode-process/tests/fixture/main.rs`, `crates/jcode-process/tests/manifest.rs` | created by phase 01, under 500 | Edited within their budgets. | `phase01-process-primitives` |
| `crates/jcode-base/src/config/process_env_overrides.rs`, `crates/jcode-harness-api/src/lib.rs` | under 500 | +3 lines each for the `#[path]` test module. | existing owners |

No existing file of this phase's scope grows past its decision's `max_lines`, and L11-08 (F1) checks that for the whole plan.

## 11. Handoffs and completion gates

### 11.1 F1 completion gate

F1 is integrated when, on one commit, recorded in STATE.md's integrated-milestone table with its CI run:
1. The acceptance check of every task L11-01 to L11-17 passes.
2. `python3 scripts/check_process_contracts.py` exits 0 and lists five contracts at version 1.0.
3. `python3 scripts/check_raw_spawns.py --enforce` exits 0 in the quality job, and STATE.md section 6 shows zero pending entries.
4. `no_process_helper_copies` sees only the permanent rows.
5. `python3 scripts/leftovers_touched_scope.py --check` exits 0.
6. Both process-integration cohort entries pass on macOS, Linux and Windows CI, and in the FreeBSD 15.1 VM (L11-17).
7. `node docs/audits/leftoversissue/validate-plan.mjs` exits 0 with every milestone through F1 carrying an `output`.

### 11.2 Milestone outputs for L11-16 (F1)

For G0 to U3, `output` is the text after `<ID>:` in the owning phase file's header `Produces:` list, to the end of the item (the script `fill_outputs.py` joins sub-bullets and a `T3 (FreeBSD part)` bullet onto one line). That header line is the single source for every milestone, B1 to B6 included: phase 04's header now lists them as bullets like every other phase, so nothing is split on `; `. Phase 10's file states its outputs in its section 10, which L11-16 uses the same way, and the header list must agree with it. The F1 output is the text of the F1 item in this file's header Produces list.

`handoff_mapping` gets one key per milestone G0 to F1, each mapping to the task IDs whose milestone column names it, copied from the phase files' task tables (for F1: L11-01 to L11-17).

### 11.3 Handoffs to the next phases

| To | Milestone | Deliverable from F1 | How they use it |
| --- | --- | --- | --- |
| Phase 12 ([milestone graph](milestone-graph.json)) | M1 to M3 (entry F1) | The v1 ledger and handoff fixtures (L11-01), the versioning rules of section 7.2, the contract manifest (L11-05), and the integration harness (L11-09) with its `restart`, `exec_reload` and `sigkill` operations, plus the FreeBSD VM job (L11-17) that runs the same harness for phase 12's FreeBSD compat runs. | Cross-version reload and downgrade tests run an older binary against the frozen v1 fixtures; a ledger or handoff change after F1 goes through section 7.2. Legacy discovery of all five sources stays with phase 03 L03-11; phase 12 proves it on a home seeded by a pre-supervision binary. The kill switch D14 rollback proof is phase 12's. |
| [Phase 13](13-production-qualification.md) | Q1 | The enforcing raw-spawn checker with zero pending entries (phase 13 section 3.3 item 2 and its F27 and F28 rows), the integration suite as the cross-phase evidence for those rows (on FreeBSD, the L11-17 run on 15.1; phase 13 repeats the process suites on 14.5), and the frozen contracts as the baseline its performance and defaults work measures against. | Q1 cites the F1 cohort runs; a default changed by its measurements is a `processes-config` minor change under section 7.2. |
| Phase 14 | P1, P2 | The contract manifest and section 7.2 as the release rule for canary and stable: any process-contract change after F1 states its version bump in the release notes. The integration cohort stays in CI as the regression gate for rollout. | P1 and P2 refuse a release whose `check_process_contracts.py` or `check_raw_spawns.py --enforce` fails. |

Every handoff addressed to phase 11 in phases 00 to 10 is placed in a task (section 3.2). The one unowned leftover found while placing them, the `CREATE_NO_WINDOW` copy at `crates/jcode-base/src/hooks.rs:356-368` (VERIFIED), is placed in L11-07 (F1).
