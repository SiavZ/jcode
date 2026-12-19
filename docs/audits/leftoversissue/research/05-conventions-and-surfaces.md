# 05. Conventions and product surfaces for the leftovers fix plan

Repo `/Users/siavash/Projects/jcode`, read-only survey on 2026-12-01. Tags: VERIFIED = I read the file or ran the command. SUB = reported by a sub-agent and spot-checked only by line number (treat as VERIFIED-by-report, re-check before citing in a phase file). INFERRED = my reasoning.

## 1. Prior plan format (slashcommands/harmonizationplan)

Directory: `docs/audits/slashcommands/harmonizationplan/` (VERIFIED). Contents: `README.md` (93 lines), phases `00`..`12` (`.md`), `COMMAND-COVERAGE.md` (generated), `command-ownership.json`, `milestone-graph.json`, `validate-plan.mjs` (149 lines), `research/`, `implementation/` (STATE.md plus per-area notes).

README structure (VERIFIED): intro with baseline commit; table "Parallel preparation and domain delivery" (Phase, Deliverable, Ownership and handoff); table "Serial convergence" (Phase, Entry, Completion); a mermaid flow; "Binding engineering requirements" (headers with outbound tree, inbound for reusable, 500-line review, no deferred work); "Research and delegation model"; retained-research table; "Coverage and reproducibility" with the validator commands.

Phase file shape (VERIFIED from 00, 02, 11):
- Title `# Phase NN: ...` or `# NN. ...`. Header lines: `Execution mode:`, `Depends on:`, `Produces:` (00, 11) or a `Status:` paragraph (02).
- Domain phase (02) sections: Goal/command coverage table; Evidence and entry conditions (path:line link table of verified call chains); Proposed modules and owners (file tree plus interface/contract table); Tasks and sequencing (numbered, with milestone IDs S1/S2/S3); Parallel lanes, dependencies and locks; Migration, rollback and data scope; Failures, races, cancellation and security; Client contracts and acceptance (client table); Header policy and extraction ledger (table: existing files, line counts, decision, owner); Handoffs and completion gates; authoritative references.
- Serial phase (11): Required evidence ledger; Acceptance suites table (Suite, Real checks, Failure injection); Performance/capacity targets labelled "proposed, not measured".
- Phase 00 is the horizontal standards track: inventory, header rule, 500-line rule, tooling module tree, milestones M0..M3, exit gate.
- ID scheme: milestone IDs are short letters (M0-M3 phase 00, K1-K3, S1-S3, P1/P2/PD, E1-E3, W1/WD/WR/W2/W3, A1/AL/AH/A2/A3, C1/CA/CP/C2/C3, U1/U2, H1, F9, I10). Task IDs inside phases look like `P03-05`, `W05-04`, `A06-02`, `C07-08`, `E04-01` (phase letter + phase number + task number) per `milestone-graph.json` `handoff_mapping` (VERIFIED). Research gates are `S-R1..S-R3`.
- Entry/exit: entry is "Depends on" plus named milestones; exit is a named milestone with a compiled/tested artifact ("S1 is the compiled domain contract and fixture package, not a prose promise"). Ownership: one named integrator for shared files; domain parent owns extracted files; child investigators return evidence only.

Milestone graph and validator (VERIFIED, read in full):
- `milestone-graph.json`: `description`, `handoff_mapping` (summary ID to task IDs), `milestones[]` of `{id, phase, depends_on[], output}`.
- `validate-plan.mjs` checks: every audit report has exactly one owning phase (`command-ownership.json`), every native registration has one owner, phase files exist, each phase text contains regexes for 500, purpose/functionality, outbound, inbound/consuming, acceptance/qualification, depend/handoff/milestone, rollback/recover; no `TODO|TBD|PLACEHOLDER`; em-dash warning; milestone ids unique, phase known, no cycles (DFS), handoff_mapping keys exist, pre-cutover (phase <= 8) milestones do not wait on serial barriers (phase > 8) except M3; every Markdown link absolute, target exists, `:line` within file length. `--write-coverage` regenerates COMMAND-COVERAGE.md.
- Reuse: the milestone, cycle, regex-requirement, placeholder and link checks are generic. Hard-wired parts need generalising: paths to `../commands`, `../jcode-evidence/registry.json`, `command-ownership.json` ownership and spelling checks, coverage writer, and `expectedPhases` read from `owners.execution_order`. Recommendation (INFERRED): copy to `docs/audits/leftoversissue/validate-plan.mjs`, delete the command/native/coverage blocks, replace with a `findings-ownership.json` (finding ID to phase) check, and keep the rest. The file's own header is the `// Purpose / Outbound / Inbound` comment style; keep it. Note the link rule requires absolute paths with `/Users/siavash/...`.
- `implementation/STATE.md` (VERIFIED): one canonical ledger: authorization line, "Integrated slice | Commit | Evidence and limit" table, wave lane table (worker, exclusive scope), "Binding constraints", repository integration notes, validation queue, "Still open". Workers may edit but not run Cargo, stage or commit; one root serializes manifests, architecture metadata and commits. Reuse this for the leftovers implementation.

## 2. Header comments and modularity status

- VERIFIED: 2830 tracked `.rs` files; 1245 have a `//!` line; 198 start with `//! Purpose`; 185 contain `Outbound module/file tree`. So the Purpose plus tree header is in use in a minority (about 7 percent); plain `//!` summaries are common (about 44 percent).
- Example header in new style: `crates/jcode-app-core/src/server/client_lifecycle.rs:1` (`//! Purpose: Own one client connection's ...`), `crates/jcode-base/src/mcp/child_env.rs:1`. Format spec: `architecture/README.md` "Header version 1": `//! Purpose:`, `//! Invariants:`, `//! Outbound module/file tree:`, `//! Inbound consuming file tree:`, full repo-path roots, `├──`/`└──`, `external: ` targets.
- VERIFIED checker exists: `scripts/architecture/` (check.py, headers.py, render_headers.py, manifest.py, physical_lines.py, extraction_ledger.py, graph.py, cohorts.py, inventory.py, ledger.py, scope.py, rust_edges.py, edges.py; about 1090 lines), tests `scripts/test_architecture.py`. Run: `python3 -m scripts.architecture.check [--only path]... [--changed-from <base>]`. `render_headers.py` renders headers from reviewed metadata only.
- VERIFIED by running the full gate today: it FAILS on the whole repo, summary `errors 7030, code 3277, oversized_code 825, header_debt 3060, record_debt 3089, extraction_debt 817, ledger_stale 55, unknown_ownership 0`. So the framework is built; remediation is largely not done.
- CI wiring SUB: `.github/workflows/architecture.yml` (workflow_call from `ci.yml`) runs `python3 -m unittest scripts.test_architecture`, then `--changed-from $base` on PRs, full check otherwise. Consequence (INFERRED): a PR is gated on the files it touches, so every new or changed file in the leftovers fix must have an ownership record, header and (if >500) an extraction decision.
- Older ratchets (SUB, spot-verified names exist): `scripts/check_code_size_budget.py` (1200-line Rust prod ratchet, baseline `scripts/code_size_budget.json`), `check_test_size_budget.py` (1200 for tests), `check_module_files.py` (mod declared has a file), `check_dependency_boundaries.py` (hard-coded `*-types` rules), `check_panic_budget.py`, `check_swallowed_error_budget.py`, `check_wildcard_reexport_budget.py`, `check_guardrails.sh` (local runner of the CI quality gates). No script enforces the 500-line rule except the architecture gate's extraction ledger.

## 3. Architecture ownership manifests and crate placement

- VERIFIED: `architecture/*.json` are version-1 ownership fragments. `module-ownership.json` has `includes` listing 20 sibling `*-ownership.json` files plus its own `files` map; others: `dependency-boundaries.json`, `extraction-decisions.json`, `inventory-cohorts.json`, `inventory-ledger.json` (generated). Each `files["<repo path>"]` record: `owner` (e.g. `phase04-extensions`, `phase03-policy`, `phase00-architecture`), `kind`, `build_identity` (crate), `role`, `reusable`, `purpose`, `invariants`, `public_api[]`, `tests[]`, `registrations[]`, `outbound[]` of `{target, kind, usage, evidence}`; reusable files need inbound trees; >500-line files need an `extraction-decisions.json` entry (owner, reviewer, responsibilities, caller_effect_paths, state_authority, interfaces, destinations, checks, migration, rollback, alternatives).
- `extension-runtime-ownership.json` covers `crates/jcode-base/src/extension_runtime/*` (owner phase04); `policy-guard-ownership.json` covers `crates/jcode-app-core/src/tool/policy/*` (owner phase03). Validated by `scripts/architecture/check.py` (VERIFIED; schema in `architecture/README.md`).
- Answer: a new process-supervision module needs per-file records: add `architecture/process-supervision-ownership.json` (owner e.g. `leftovers-process`), add it to `module-ownership.json` `includes`, add a cohort in `inventory-cohorts.json` (cohort `phase` is constrained to `00`..`08` and a domain cohort must cite a `harmonizationplan/0N-` doc, per README, so the new owner may need the cohort rule extended; INFERRED, check `scripts/architecture/cohorts.py` first).
- Dependency graph, VERIFIED from each `Cargo.toml` `[dependencies]`:
  - `jcode-core`: no internal deps; external `libc`, `chrono`, `rand`; Windows `windows-sys` (Foundation, Security, Console, Threading).
  - `jcode-storage` -> `jcode-core` only (libc). `jcode-logging` -> `jcode-core`, `jcode-storage`.
  - `jcode-background-types`, `jcode-task-types`: zero internal deps (pure DTO; `jcode-task-types` is todo/goal types, not background tasks; SUB). `jcode-tool-core` -> `jcode-agent-runtime`, `jcode-message-types`, `jcode-tool-types`.
  - `jcode-base` -> core, storage, logging, transport, protocol, session-types, background-types, task-types, tool-core, config-types, telemetry-core and many provider crates. It has `libc` and Windows `windows-sys` (Foundation, Threading, ProcessStatus, Power ...). It declares `pub mod background`, `platform`, `scratch_maintenance`, `mcp`, `browser` (`lib.rs`).
  - `jcode-app-core` -> `jcode-base` (default-features off), tool-core, task-types, session-types, harness-api, workflow-store, command-risk, etc. It does not depend on jcode-storage directly.
  - No cycle: base -> storage -> core; app-core -> base. `jcode-tui*` crates are not depended on by app-core (Cargo comment, VERIFIED).
- `docs/CRATE_OWNERSHIP_BOUNDARIES.md` (VERIFIED): `*-types` crates are DTO only, no fs/process/network (lists `jcode-background-types`); root/domain crates keep "process spawning ... PID registries"; `jcode-core` only for tiny shared primitives; compile-speed decision rule (split only if it cuts fan-out); re-export policy (keep old path as `pub use`). `COMPILE_TIME_ISOLATION_REFACTOR.md` has no process-supervision content (grep, VERIFIED).
- Recommendation (INFERRED, from the graph and rules): the supervisor needs `libc` and `windows-sys` (Job Objects, `Win32_System_JobObjects`), process spawning and PID liveness, and must be callable from both `jcode-base` (background manager, mcp, session crash) and `jcode-app-core` (bash, browser, server) and from CLI/TUI. Options ranked:
  1. New small crate `jcode-process` depending only on `jcode-core` (and `libc`/`windows-sys`; optional `tokio`). Reuses the `jcode-storage`-style position at the bottom of the graph, keeps `jcode-core` small (rule: no dumping), and is reachable from every crate. Persisted registry (`active_pids`-style markers) can sit beside it or reuse `jcode-storage` (add dep on storage only if the registry persists; storage already depends on core only, so no cycle). Pure DTOs (`ProcessRecord`, `ReapPolicy`, `ProcessKind`) go in `jcode-background-types` if wire-visible, which has zero deps.
  2. `jcode-base::process_supervisor` module: simplest, but forces `jcode-base` recompiles and cannot be used by `jcode-storage` or lower crates; acceptable only if plan avoids a new crate.
  3. `jcode-app-core`: wrong; `jcode-base` (background, mcp, session crash) could not call it (dependency direction).
  Do not use `jcode-task-types` (todo domain) or `jcode-tool-core` (tool abstractions; would pull agent-runtime).

## 4. Tests and CI

- Layout (SUB, spot-verified): about 574 sibling `*_tests.rs` files, included via `#[cfg(test)] mod x_tests;` with `use super::*;` (e.g. `crates/jcode-app-core/src/tool/bash_tests.rs`, `crates/jcode-base/src/platform_tests.rs` via `platform.rs:520-522`, VERIFIED). Crate integration tests in `crates/*/tests/` (e.g. `crates/jcode-base/tests/mcp_stdio_collision_integration.rs`, VERIFIED path). Root integration: `tests/*.rs` (`api_stdio_cli.rs`, `cli_exit_status.rs`, ...), `tests/e2e/main.rs` mock-provider suite, `tests/support`, `tests/fixtures`, Python guards `tests/test_*.py` (`test_ci_workflow_guards.py`, `test_bash_platform_guards.py`, `test_cleanup_scripts.py`). Shell e2e: `scripts/test_*_e2e.sh`. New `*_tests.rs` files are subject to the 1200-line test ratchet.
- Process-spawning tests today (SUB): `bash_tests.rs:154,946` (`command.spawn()`), `terminal_events_pty_tests.rs`, `src/cli/commands/restart_tests.rs`, `crates/jcode-provider-claude-code-runtime/tests/fake_cli` (fake CLI), `crates/jcode-base/src/mcp/process_isolation_tests.rs` (VERIFIED exists), `crates/jcode-app-core/src/tool/lsp_fixture.py` (tiny LSP peer, VERIFIED). Pattern: fake child programs or `sh -c sleep`, isolated `JCODE_HOME`, `JCODE_TEST_SESSION=1` (STATE.md).
- Harness: `crates/jcode-harness-api` (client, events, requests, sockets), `crates/jcode-harness-api-server` (bin, stdio framing tests), `docs/HARNESS.md` (SUB).
- CI OS matrix (VERIFIED by grep, `.github/workflows/ci.yml`): `quality` ubuntu (`:97`); `build` job matrix `os: [ubuntu-latest, macos-latest]` (`:235-262`) running many `cargo test --lib` cohorts (`:329-425`) including `browser_session` (`:357-358`); `windows-build-test` on `windows-latest` (`:545`) only builds and runs `cargo test ... --lib --bins --no-run` (`:589`), so Windows compiles test code but does not execute most tests. Other Windows workflows (SUB): `windows-transport.yml` (windows-2025, windows-11-arm, transport/sdk), `windows-companion.yml` (check companion/core/base/transport), `windows-secret-acl.yml` (runs `jcode-core --lib` and one base test), `windows-smoke.yml` (dispatch only). `freebsd-smoke.yml` runs `cargo test -p jcode-base --lib platform` (weekly cron), a ready model for a platform-module smoke. Implication (INFERRED): Windows Job Object code must compile under `windows-build-test` and `windows-cross-check`, and needs an explicit executing job (copy the `windows-secret-acl.yml` path-filtered pattern for the new crate) to be tested for real.

## 5. Configuration

- VERIFIED: root `Config` struct at `crates/jcode-base/src/config.rs:690` (1221 lines). Example field: `[tools] auto_background_timeout_ms` (`config.rs:886`, default `3_000` at `:923`), documented in standalone `docs/TOOL_BACKGROUND_TIMEOUT.md`. Type crates for value types: `crates/jcode-config-types/src/{display,keybindings,menubar,power,session,update_policy,web_search,serde_lenient}.rs` (SUB).
- Support modules in `crates/jcode-base/src/config/` (SUB): `config_file.rs`, `config_migrations.rs`, `config_trust.rs`, `config_transaction.rs`, `change_report.rs`, `display_summary.rs`, `default_file.rs` (commented default template, `default_config_file_contents`), `env_overrides.rs` (`apply_env_overrides` flat `JCODE_*` list).
- Validation (SUB): serde with lenient helpers; typed per-config validation functions; test `config_tests.rs` `default_config_template_parses` and per-section round-trip tests (e.g. `session_hibernation_config_defaults_and_roundtrips`).
- How to add reaping settings correctly (INFERRED from the above): (a) define a `ProcessReapingConfig` struct in `jcode-config-types` (new `process.rs`, serde defaults, `deny` nonsense values via validate fn: grace period non-negative ms, CPU threshold 1..=100 percent and duration, allowlist as `Vec<String>` of command or label globs); (b) add a field `process_supervision` / `[processes]` on `Config`; (c) add `JCODE_*` env overrides in `env_overrides.rs`; (d) add commented defaults to `default_file.rs` and keep `default_config_template_parses` green; (e) add migration only if renaming; (f) show it in `display_summary.rs`/change report and any `/config` UI; (g) write `docs/PROCESS_SUPERVISION.md` (the pattern is one doc per feature); (h) ownership record plus unit tests for defaults, round trip, invalid values.

## 6. Surfaces to integrate

| Surface | Where and how it works today | Tag | Integration need |
| --- | --- | --- | --- |
| `bg` tool | `crates/jcode-app-core/src/tool/bg.rs:30` `BgTool` (1168 lines, has `//!`); actions list/status/output/tail/cancel/cleanup/delivery/wait (`:552`); `execute` `:576`; cancel `:693` | SUB | Add owner/process-tree info to list/status; cancel must kill the whole tree; new `reap`/`processes` action or fold into `cleanup` |
| Background manager | `crates/jcode-base/src/background.rs:141` `BackgroundTaskManager` (1863 lines; `//!` at line 1); `cancel` `:1472`, `cancel_with_grace` `:1479`, `reconcile_orphaned_tasks` `:427`, `abort_live_tasks_for_reload` `:1660`; submodules `background/{model,cleanup,elapsed_review,stall_watchdog,tests}.rs` | SUB | Natural owner of task-linked processes; needs extraction (over 500) |
| Bash tool spawn | `crates/jcode-app-core/src/tool/bash.rs:659` `libc::setsid()` in `pre_exec`; `ProcessGroupKillGuard` `:~675-695` SIGKILL via `platform::signal_detached_process_group`; `kill_on_drop(true)` `:981`; detached spawn `:1160` | VERIFIED | Route through supervisor; group kill is Unix only (`#[cfg(unix)]` guard) |
| Browser tool | `crates/jcode-app-core/src/tool/browser.rs` (1385 lines, no `//!`); `Command::new(bin)` + `kill_on_drop` at `:1150-1152`. Headless Chrome launches are not in this file by grep; locate real Chrome spawn (candidates `crates/jcode-base/src/browser*.rs`, `crates/jcode-companion`) | VERIFIED/INFERRED | Chrome profile/process ownership registration |
| TUI tasks dialog | `crates/jcode-tui/src/tui/dialog_tasks.rs` (`ShellTask` `:16`, `tasks()` `:145`); `app/tasks_dialog.rs` (`stop_task_offline` `:135` calls `background::global().cancel`; `stop_task_remote` `:157` sends runtime command `background_cancel`) | SUB | Show owned processes and reap actions |
| Info widget | `crates/jcode-tui/src/tui/info_widget_swarm_background.rs:71` `render_background_widget`; `BackgroundInfo` `info_widget.rs:310` | SUB | Count or warn of orphan processes |
| Side panel | `crates/jcode-side-panel-types`; no background content found | SUB | Optional only |
| Slash commands | `/tasks` registered `crates/jcode-protocol/src/command/native/entries.rs:151`; handlers `jcode-tui/src/tui/app/state_ui.rs:1726`, remote `app/remote/key_handling.rs:500`. `/cancel` `/stop` cancel the prompt only (`entries.rs:115`). No `/ps`, `/kill`, `/bg` | SUB | Add `/processes` or extend `/tasks`; registry entry plus local and remote handlers; command ownership doc |
| CLI | `src/cli/args.rs:205` `Command` enum (`Debug` `:435`, `Session` `:471`, `ServerCommand` `:841` Stop `:899`); `session` has only `Rename` (`args_management.rs:18`); daemon stop uses group SIGTERM then SIGKILL `src/cli/commands.rs:2552-2613` (VERIFIED) | SUB/VERIFIED | New `jcode processes list|reap|kill` (or `server cleanup`) subcommand |
| Notifications | `crates/jcode-app-core/src/server/background_tasks.rs:82,187,447` emit `ServerEvent::Notification`; markdown in `message_notifications.rs:95`; push summary `mobile_push_summary.rs` | SUB | Notify when reaper kills or finds an orphan |
| Session picker | `crates/jcode-tui/src/tui/session_picker.rs` (crashed group `:103`, `:295`); `SessionStatus` `crates/jcode-session-types/src/lib.rs:159`; crash code `crates/jcode-base/src/session/crash.rs` | SUB | Show per-session leftover processes; crash recovery should reap |
| Presence markers | `crates/jcode-storage/src/active_pids.rs` (550 lines, `//!` header); PID liveness `platform::is_process_running` | VERIFIED | Seed for a persistent process registry |
| Protocol/SDK/harness | Wire `BackgroundTool{id}` `crates/jcode-protocol/src/wire.rs:104`, event `BackgroundToolResult` `wire/events.rs:493`; harness `requests.rs:358`, `events.rs:265,290`; harness server scrapes markdown (`jcode-harness-api-server/src/background_progress.rs`); SDK `crates/jcode-sdk/src/client.rs:1555`; runtime command `background_cancel` in `server/runtime_commands.rs`. No wire list/status request for tasks | SUB | Typed `ProcessList`/`ProcessReaped` request and event on wire, SDK, harness; TypeScript SDK parity test (`cargo test -p jcode-sdk parity`, `ci.yml:184`) |
| Telemetry | `TELEMETRY.md` (536 lines, one `###` per event); code `crates/jcode-telemetry-core/src/{lifecycle,session_outcome,usage_outbox,...}.rs`; no enforcing check found | SUB/INFERRED | If any event is added, update TELEMETRY.md; default: none, privacy-preserving counters only |
| Logging | `crates/jcode-logging/src/lib.rs`: `info/warn/error`, `event_info(name, fields)` etc., `watchdog.rs` | SUB | Structured events for spawn, adopt, reap, kill |
| Config | see section 5 | | |
| Docs | per-feature file in `docs/` (e.g. `TOOL_BACKGROUND_TIMEOUT.md`, `MEMORY_INCIDENT_RUNBOOK.md`, `RELOAD_STORM_LATENCY.md`) | VERIFIED | New `docs/PROCESS_SUPERVISION.md` plus runbook |
| Changelog | `changelog/README.md`: one `v<ver>.json` per release written during `/cut-release`, schema `{version,date,title?,highlights,improvements,fixes}`; latest `v1.1.0.json` | VERIFIED | Add a `fixes` entry in the release commit, not before |
| Scratch cleanup | `crates/jcode-base/src/scratch_maintenance.rs` (276 lines, `//!`), called `server.rs:2026` `prune_stale_scratch` | VERIFIED | Precedent for a periodic server-side janitor |
| Reload | `crates/jcode-app-core/src/server/reload.rs` (680 lines; mentions kill_on_drop leak at `:213`); `bench_reload_storm.py`; `docs/RELOAD_STORM_LATENCY.md` | SUB/VERIFIED | Reload wrappers are in the leak list; must be tracked |
| Other spawn sites that bypass `platform` | `process_group(0)` or `setsid` at `src/cli/companion_autostart.rs:67`, `src/cli/ssh_transport.rs:368`, `cloud_env.rs:165`, `cloud_mux.rs:127`, `commands/menubar.rs:201`, `jcode-tui .../cloud_git.rs:224`, `dictation.rs:508`, `commands_desktop.rs:93`, `jcode-voice/src/command_capture.rs:65`, `jcode-desktop-open/src/lib.rs:84`, `chatgpt_web_instance.rs` | VERIFIED (grep) | Migration list for the shared helper |

## 7. Platform helpers: `crates/jcode-base/src/platform.rs`

VERIFIED: 522 lines, no `//!` header (first line is `use std::path::Path;`). Functions: `symlink_or_copy` `:138`, `set_permissions_executable` `:174`, `raise_nofile_limit_best_effort` `:192`, `is_process_running(pid)` `:250` (kill 0, Linux zombie filter via `/proc/<pid>/stat`, Windows OpenProcess/GetExitCodeProcess), `signal_detached_process_group(pid, signal)` `:290` (Unix `kill(-pid)`; Windows branch follows), `try_reap_child_process` `:353`, `atomic_symlink_swap` `:388`, `spawn_detached` `:409` (Unix `pre_exec setsid`; Windows `CREATE_NEW_PROCESS_GROUP | DETACHED_PROCESS` at `:427-429`), `spawn_detached_without_console_window` `:446` (`CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW` `:458-460`), `reap_detached` `:466`, `replace_process` `:499`; macOS power inhibitor module at top. Tests `platform_tests.rs` included at `:520`.
Seed assessment (INFERRED): good seed for primitives (liveness, group signal, detached spawn, reap), but it is a mixed grab-bag (power, symlinks, rlimit) and has no process-tree enumeration, no Windows Job Object, no parent-death binding, no process identity (start time) to guard PID reuse. Plan: extract the process-related functions into the new process crate and keep `platform.rs` as a thin `pub use` facade (re-export policy).

## 8. Line counts and `//!` headers for likely-touched files

| File | Lines | `//!` header |
| --- | ---: | --- |
| `crates/jcode-app-core/src/tool/bash.rs` | 1486 | no |
| `.../tool/bash_tests.rs` | 1442 | no |
| `crates/jcode-base/src/background.rs` | 1863 | yes, plain summary (no tree) |
| `.../background/model.rs` | 287 | no |
| `.../background/{cleanup 116, elapsed_review 129, stall_watchdog 159}.rs`, `tests.rs` 1473 | | no |
| `crates/jcode-app-core/src/tool/browser.rs` | 1385 | no |
| `crates/jcode-base/src/platform.rs` | 522 | no |
| `crates/jcode-base/src/scratch_maintenance.rs` | 276 | yes (plain) |
| `crates/jcode-storage/src/active_pids.rs` | 550 | yes (plain) |
| `crates/jcode-app-core/src/server.rs` | 2192 | no (starts `mod account_usage;`) |
| `crates/jcode-base/src/session.rs` | 1828 | yes (`//! Canonical session records...`, has an "Inbound tree" mention) |
| `crates/jcode-base/src/session/crash.rs` | 737 | no |
| `crates/jcode-app-core/src/tool/bg.rs` | 1168 | yes (plain) |
| `crates/jcode-app-core/src/tool/mcp.rs` | 1220 | yes |
| `.../tool/lsp.rs` | 1027 | yes |
| `crates/jcode-base/src/mcp/{manager 1480, client 1019, oauth 1396, protocol 1161, remote 1062, pool 769, schema_cache 465, budget 275, tool 433}.rs` | | yes (`client.rs` and `child_env.rs` use the `Purpose:` form) |

`server/*.rs` (VERIFIED listing): about 190 files; over 500 lines and no header include `server.rs` 2192, `client_session.rs` 2074, `comm_control.rs` 2323, `swarm.rs` 2303, `provider_control.rs` 1665, `client_state.rs` 1441, `client_lightweight_control.rs` 1186, `comm_session.rs` 1256, `util.rs` 1177, `state.rs` 1144, `background_tasks.rs` 1068, `debug_command_exec.rs` 975, `reload_state.rs` 970, `live_turn.rs` 921 (has `//!`). `client_lifecycle.rs` (3987) has a `Purpose:` header; `client_actions.rs`, `runtime_commands.rs`, `usage_limit_resume.rs`, `jade_relay.rs` (1339, no header) also exceed 500. Files in `server/` with a `//!` first line are the minority of small modules. None have the full outbound-tree header except those carrying `Purpose:`.

## Recommended phase-file template (derived from the prior plan)

```
# Phase NN: <title>
Execution mode: parallel domain track | serial barrier
Depends on: <milestone IDs and phases>
Produces: <named compiled artifacts and milestone IDs>

## Goal, findings covered, and limits          (table: leftover class / spawn site -> contract)
## Evidence and entry conditions               (path:line chains, tagged VERIFIED / INFERRED)
## Proposed modules and owners                 (file tree with line budgets <=500; interface table)
## Tasks and sequencing                        (IDs L<NN>-<nn>; each names its milestone)
## Parallel lanes, dependencies and locks      (single integrator for shared files)
## Configuration, migration, rollback and data scope
## Failures, races, cancellation and security  (PID reuse, kill races, platform differences)
## Surface contracts and acceptance            (table: TUI, bg tool, CLI, SDK/harness, server, Windows/macOS/Linux)
## Header policy and extraction ledger         (table: existing file, lines, decision, owner; ownership JSON entries)
## Handoffs and completion gates               (milestone = tested artifact, not prose)
```
Plus: `README.md`, `milestone-graph.json` (same schema), generalised `validate-plan.mjs`, `implementation/STATE.md`, per-phase checks for the same 7 regexes, and phase 00-equivalent standards track pointing at the existing `scripts/architecture` gate instead of rebuilding it.

## Key facts for the plan author

1. The header and 500-line gate already exist and run on changed files in CI; the plan must supply ownership records and headers for every touched file, and extraction decisions for each touched file over 500 (bash.rs, background.rs, bg.rs, server.rs, browser.rs, session.rs, session/crash.rs and tests over the 1200 ratchet like `bash_tests.rs`, `background/tests.rs`).
2. Whole-repo gate currently red (7030 errors); do not claim it passes, only the touched scope.
3. Recommended owner: new `jcode-process` crate over `jcode-core` (option 1), facade in `jcode-base::platform`.
4. Windows tests do not execute in `ci.yml` today; add a real executing Windows job.
5. Not checked: exact content of `scripts/architecture/cohorts.py` phase constraint, where headless Chrome is actually spawned, `jcode-telemetry-core` event list, runtime-command handler internals.
