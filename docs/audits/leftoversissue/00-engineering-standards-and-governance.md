# Phase 00: Engineering standards and governance

Execution mode: parallel
Depends on: none (G0); G0 (G1 and G2)
Produces:
- G0: the ownership fragment `architecture/process-supervision-ownership.json` wired into `architecture/module-ownership.json`, the owner-name and fragment rules, the ledger `implementation/STATE.md`, the shared plan validator with this plan's wrapper, and a header renderer that writes each language's comment syntax (L00-12).
- G1: CI that runs, not only compiles, the process-cleanup tests on Linux, macOS and Windows through one cohort runner with a zero-test guard; the same runner in a FreeBSD VM job (`freebsd-process.yml`, D15) under an unprivileged user, path-filtered on the process crates; two Linux capability steps, one with a delegated cgroup directory and one with a running user manager; and the raw-spawn checker in report mode.
- G2: an extraction decision in `architecture/extraction-decisions.json` for every code file over 500 lines that any phase of this plan changes (section 10).

Contracts: [README](README.md) sections 2, 5, 6, 7 and 9 (binding rulings K01 to K51), [FINDINGS](FINDINGS.md) and [milestone graph](milestone-graph.json). Baseline: commit `314c250d67`. Every `path:line` below was re-read at that commit on 2026-12-01.

## 1. Goal, findings covered and limits

Phase 00 makes the rest of the plan checkable. It does not change runtime behavior.

| Finding | Finding and evidence | Contract that closes it | Milestone |
| --- | --- | --- | --- |
| F12 | No test covers these leak scenarios. The grandchild-cleanup test `cancelling_a_timeout_promoted_shell_stops_its_children` is `#[cfg(unix)]` (`crates/jcode-app-core/src/tool/bash_tests.rs:1401-1403`), but no CI step runs app-core bash tests on any OS: the only bash filter, `tool::bash::tests::test_stdin_forwarding` (`.github/workflows/ci.yml:458`), matches no test at the baseline. | The cohort runner (L00-06) runs the process cohorts of section 4.2 on Linux, macOS and Windows, and in the FreeBSD VM (L00-11, D15). An entry that passes fewer tests than its `min_passed` fails the job. | G1 |
| F35 | Confirmed. The scoped gate on `crates/jcode-app-core/src/tool/bash.rs` reports three errors: no extraction decision, no Purpose header, and no per-file record. | G0 gives the fragment and the rules. G2 gives every decision. Each owning phase adds the record and renders the header in the change that touches the file (section 10). | G0, G2 |
| F36 | Windows tests compile in CI but do not run. The 19 "targeted Windows validation tests" (`.github/workflows/ci.yml:594-624`) run `cargo test --lib <name>` without `-p` (`:623`). That selects only the root `jcode` package, which holds none of the 19, so each invocation reports `running 0 tests` and passes. The Windows tree-kill test `signal_detached_process_group_terminates_descendant_tree` (`crates/jcode-base/src/platform_tests.rs:116-118`) never runs. The `-p` steps at `.github/workflows/ci.yml:626-668` do execute. | L00-06 and L00-08 replace the targeted step with cohort entries that name their package. The zero-test guard makes a silent zero-test run impossible. | G1 |

Limits:
- The raw-spawn checker scans Rust under `src/` and `crates/` only. TypeScript (`sdk/typescript`), the telemetry worker and shell scripts are out of its scope, and this limit is printed in its report header.
- The checker is lexical. It resolves `use` aliases per file but does not follow macros or re-exports. A site hidden behind a macro or a re-exported builder is a residual risk; phase 11 measures it with the enforce run plus a `git grep` cross-check (section 8).
- The whole-repo architecture gate stays red (7030 errors at the baseline, research 05 section 2). This phase proves only its touched scope.

## 2. Evidence and entry conditions

| Claim | Evidence | Status |
| --- | --- | --- |
| The grandchild test is Unix, not Linux | `crates/jcode-app-core/src/tool/bash_tests.rs:1401` `#[cfg(unix)]`, test at `:1403` | VERIFIED |
| Bash tests live under `tool::bash::tests::` | `#[path = "bash_tests.rs"] mod tests;` at `crates/jcode-app-core/src/tool/bash.rs:1485-1486` | VERIFIED |
| The CI bash filter matches nothing | `.github/workflows/ci.yml:458` filters `tool::bash::tests::test_stdin_forwarding`; `git grep stdin_forwarding HEAD -- crates/jcode-app-core/src` returns nothing | VERIFIED |
| Other app-core CI filters are unrelated to processes | `.github/workflows/ci.yml:330` (`retention_readiness`), `:358` (`browser_session`) | VERIFIED |
| The Linux and macOS jobs compile only the root crate's tests | `.github/workflows/ci.yml:316-320` `--lib --bins --no-run` without `-p` | VERIFIED |
| A non-virtual workspace without `default-members` tests only the root package | `Cargo.toml:1` `[package]`, `:8` `[workspace]`, no `default-members`; https://doc.rust-lang.org/cargo/commands/cargo-test.html (package selection) | VERIFIED |
| The Windows targeted step runs zero tests | `.github/workflows/ci.yml:594-624`, invocation `:623`; upstream run https://github.com/1jehuang/jcode/actions/runs/46598888551/job/142474806689 prints `running 0 tests` with `388 filtered out` for each name | VERIFIED |
| Where the 19 tests actually live | `jcode-base`: auth tests (3), `platform_tests.rs` (2), file history (1); `jcode-app-core`: `server/socket_tests.rs` (2), `tool/bash_utf8_truncation_tests.rs` (1); `jcode-transport` `windows.rs` (5); `jcode-tui` `issue_496_input_routing.rs` (3), `issue_497_copy_ctrl_c.rs` (2) | VERIFIED |
| `jcode-transport` already runs on Windows, path-filtered | `.github/workflows/windows-transport.yml:5-14` (paths), `:71` `justrust test -p jcode-transport` | VERIFIED |
| The executing Windows `-p` steps | `.github/workflows/ci.yml:626-668` (setup-hints, `power_inhibit::tests::windows_`, `process_memory::tests::`, `tool::agentgrep::tests::search_cancellation_`, `background::tests::adopted_task_`, launcher sweep) | VERIFIED |
| The Windows job never calls Python | `.github/workflows/ci.yml:545-737` uses `scripts/invoke_cargo_with_timeout.ps1` only | VERIFIED |
| The windows-2022 image ships Python 3.12, but PATH is not documented | https://github.com/actions/runner-images/blob/main/images/windows/Windows2022-Readme.md | INFERRED (PATH) |
| A path recorded in two fragments fails every gate run | `scripts/architecture/manifest.py:45` raises `ValueError`; `scripts/architecture/check.py:162` returns exit 2 | VERIFIED |
| Records can only name tracked paths and edge targets | `scripts/architecture/manifest.py:58` (unknown manifest path), `:97` (unknown edge target) | VERIFIED |
| A touched code file without a record or header fails its scope | `scripts/architecture/check.py:67-69` (record pending), `:77-78` (missing Purpose header) | VERIFIED |
| Rust `mod`, `#[path]` and `include!` must appear as outbound edges | `scripts/architecture/check.py:97` calls `rust_edges.verify` | VERIFIED |
| Extraction decision rules | `scripts/architecture/extraction_ledger.py:13-15` (11 required fields), `:25-27` (stale path), `:31-32` (500-line skip), `:41-42` (owner equals record owner), `:43-44` (sha256), `:45-46` (only `bounded-exception` passes), `:47-49` (`reason`, `rereview_trigger`), `:50-52` (`max_lines`), `:53-58` (future `expires`) | VERIFIED |
| An unrecorded file has owner `None`, so its decision reports an owner mismatch until a record exists | scoped run of `check.py --only crates/jcode-app-core/src/tool/bash.rs` on 2026-12-01 | VERIFIED |
| Scoped runs keep only errors whose path is in scope, plus global errors | `scripts/architecture/scope.py:29-45` | VERIFIED |
| Existing decisions expire within days | `architecture/extraction-decisions.json`: `ci.yml`, `hooks.rs`, `hooks/plugin_hooks.rs` and `mcp/client.rs` expire 2026-12-07; `client_lifecycle.rs` (max 3973, now 3987 lines), `client_lifecycle_tests.rs` (max 1796, 1797 lines), `tool/mod.rs` (max 1768, now 1771 lines) and `auth/mod.rs` (max 1685, 1685 lines) expire 2026-12-08, and the first three already fail. Eight decisions exist; six cover files this plan changes (section 10.2) | VERIFIED |
| No cohort change is needed | `scripts/architecture/cohorts.py:17` limits cohort phases to 00-08 and `:55-59` requires harmonization evidence and the `phaseNN-` prefix, so a new `leftovers-*` cohort would be rejected. New paths already match the residual rules `architecture/inventory-cohorts.json:52` (`crates/**`, `src/**`), `:55` (`scripts/**`) and `:56` (`docs/**`). Record owners are free text. | VERIFIED |
| Hosted Linux runners give the job passwordless `sudo` | `.github/workflows/ci.yml:290-291` (`sudo apt-get` in the `build` job) | VERIFIED |
| Phase 01 changes eleven more files over 500 lines than the first G2 list held | phase 01 section 10; `wc -l` at the baseline | VERIFIED |
| Other lanes edit ownership fragments concurrently | `git status` in the main checkout on 2026-12-01 shows uncommitted edits to `architecture/extension-runtime-ownership.json` and `architecture/policy-guard-ownership.json` | VERIFIED |
| Reusable scan helpers exist | `scripts/rust_safety_scan.py:9` `code_only`, `:48` `module_paths`, `:59` `test_module_files`, `:92` `production_lines` | VERIFIED |
| Spawn sites hide behind aliases | `crates/jcode-app-core/src/tool/bash.rs:16` `Command as StdCommand`, `:25` `Command as TokioCommand`; `src/cli/dispatch.rs:5` `Command as ProcessCommand` | VERIFIED |
| About 366 raw-spawn sites in about 146 files outside tests | `git grep` count at the baseline, before alias resolution | INFERRED |
| The prior validator is generic only in parts | `docs/audits/slashcommands/harmonizationplan/validate-plan.mjs:17-22` reads plan-specific inputs; `:53-58` interleaves command-report checks inside the generic phase loop; `:59-123` holds the generic requirement, marker, graph and link checks; `:124-147` writes command coverage | VERIFIED |
| FreeBSD has a VM workflow that builds `-p jcode` and runs only `jcode-base` tests whose names match `platform`; it triggers on `workflow_dispatch`, a push to its own file and a weekly cron, never on a pull request | `.github/workflows/freebsd-smoke.yml:17-30` (triggers), `:49-56` (`vmactions/freebsd-vm@v1`, release `15.1`, `usesh`, `mem: 6144`, `cpu: 4`), `:60` (`pkg install -y rust cmake gmake pkgconf bash git`), `:84`, `:92`, `:96` (build and the `platform` filter) | VERIFIED |
| `ci.yml` has no FreeBSD job, and the release build on FreeBSD is `continue-on-error` and runs no tests | `git grep -ci freebsd` on `.github/workflows/ci.yml` at the baseline returns 0; `.github/workflows/release.yml:775-864` (job `build-freebsd`: `cargo build --locked --release -p jcode --bin jcode` and `--version` only) | VERIFIED |
| A FreeBSD VM step runs as the VM's root unless the script drops to another user. Root passes every debug and signal permission check, so a root run would hide the `EPERM` and `None`-field paths of FreeBSD limits F-3 and F-5 | `vmactions/freebsd-vm` README (steps run through `sh`); research [06](research/06-freebsd.md) section B (`p_candebug`, `cr_cansignal`) | INFERRED (root) |
| The Windows-only dependency table is `cfg(windows)` and `libc` is unconditional, so FreeBSD takes the Unix path in every manifest and needs no manifest edit | `crates/jcode-base/Cargo.toml:151`, `crates/jcode-core/Cargo.toml:10` | VERIFIED |
| Phase files do not share section numbering | phase 04 and 05 start at `## 2.`, phase 09 has 11 sections and numbers Goal as 2, phase 10 numbers its sections 1 to 10, phase 03 has no lanes section | VERIFIED |

Entry conditions: none for G0. G1 and G2 need G0 (the fragment must be included before any record is added).

## 3. Decisions taken in this phase

1. **Record owners.** Each phase writes this owner on every new record. README K33 makes this table binding.

   | Phase | Record owner |
   | --- | --- |
   | 00 | `phase00-leftovers-governance` |
   | 01 | `phase01-process-primitives` |
   | 02 | `phase02-process-lineage` |
   | 03 | `phase03-process-ledger` (phase 03 section 10) |
   | 04 | `phase04-shell-ownership` (phase 04 section 10) |
   | 05 | `phase05-session-lifecycle` |
   | 06 | `phase06-service-processes` (phase 06 section 10) |
   | 07 | `phase07-managed-browser` |
   | 08 | `phase08-scratch-isolation` |
   | 09 | `phase09-process-governance` (phase 09 section 10) |
   | 10 | `phase10-process-surfaces` (K33) |

   A file that already has a record keeps its owner (K33). At the baseline that applies to `crates/jcode-base/src/hooks.rs`, `crates/jcode-base/src/hooks/process.rs`, `crates/jcode-base/src/hooks/plugin_hooks.rs` and `crates/jcode-base/src/mcp/client.rs` (`phase04-extensions`), `crates/jcode-app-core/src/tool/mod.rs` (`phase00-crate-jcode-app-core`), `crates/jcode-app-core/src/server/client_lifecycle.rs` (`application-server`) and `.github/workflows/ci.yml` (`phase00-ci`).
2. **One fragment rule.** Before adding a record, run `grep -l '"<path>"' architecture/*.json`.
   - If the path has a record, edit that record where it is.
   - Otherwise the new record goes into `architecture/process-supervision-ownership.json`.

   This supersedes the fragment choices in phase 05 section 4 (`daemon-dispatch-ownership.json`, `app-core-ownership.json`), phase 07 section 10 (`base-ownership.json`, `app-core-ownership.json`) and phase 08 section 10 (`base-ownership.json`). Those fragments are edited by harmonization lanes at the same time, and a path recorded twice stops every gate run with exit 2 (`scripts/architecture/manifest.py:45`). This also answers phase 05's question: `crash_scan.rs` and the CLI files go into `process-supervision-ownership.json`, because no fragment records `src/cli/` outside `src/cli/acp/` and `crates/jcode-base/src/session/crash.rs` has no record.
3. **Header rendering.** In the change that adds or edits a code file, the phase does three things:
   - adds or updates the record;
   - runs `python3 -m scripts.architecture.render_headers --write <every changed code path>`;
   - re-renders every reusable file whose inbound tree gained or lost a consumer, because a reusable file's inbound tree is derived from other records' outbound edges.

   `render_headers` writes the comment syntax of the file's language (L00-12): `//!` for Rust, `//` for `.mjs`, `.js` and `.ts`, `#` for Python, shell, PowerShell and workflow YAML, `--` for SQL. It keeps a leading shebang or Python coding line in place, replaces only the leading header comment lines, refuses license comments, and raises on a language it has no syntax for, so it never rewrites code.
4. **Cohorts stay as they are.** No change to `cohorts.py` or `inventory-cohorts.json` (section 2 evidence). The proof is in L00-03 and L00-06, where new `scripts/**` and `docs/**` code passes `check --only`, and in the X1 handoff for `crates/jcode-process/**`.
5. **Validation: generalize the prior validator.** The generic checks at `docs/audits/slashcommands/harmonizationplan/validate-plan.mjs:59-123` move into a shared core. Both plans call it through thin wrappers. This plan's wrapper adds the FINDINGS, task, citation and template checks (section 4.4). Keeping two copies would break the plan's own reuse rule (README section 5).
6. **Interim disposition for G2.** Every G2 decision starts as `bounded-exception` with `max_lines` equal to the baseline count. That is the only disposition the gate accepts (`scripts/architecture/extraction_ledger.py:45-46`). The planned split goes into `destinations` and `migration`, and `rereview_trigger` names the owning phase's first change. Every later change to the file must, in that same change:
   - refresh `sha256`, since every byte change invalidates the decision (`:43-44`);
   - set `max_lines` within the budget in section 10;
   - perform the extraction the row names.

   Once the file is at or under 500 lines, the decision stays as history and is skipped by the gate (`:31-32`). A file that is deleted by a split has its decision removed in the same change (`:25-27`).
7. **File size (K34).** No file this plan creates exceeds 500 lines, test files (`*_tests.rs`, `tests/`, fixtures) included. Every line budget in a phase file's section 4 or 10 is at most 500 for a new file. No extraction decision is ever written for a file this plan creates, so the gate fails any new file that grows past 500 lines.

## 4. Proposed modules and owners

### 4.1 File tree

```
architecture/
├── module-ownership.json                       +1 include entry
├── process-supervision-ownership.json          new fragment, grows per phase
└── extraction-decisions.json                   +79 decisions, 1 renewal (G2)
docs/audits/leftoversissue/
├── implementation/STATE.md                     new ledger (doc)
└── validate-plan.mjs                     <=120 this plan's validator config and extra checks
docs/audits/slashcommands/harmonizationplan/
└── validate-plan.mjs                     <=120 migrated to the core, identical output
scripts/plan/
├── validate_plan_core.mjs                <=300 shared checks: files, requirements, markers, graph, links
└── validate_plan_core.test.mjs           <=250 node:test fixtures
scripts/
├── ci_test_cohorts.py                    <=220 cohort runner with zero-test guard
├── ci_test_cohorts.json                         cohort data
├── test_ci_test_cohorts.py               <=200 unittest
├── check_raw_spawns.py                   <=400 raw-spawn checker
├── raw_spawn_allowlist.json                     allowlist data
└── test_check_raw_spawns.py              <=350 unittest with fixture sources
.github/workflows/ci.yml                  <=1000 edited (existing bounded exception)
.github/workflows/freebsd-process.yml     <=120 new: FreeBSD VM job for the process suites (D15)
tests/test_ci_workflow_guards.py           <=300 six new guards
```

Every new code file gets a record (owner `phase00-leftovers-governance`) and a version-1 header in the change that adds it. The harmonization validator keeps cohort-derived owner `phase00-harmonization-plan` on its new record.

### 4.2 Interfaces

| Interface | Contract |
| --- | --- |
| `python3 scripts/ci_test_cohorts.py --os {linux,macos,windows,freebsd} --target <triple> [--step <name>] [--only <name>]... [--dry-run]` | Runs every entry that lists that OS and whose `step` equals `--step` (default `default`), in file order, and continues after a failure so one log shows all results. Exit 0 if all pass. Exit 1 if any entry fails: cargo failed, passed fewer than `min_passed`, or timed out. Exit 2 on a schema error. Each entry runs with a fresh temporary `JCODE_HOME` and `JCODE_TEST_SESSION=1` (README section 5). A `--step` that selects no entry prints `cohorts: 0 entries for step <name>` and exits 0; the L00-10 (G1) guard makes the capability steps' entries mandatory once their tests exist. |
| `scripts/ci_test_cohorts.json` | `{"version": 1, "cohorts": [{"name", "package", "kind": "lib" or "test", "test" (when kind is test), "filters": [..], "exact": bool, "os": [..], "cargo_args": {"<os>": [..]}, "test_threads": int, "timeout_s": int, "min_passed": int, "owner", "step" (optional: `default`, `cgroup-delegated` or `user-manager`, the CI step that runs the entry, L00-10)}]}`. The `passed` count is the sum over all `test result: ok. N passed` lines of that run. |
| `python3 scripts/check_raw_spawns.py [--report or --enforce] [--json] [--write-baseline --owner <o> --migrate-by <milestone> --reason <r>]` | `--report` (default, CI until phase 11) prints new, stale and per-class counts and exits 0. `--enforce` exits 1 on any new site, any stale entry, or any entry with `class: "pending"`. A schema error exits 2 in every mode. `--write-baseline --owner <o> --migrate-by <milestone> --reason <r>` appends unlisted sites as entries with `class: "pending"` and that `migrate_by`. |
| `scripts/raw_spawn_allowlist.json` | `{"version": 1, "entries": [{"path", "symbol", "kind", "count", "class", "migrate_by" (only when `class` is `"pending"`), "owner", "reason"}]}`. `symbol` is the enclosing `fn` name. `kind` is one of `command`, `exec`, `fork`, `posix_spawn`, `create_process`, `shell_execute`, `open`. Every entry has a `class`. Its value is exactly one of the six README K23 classes (`user-handoff`, `jcode-runtime`, `self-bounded`, `bounded-one-shot`, `exec-in-place`, `sdk-host`) or `"pending"` (K39). `migrate_by` is present if and only if `class` is `"pending"`. It names the milestone in `milestone-graph.json` by which the owner moves the site into `jcode-process` or gives it a K23 class. `pending` entries reach zero by F1. |
| `validatePlan(config)` in `scripts/plan/validate_plan_core.mjs` | Takes a config (`root`, `phaseFiles`, `graph`, `requirements`, `linkMode`: `absolute` or `relative`, `emDash`: `warn` or `error`, `serialFrom`, `exemptions`, `perPhase(file, text, errors)` hook) and returns `{errors, warnings, checked_local_links}`. Wrappers print JSON and exit 1 on errors. |

### 4.3 Raw-spawn detection rules

- **Files scanned.** Rust files under `src/` and `crates/`, minus:
  - `crates/jcode-process/`;
  - every `tests/` and `benches/` directory, `build.rs` and `*_tests.rs`;
  - items masked by `rust_safety_scan.production_lines` (`#[cfg(test)]` modules);
  - files returned by `test_module_files`.
- **Aliases.** Each file's `use` declarations are parsed, including grouped and renamed imports. `Command` imported from `std::process` or `tokio::process` under any alias counts. A bare `Command::new` counts unless the file imports `Command` from a non-process path, such as `clap::Command`.
- **Patterns.**
  - `kind: command`: `std::process::Command::new`, `tokio::process::Command::new`, `process::Command::new`, and alias `::new` calls.
  - `kind: exec`: `CommandExt::exec` and `.exec()` on a resolved command.
  - `kind: fork` and `kind: posix_spawn`: `libc::{fork, vfork, posix_spawn, posix_spawnp, execv, execvp, execve, daemon}`, the FreeBSD forms `libc::{pdfork, rfork}`, and `nix::unistd::{fork, execv, execvp, execve}`.
  - `kind: create_process` and `kind: shell_execute`: `CreateProcessW`, `CreateProcessA`, `CreateProcessAsUserW`, `ShellExecuteW` and `ShellExecuteExW` through `windows-sys` or `windows`.
  - `kind: open`: `open::that`, `that_detached`, `that_in_background`, `with` and `with_detached`.
- **Matching.** Sites group by `(path, symbol, kind)`. An entry matches when its count equals the number of sites in the group. Moving code inside a function does not churn the allowlist; adding a spawn to a function does.

### 4.4 Plan validator checks for this plan

The wrapper `docs/audits/leftoversissue/validate-plan.mjs` passes the 15 phase files from README section 4, `linkMode: relative` and `emDash: error`, and adds these checks:
1. **Header lines.** The header lines `Execution mode:`, `Depends on:` and `Produces:` are present.
2. **Template sections.** The template sections appear in order, matched by keyword, not number: Goal, Evidence, modules, Tasks, lanes, Configuration, Failures, Surface, Header, Handoffs.
3. **FINDINGS rows.** Each FINDINGS row links one existing phase file, and its milestone exists in `milestone-graph.json` with that file's phase.
4. **Task IDs.** The first occurrence of each `L<NN>-<nn>` in its own phase file is on a line that also names a milestone of phase `NN`.
5. **Citations.** Each backticked `path:line` or `path:start-end` citation resolves against `git show 314c250d67:<path>`. Using the baseline keeps old citations valid as code moves.
6. **Generic checks.** The milestone graph is acyclic and its handoff keys are known. No unfinished-work markers remain (the regex at `validate-plan.mjs` `:68`).

## 5. Tasks and sequencing

| Task | Milestone | Files | Work | Acceptance |
| --- | --- | --- | --- | --- |
| L00-01 | G0 | `architecture/process-supervision-ownership.json` (new, `{"version": 1, "files": {}}`), `architecture/module-ownership.json` (`includes` +1) | Create the fragment and append it to `includes`. | `python3 -c "from pathlib import Path; from scripts.architecture import manifest; manifest.load(Path('architecture/module-ownership.json'))"` exits 0; `python3 -m unittest scripts/test_architecture.py` passes; `python3 -m scripts.architecture.check --only architecture/module-ownership.json` reports `global_errors: []`. |
| L00-02 | G0 | `docs/audits/leftoversissue/implementation/STATE.md` (new) | Create the ledger with the sections in section 7.1, the owner table and fragment rule of section 3, and the first validation queue. | `node docs/audits/leftoversissue/validate-plan.mjs` (from L00-03) checks that STATE.md exists and has its seven headings, and exits 0. |
| L00-03 | G0 | `scripts/plan/validate_plan_core.mjs`, `scripts/plan/validate_plan_core.test.mjs`, `docs/audits/leftoversissue/validate-plan.mjs`, records in `process-supervision-ownership.json`, rendered headers | Build the core from `docs/audits/slashcommands/harmonizationplan/validate-plan.mjs:57-123`, parametrised as in section 4.2, plus this plan's checks from section 4.4. | `node --test "scripts/plan/*.test.mjs"` passes, including fixtures for a cycle, a bad relative link, an out-of-range citation, a misowned finding and a task without a milestone; `node docs/audits/leftoversissue/validate-plan.mjs` exits 0 on the complete plan; `python3 -m scripts.architecture.check --only scripts/plan/validate_plan_core.mjs --only scripts/plan/validate_plan_core.test.mjs --only docs/audits/leftoversissue/validate-plan.mjs` exits 0. |
| L00-04 | G0 | `docs/audits/slashcommands/harmonizationplan/validate-plan.mjs`, its new record, rendered header | Move its generic checks onto the core. Its plan-specific inputs (`:17-22`), report-spelling hook (`:53-58`) and coverage writer (`:124-147`) stay in the wrapper. | In scratch worktrees at the base and at the change, `node docs/audits/slashcommands/harmonizationplan/validate-plan.mjs > out.json` produces byte-identical output (`diff` empty); `check --only` on the file exits 0. |
| L00-05 | G0 | `docs/audits/leftoversissue/FINDINGS.md` rows F12 and F36, `docs/audits/leftoversissue/validate-plan.mjs` | The README reconciliation gave F12 and F36 the wording of section 1. Extend the citation check (section 4.4 item 5) to `FINDINGS.md`, so their `ci.yml`, `bash_tests.rs` and `platform_tests.rs` citations stay resolvable. | `git grep -n "runs on Linux only" docs/audits/leftoversissue/FINDINGS.md` returns nothing; `node --test "scripts/plan/*.test.mjs"` includes a fixture FINDINGS row citing `.github/workflows/ci.yml:9999`, which fails; the validator exits 0 on the plan. |
| L00-06 | G1 | `scripts/ci_test_cohorts.py`, `scripts/ci_test_cohorts.json`, `scripts/test_ci_test_cohorts.py`, records, headers | Build the runner and the initial cohorts of section 9.1. On timeout, kill the cargo process: `subprocess.run(timeout=)` kills only the direct child, and a runner job's end reaps the rest. A comment states this limit. | `python3 -m unittest scripts/test_ci_test_cohorts.py` passes, covering `running 0 tests ... 388 filtered out` (fails), two result lines summed, a failed test, a timeout, an unknown OS (exit 2), a missing `min_passed` (exit 2), an unknown `step` (exit 2), and an entry with `step: cgroup-delegated` that runs only under `--step cgroup-delegated`; `python3 scripts/ci_test_cohorts.py --os linux --target x86_64-unknown-linux-gnu --dry-run` lists the Linux entries; `check --only` on the three files exits 0. |
| L00-07 | G1 | `scripts/check_raw_spawns.py`, `scripts/raw_spawn_allowlist.json`, `scripts/test_check_raw_spawns.py`, records, headers | Build the checker (section 4.3). Generate the baseline with `--write-baseline`, then set each entry's owner and `migrate_by` by the handoff table of phase 06 section 4.3:<br>- bash, background, `remote_exec`, `client_actions` and TUI `shell_commands` go to `phase04-shell-ownership`, `migrate_by` B6;<br>- the `commands.rs` server kill path goes to `phase05-session-lifecycle`, `migrate_by` S2;<br>- `platform.rs`, `hooks/process.rs`, `command_capture.rs`, `cloud_git.rs`, `cloud_environment.rs` and `ssh_transport.rs` go to `phase01-process-primitives`, `migrate_by` X3;<br>- every other site goes to `phase06-service-processes`, `migrate_by` V3, which classifies its sites in L06-15. | The unittest passes, with fixtures for each kind, renamed and grouped imports, `clap::Command` (no hit), a `#[cfg(test)]` module (no hit), count drift (new and stale), an empty owner (exit 2), a `class` outside K23 plus `pending` (exit 2), an entry with no `class` (exit 2), a `pending` entry without `migrate_by` (exit 2), a K23-class entry with `migrate_by` (exit 2), and a `migrate_by` that is not a milestone (exit 2); `python3 scripts/check_raw_spawns.py --report` exits 0 and lists zero unowned entries; `--enforce` exits 1 at the baseline because `pending` entries exist; `check --only` on the three files exits 0. |
| L00-08 | G1 | `.github/workflows/ci.yml`, `tests/test_ci_workflow_guards.py`, the `ci.yml` record (outbound edges to the new scripts), its rendered header, its decision in `architecture/extraction-decisions.json` (new `sha256`, `expires` 2027-03-01, `max_lines` 1000 kept) | Make the CI edits of section 9.2. Add guards:<br>- no `cargo test` in `ci.yml` runs a name filter without `-p`;<br>- the Windows job and the build matrix call `scripts/ci_test_cohorts.py`. | `python3 tests/test_ci_workflow_guards.py` passes; `python3 -m scripts.architecture.check --only .github/workflows/ci.yml --only tests/test_ci_workflow_guards.py` exits 0; on the PR's CI run, the logs of `ubuntu-latest`, `macos-latest` and `windows-latest` show every cohort entry with `passed >= min_passed` and the runner's summary line `cohorts: N passed, 0 failed`. |
| L00-09 | G2 | `architecture/extraction-decisions.json` | Add one decision per row of section 10.1 that has no decision yet (79 rows), with every field from `scripts/architecture/extraction_ledger.py:13-15`:<br>- `responsibilities` and `destinations` from the row, `migration` "the owning phase extracts in the change that first edits the file", `rollback` "revert that change; the decision returns to the baseline bound";<br>- `reason` (cohesion or pending extraction), `rereview_trigger` "first change by phase NN", `reviewer` the root integrator;<br>- disposition `bounded-exception`, `max_lines` the baseline count, `sha256` of the bytes at the G2 commit, `expires` 2027-03-01;<br>- `owner` from section 3, or the existing record's owner.<br>Renew the `client_lifecycle.rs` decision now, before phase 05's first change (K35): new `sha256`, `max_lines` 3987, `expires` 2027-03-01, reviewer from its owner `application-server`. The other five rows with existing decisions are refreshed by their first touching change (section 10.2). | `python3 -m scripts.architecture.check $(for p in <section 10.1 paths>; do printf -- '--only %s ' $p; done) \| grep -E 'without reviewed extraction decision\|extraction missing\|exception missing\|invalid exception expiry\|stale extraction path\|invalidated by source change'` prints nothing at the G2 commit, including for `crates/jcode-app-core/src/server/client_lifecycle.rs`. The remaining expected errors are `owner differs`, until the owning phase adds the record, plus the record and header debt. |
| L00-10 | G1 | `.github/workflows/ci.yml` (two steps in the `build` job, Linux only), `tests/test_ci_workflow_guards.py` (two more guards), the `ci.yml` decision refreshed in the same change | Add the two Linux capability steps that phase 01 section 11.3 requests, after the cohort step of section 9.2:<br>- **`cgroup-delegated`:** `sudo mkdir /sys/fs/cgroup/jcode-ci`, `sudo chown -R "$(id -u):$(id -g)" /sys/fs/cgroup/jcode-ci`, move the step shell into it (`echo $$ \| sudo tee /sys/fs/cgroup/jcode-ci/cgroup.procs`), run the probe, then `JCODE_REQUIRE_CGROUP_DELEGATION=1 python3 scripts/ci_test_cohorts.py --os linux --target ${{ matrix.target }} --step cgroup-delegated`.<br>- **`user-manager`:** `sudo loginctl enable-linger "$(id -un)"`, `export XDG_RUNTIME_DIR=/run/user/$(id -u)`, wait up to 30 s for `$XDG_RUNTIME_DIR/bus`, run the probe, then `JCODE_REQUIRE_USER_SCOPE=1 python3 scripts/ci_test_cohorts.py --os linux --target ${{ matrix.target }} --step user-manager`.<br>The probes prove each capability before any phase 01 test exists. The first creates `/sys/fs/cgroup/jcode-ci/probe` as the runner user, moves a `sleep 30` into it, checks that its `/proc/<pid>/cgroup` reads `0::/jcode-ci/probe`, kills it and removes the directory. The second runs `systemd-run --user --scope -p Delegate=yes true`, which makes the same `StartTransientUnit` call as phase 01's `bootstrap_user_scope`.<br>Guards: both steps exist, are gated on `runner.os == 'Linux'`, export their `JCODE_REQUIRE_*` variable and pass their own name to `--step`; once `crates/jcode-process/tests/linux_cgroup.rs` exists, `scripts/ci_test_cohorts.json` holds at least one entry for each of the two steps. | `python3 tests/test_ci_workflow_guards.py` passes, and fails on a fixture workflow without the `user-manager` step and on a fixture cohort file with no `cgroup-delegated` entry beside an existing `linux_cgroup.rs`; `python3 -m scripts.architecture.check --only .github/workflows/ci.yml --only tests/test_ci_workflow_guards.py` exits 0; on the PR's CI run the `ubuntu-latest` log shows both probes passing and each step's cohort summary. |
| L00-11 | G1 | `.github/workflows/freebsd-process.yml` (new, 120), `scripts/ci_test_cohorts.py` (+6), `scripts/ci_test_cohorts.json`, `scripts/check_raw_spawns.py` (+2), `scripts/test_ci_test_cohorts.py`, `scripts/test_check_raw_spawns.py`, `tests/test_ci_workflow_guards.py` (two guards beyond those of L00-08 and L00-10), the record and rendered header of the workflow | Add the FreeBSD VM job, modeled on `.github/workflows/freebsd-smoke.yml:49-97`:<br>- **Triggers.** `workflow_dispatch` with an input `release` (default `15.1`; phase 13 runs 14.5 in its own `freebsd` job, L13-30), and `pull_request` and `push` to the default branch, both with `paths`: `crates/jcode-process/**`, `crates/jcode-base/**`, `crates/jcode-app-core/**`, `crates/jcode-core/**`, `crates/jcode-storage/**`, `crates/jcode-background-types/**`, `scripts/ci_test_cohorts.*`, `Cargo.toml`, `Cargo.lock` and the workflow file itself. `freebsd-smoke.yml` keeps its weekly build.<br>- **Job `process-suites`.** `ubuntu-latest`, `timeout-minutes: 120`, `vmactions/freebsd-vm@v1` with `release: ${{ inputs.release \|\| '15.1' }}`, `usesh: true`, `mem: 6144`, `cpu: 4`. `prepare` runs `pkg install -y rust cmake gmake pkgconf bash git python3`, creates the user with `pw useradd -n jcodeci -m` and runs `chown -R jcodeci` on the synced workspace.<br>- **Run.** Print `uname -a`, `freebsd-version -ku` and `sysctl kern.ipc.shm_allow_removed security.bsd.unprivileged_proc_debug kern.racct.enable`. Then, as `jcodeci` and not as root (section 2), run `python3 scripts/ci_test_cohorts.py --os freebsd --target x86_64-unknown-freebsd` with `CARGO_BUILD_JOBS=3`. Root would pass the permission checks that limits F-3 and F-5 are about.<br>Teach the runner the OS `freebsd`. In `ci_test_cohorts.json`, list `freebsd` on every entry of section 9.1 that passes in the VM at the baseline (the pull request records the list). A later phase adds `freebsd` to an entry whose test fails there today for a reason that phase fixes. Extend the checker's `fork` kind with `pdfork` and `rfork`. Guards: the workflow exists, its `paths` include `crates/jcode-process/**`, it calls the runner with `--os freebsd` and drops to a non-root user first; once `crates/jcode-process/tests/freebsd_reaper.rs` exists, the cohort file holds an entry that lists `freebsd` for it. | `python3 -m unittest scripts/test_ci_test_cohorts.py scripts/test_check_raw_spawns.py` passes, with new cases: `--os freebsd` accepted, `--os openbsd` exits 2, an entry listing only `freebsd` runs only under `--os freebsd`, and a fixture with `libc::pdfork(` is reported as a `fork` site; `python3 tests/test_ci_workflow_guards.py` passes and fails on a fixture workflow that runs the runner as root; `python3 -m scripts.architecture.check --only .github/workflows/freebsd-process.yml --only scripts/ci_test_cohorts.py --only tests/test_ci_workflow_guards.py` exits 0; on the PR's run, the `FreeBSD process suites` log shows `FreeBSD` from `uname -s`, `jcodeci` from `id -un`, and the line `cohorts: N passed, 0 failed` with every entry at or above `min_passed`. |
| L00-12 | G0 | `scripts/architecture/render_headers.py`, `scripts/test_architecture.py` (new renderer cases) | Make the renderer language-aware before L00-03 creates the first `.mjs` file. Baseline `render_headers.py:22` writes `//! ` for `.rs` and `# ` for every other file, which is a syntax error in `.mjs`, `.js` and `.ts`, and `:28-31` refuses every file that starts with `#!`. New rule, keyed on `physical_lines.language`:<br>- rust `//! `; python, shell, powershell and workflow yaml `# `; javascript and typescript `// `; sql `-- `;<br>- any other language raises `no renderer for <language>`;<br>- a leading `#!` line (not Rust's `#![`) and a Python coding line stay first, and the header goes after them, where `headers.py:29-31` already skips them;<br>- a leading `/** */` or `<# #>` block gets the header above it, unless the block holds copyright, license or SPDX text, which is refused. | `python3 -m unittest scripts/test_architecture.py` passes with renderer fixtures for `.rs`, `.py` (plain, shebang, coding line), `.sh` (shebang), `.ps1` (leading `<# #>`), `.yml`, `.mjs` (with `#!/usr/bin/env node`), `.js`, `.ts` (leading `/** */`) and `.sql`. For each fixture the output passes `headers.verify`, a second render is byte-identical and a shebang stays on line 1. A license block is refused and `.html` raises. Rendered `.mjs` and `.js` pass `node --check`, `.sh` passes `bash -n`, `.py` passes `py_compile`. The old test at `scripts/test_architecture.py:221-222` that asserts the shebang refusal is changed to assert the shebang is kept. |

Sequencing: L00-01 first. L00-12 follows at once and lands before L00-03. L00-02 to L00-05 and L00-06, L00-07 then run in parallel. L00-08 lands after L00-03, L00-06 and L00-07. L00-10 lands after L00-06 and in the same `ci.yml` series as L00-08. L00-11 lands after L00-06 and L00-07 and touches no `ci.yml` line. L00-09 needs only L00-01.

## 6. Parallel lanes, dependencies and locks

| Lane | Tasks | Exclusive scope |
| --- | --- | --- |
| A, plan tooling | L00-02 to L00-05 | `scripts/plan/`, both `validate-plan.mjs` files, `implementation/STATE.md`, `FINDINGS.md` rows F12 and F36 |
| B, CI scripts | L00-06, L00-07 | `scripts/ci_test_cohorts.*`, `scripts/test_ci_test_cohorts.py`, `scripts/check_raw_spawns.py`, `scripts/raw_spawn_allowlist.json`, `scripts/test_check_raw_spawns.py` |
| Root | L00-01, L00-08, L00-09, L00-10, L00-11, L00-12 | `architecture/*.json`, `.github/workflows/ci.yml`, `.github/workflows/freebsd-process.yml`, `tests/test_ci_workflow_guards.py` |

Locks:
- **Root-only files.** Only root stages, commits and edits `architecture/*.json` and `ci.yml`. Lanes A and B hand their records to root as JSON fragments, and root adds them in the change that stages the file. Records cannot precede their files (`scripts/architecture/manifest.py:58`, `:97`).
- **Allowlist file.** From phase 01 on, other phases patch `scripts/raw_spawn_allowlist.json` (phase 06 L06-15, and each migrating phase removing its `pending` entries). Root serializes those patches.
- **`ci.yml` patches.** Root applies the requests of other phases: phase 04 L04-23, phase 07 L07-07, and the test suites of phases 03, 09 and 10. Each is a cohort entry in `scripts/ci_test_cohorts.json` where possible, so `ci.yml` itself rarely changes.

## 7. Configuration, migration, rollback and data scope

### 7.1 Ledger `implementation/STATE.md`

It is modelled on `docs/audits/slashcommands/harmonizationplan/implementation/STATE.md` at the baseline, with these headings in order:
1. **Authorization.** One line naming who authorized implementation, the starting HEAD `314c250d67` and the date.
2. **Current work and ownership.** "Only root stages, commits, pushes, runs Cargo for integration and edits `architecture/*.json`, `ci.yml` and the allowlist." This section also holds two tables:
   - `Integrated milestone | Commit | Evidence and limit`;
   - `Lane | Worker | Exclusive scope`.
3. **Binding constraints.** A pointer to README D1-D16 and section 5, the owner table and fragment rule of this file, and isolated `JCODE_HOME`, `JCODE_TEST_SESSION=1` and a private socket for every runtime check.
4. **Repository integration.** The branch, the PR gate, and the `--changed-from` command per change.
5. **Validation queue.** Pending acceptance commands, each with its task ID.
6. **Raw-spawn allowlist counts.** Counts per class, per owner and, for `pending` entries, per `migrate_by` milestone, from `check_raw_spawns.py --report --json`, updated at each milestone.
7. **Still open.** Each item has an owner and a milestone.

### 7.2 Other scope

- **Configuration.** None at runtime. CI configuration is `ci.yml` plus `scripts/ci_test_cohorts.json`.
- **Migration.** None for users. The `ci.yml` decision moves from its 2026-12-07 expiry to 2027-03-01 in L00-08.
- **Rollback.**
  - Each task is one revertible commit.
  - Reverting L00-08 restores the old Windows step; it looks green but is harmless.
  - Reverting L00-11 removes the FreeBSD job. Phase 01 L01-24 and phase 02 L02-17 then fail their X2 and T3 gates instead of passing silently, because their FreeBSD tests run only there.
  - Reverting L00-10 removes the capability steps. Phase 01 L01-10 and phase 02 L02-09 then fail their X2 and T3 gates instead of passing silently, because their delegated and user-scope tests run only in those steps.
  - The checker runs in report mode, so it blocks nothing until phase 11.
  - Removing the fragment means removing its include in the same change, or manifest loading fails.
- **Data scope.** Repository files and CI logs only. The cohort runner deletes its temporary `JCODE_HOME` after each entry and never touches the runner user's home. The L00-10 cgroup directory and linger setting exist only on the disposable runner VM.

## 8. Failures, races, cancellation and security

- **Zero-test runs.** The runner fails any entry below `min_passed`, which closes the F36 failure mode for every future filter. A rename that drops a test from a filter now fails CI instead of passing silently.
- **FreeBSD VM.** The job runs in a QEMU guest on a hosted runner, so a boot or `pkg` failure is a job failure, never a skip: the workflow has no `continue-on-error`, unlike the release build. A failed boot is rerun once by hand; a test failure is not. FreeBSD 14.4 reaches end of life on 2026-12-31, so the job follows the `release` input and the tested releases (15.1 and 14.5), not a pinned old one.
- **Flaky process tests.** Process cohorts use `test_threads: 1` and no retries. A retry would hide a leak, so a flaky test is fixed or removed by its owning phase, never re-run.
- **Timeouts.** Each entry has `timeout_s`. A timeout is a failure with the entry name, and the job's own `timeout-minutes` still bounds the whole run.
- **Allowlist integrity.**
  - The checker exits 2 on an entry with an empty `owner` or `reason`, a missing `class`, a `class` outside K23 plus `"pending"`, a `pending` entry without `migrate_by`, a `migrate_by` on a non-pending entry, a `migrate_by` that is not a milestone, a duplicate key, or a path that does not exist.
  - Enforce mode also fails on stale entries, so the allowlist cannot keep dead permissions.
  - A new class needs a change to README K23 and D1, because the class list is a constant in the checker that its unittest pins.
- **Checker evasion.** A spawn through a macro or a re-exported builder is not seen. Phase 11 runs, beside `--enforce`, `git grep -nE 'process::Command|CreateProcess|posix_spawn|fork\('` over production paths and reconciles any extra hit, either by allowlisting it or by migrating it.
- **Concurrent plans.** Harmonization lanes edit the same fragments and decisions. The fragment rule (section 3) avoids duplicate paths. A merge that still produces one fails loudly with exit 2, and root resolves it before merging.
- **Supply chain.** The only new action is `actions/setup-python@v5`, pinned by major tag like the existing `actions/checkout@v4`. No new secrets or permissions. The FreeBSD job reuses `vmactions/freebsd-vm@v1`, already used by `freebsd-smoke.yml:50`, with `contents: read`. L00-10 uses the runner's passwordless `sudo`, as the `build` job already does (`.github/workflows/ci.yml:290-291`).

## 9. Surface contracts and acceptance

### 9.1 Initial cohorts (L00-06)

| Name | Package and target | Filter | OS | min_passed |
| --- | --- | --- | --- | --- |
| `bash-process` | `jcode-app-core --lib` | `tool::bash::tests::` | linux, macos | 1 |
| `bg-tool` | `jcode-app-core --lib` | `tool::bg::` | linux, macos, windows | 1 |
| `background-tasks` | `jcode-base --lib` | `background::tests::` | linux, macos, windows | 1 |
| `platform-process` | `jcode-base --lib` | `platform::platform_tests::` | linux, macos, windows | 1 |
| `hooks-process` | `jcode-base --lib` | `hooks::process::tests::` | linux, macos | 1 |
| `mcp-process-isolation` | `jcode-base --lib` | `mcp::client::process_isolation_tests::` (`cfg(all(test, unix))`, `crates/jcode-base/src/mcp/client.rs:826-828`) | linux, macos | 1 |
| `inherited-children` | `jcode-base --lib` | `inherited_children::` | linux, macos | 1 |
| `windows-base` | `jcode-base --lib`, `--no-default-features`, `exact` | the three auth names, the two `platform_tests` names, `windows_edit_and_rewind_preserve_a_protected_file_dacl` | windows | 6 |
| `windows-app-core` | `jcode-app-core --lib`, `--no-default-features`, `exact` | `sibling_socket_path_roundtrip`, `cleanup_socket_pair_removes_main_and_debug_files`, `build_shell_command_uses_cmd_and_executes_command` | windows | 3 |
| `windows-tui` | `jcode-tui --lib`, `exact` | the five `issue_496` and `issue_497` names | windows | 5 |

FreeBSD (L00-11) adds `freebsd` to the OS list of each of `bash-process`, `bg-tool`, `background-tasks`, `platform-process`, `hooks-process`, `mcp-process-isolation` and `inherited-children` that passes in the VM at the baseline. Their tests are `cfg(unix)` or unconditional, not `cfg(target_os = "linux")`.

The five `jcode-transport` names are not repeated. `.github/workflows/windows-transport.yml:71` runs the whole crate on Windows whenever transport or SDK code changes.

On Windows, the jcode-base and jcode-app-core entries use `--no-default-features`, as the existing steps do (`.github/workflows/ci.yml:637-655`), so they reuse those compiles.

If a filter has no compiled tests on one OS, that OS is removed from the entry in the same change, with the `cfg` line cited in the entry's `owner` note. That line is the evidence.

### 9.2 `ci.yml` edits (L00-08)

- **Build matrix.** Replace the `stdin-forwarding` step (`.github/workflows/ci.yml:440-458`) with `python3 scripts/ci_test_cohorts.py --os <linux or macos> --target ${{ matrix.target }}`.
- **Windows job.**
  - Add `actions/setup-python@v5` with Python `3.12`.
  - Replace the targeted step (`.github/workflows/ci.yml:594-624`) with `python scripts/ci_test_cohorts.py --os windows --target x86_64-pc-windows-msvc`.
  - Fold the `background::tests::adopted_task_` invocation (`:655`) into the `background-tasks` entry.
- **Linux capability steps (L00-10).** After the cohort step, two steps gated on `runner.os == 'Linux'`: `cgroup-delegated` and `user-manager`, as L00-10 describes.
- **FreeBSD (L00-11).** A separate workflow, `.github/workflows/freebsd-process.yml`, so `ci.yml` and its size exception stay as they are. It runs the same cohort runner with `--os freebsd` in a FreeBSD VM as an unprivileged user.
- **Quality job.** Add `python3 scripts/check_raw_spawns.py --report`.
- **Release-automation job.** Add these to the test list at `.github/workflows/ci.yml:206-228`:
  - `python3 -m unittest scripts/test_ci_test_cohorts.py scripts/test_check_raw_spawns.py`;
  - `node --test "scripts/plan/*.test.mjs"`;
  - `node docs/audits/leftoversissue/validate-plan.mjs`;
  - `node docs/audits/slashcommands/harmonizationplan/validate-plan.mjs`.

  The job's checkout is shallow today (`ci.yml:198-203`, depth 1), and the plan validator resolves every citation with `git show 314c250d67:<path>` (section 4.4 item 5). That commit is missing from a depth-1 clone. The job therefore gets `actions/checkout@v4` with `fetch-depth: 0`, as `architecture.yml:31-33` already does, and its 5-minute `timeout-minutes` is raised to 10 for the full clone. It also gets `actions/setup-node@v4` with `node-version: "22"`, matching `ci.yml:765-767`, so the Node version is fixed, not the runner image's. The test command names a quoted glob because Node 22 and 24 fail on a bare directory argument (`Cannot find module`), and the quotes let Node expand the pattern itself on every shell. Phase 12's `process-compat.yml` builds B0 from a `git worktree` of the baseline (`12:104`), so it uses the same `fetch-depth: 0`.

### 9.3 Per-surface acceptance

| Surface | Acceptance | Task |
| --- | --- | --- |
| Linux | The cohort summary on `ubuntu-latest` shows `bash-process` running `cancelling_a_timeout_promoted_shell_stops_its_children` and every Linux entry at or above `min_passed`. The delegated-cgroup and user-manager probes pass. | L00-08, L00-10 |
| macOS | The same on `macos-latest`. This is the first CI execution of the bash, background and MCP process-isolation tests on macOS. | L00-08 |
| Windows | The same on `windows-latest`, including `signal_detached_process_group_terminates_descendant_tree` in `platform-process` | L00-08 |
| FreeBSD | The same in the FreeBSD 15.1 VM as user `jcodeci`: every entry that lists `freebsd` at or above `min_passed`. The first CI execution of the bash, background and MCP process-isolation tests on FreeBSD. | L00-11 |
| TUI | The `windows-tui` entry passes 5 tests | L00-08 |
| CLI, SDK, harness | No surface change. Their tests from phase 10 (`tests/cli_processes.rs`, protocol and SDK tests) join `ci_test_cohorts.json` as `kind: test` entries in phase 10's change. | handoff |

## 10. Header policy and extraction ledger

### 10.1 Extraction decisions (G2)

Every row gets a decision in L00-09 unless it already has one (marked "existing"); L00-09 also renews the existing `client_lifecycle.rs` decision (K35). Header status at the baseline is one of:
- `none`: no leading doc comment;
- `plain`: a leading comment without `Purpose:`;
- `v1`: the full version-1 header.

The decision is the end state the owning phase must reach. "Extract" means the file ends at or under the stated bound. "Seam, bounded" means the named seam moves out and the remainder keeps a bounded exception with the stated cohesion boundary.

Row sources:
- phases 03 to 10: their section 10 ledgers (VERIFIED by reading those files on 2026-12-01);
- phase 01: its section 10 ledger and section 3.4 duplicate table (VERIFIED by reading that file and `wc -l` at the baseline on 2026-12-01). Phase 01 only swaps helpers for calls in these files, so its rows are bounded with a net shrink.

| File | Lines | Header | Extraction decision | Destination modules | Owning phase |
| --- | ---: | --- | --- | --- | --- |
| `crates/jcode-base/src/platform.rs` | 522 | none | Extract, about 260 | process functions become `pub use` of `jcode-process` | 01 |
| `crates/jcode-tui/src/tui/cloud_git.rs` | 655 | plain | Bounded, net shrink: git snapshot logic; helper swap only | group guard and parent death to `jcode-process` | 01 |
| `crates/jcode-tui/src/tui/app/cloud_environment.rs` | 546 | plain | Bounded, net shrink: helper swap only | group guard to `jcode-process` | 01 |
| `crates/jcode-voice/src/command_capture.rs` | 546 | plain | Bounded, net shrink: recorder capture; helper swap only | `KillOnDrop` to `jcode-process` `terminate_blocking` | 01 |
| `src/cli/ssh_transport.rs` | 1295 | plain | Bounded, net shrink: SSH session transport; helper swap only | group guard and parent death to `jcode-process` | 01 |
| `crates/jcode-desktop-open/src/lib.rs` | 516 | plain | Bounded, net shrink to about 496, after which the gate skips it | `spawn_detached` to `jcode-process` (sites stay `user-handoff`) | 01 |
| `src/cli/cloud_env.rs` | 799 | plain | Bounded, net shrink: helper swap only | group spawn and kill to `jcode-process` | 01 |
| `src/cli/cloud_managed.rs` | 1161 | plain | Bounded, no growth: one parent-death call | none | 01 |
| `src/cli/commands/menubar.rs` | 910 | plain | Bounded, no growth: one `setsid` call | none | 01 |
| `src/cli/cloud_session_ops.rs` | 534 | plain | Bounded, no growth: one `setsid` call | none | 01 |
| `crates/jcode-app-core/src/server/reload_state.rs` | 970 | none | Bounded, net shrink: liveness helper swap | none | 01 |
| `crates/jcode-app-core/src/server/socket.rs` | 562 | none | Bounded, no growth: one call replaces `libc::setsid()` | none | 01 |
| `crates/jcode-app-core/src/tool/bridge_reload.rs` | 507 | plain | Bounded, net shrink to about 492, after which the gate skips it | none | 01 |
| `crates/jcode-sdk/src/ssh.rs` | 984 | plain | Bounded, net shrink: helper swap only | none | 01 |
| `crates/jcode-base/src/hooks/plugin_hooks.rs` | 1038 | v1 | Existing; bounded, net shrink: console flag helper swap | none | 01 (record owner `phase04-extensions`) |
| `crates/jcode-setup-hints/src/windows_setup.rs` | 1109 | none | Bounded, net shrink: console flag helper swap | none | 01 |
| `crates/jcode-setup-hints/src/cli_launch_hints.rs` | 563 | plain | Bounded, net shrink: console flag helper swap | none | 01 |
| `crates/jcode-base/src/config.rs` | 1221 | plain | Bounded: one serde aggregate, re-review on any added logic | `crates/jcode-config-types/src/process.rs` | 03 |
| `crates/jcode-base/src/config/env_overrides.rs` | 996 | none | Seam, bounded: per-section overrides | `config/process_env_overrides.rs` | 03 |
| `crates/jcode-base/src/config/default_file.rs` | 1167 | none | Bounded: one template, re-review at 1300 | none | 03 |
| `crates/jcode-config-types/src/lib.rs` | 1686 | none | Bounded: `mod` and `pub use` lines only (phase 06 adds a doc comment) | `crates/jcode-config-types/src/process.rs` | 03 |
| `crates/jcode-app-core/src/tool/bash.rs` | 1486 | none | Extract, facade at or under 260 | the nine `tool/bash*.rs` modules of phase 04 section 4.1 | 04 |
| `crates/jcode-app-core/src/tool/bash_tests.rs` | 1442 | none | Extract, each file at or under 500 | `bash_tests.rs` plus five `bash_tests/*.rs` | 04 |
| `crates/jcode-base/src/background.rs` | 1863 | plain | Extract, facade at or under 260 | the nine `background/*.rs` modules of phase 04 | 04 |
| `crates/jcode-base/src/background/tests.rs` | 1473 | none | Extract, each file at or under 500 | `background/tests/{mod,lifecycle,settle,ownership}.rs` | 04 |
| `crates/jcode-app-core/src/tool/remote_exec.rs` | 585 | plain | Bounded at 600: one worker client and server | none | 04 |
| `crates/jcode-app-core/src/agent/turn_streaming_mpsc.rs` | 2122 | none | Seam, bounded, no growth: provider stream loop | `agent/tool_handoff.rs` (from `:1836-1894`) | 04 |
| `crates/jcode-app-core/src/agent/turn_loops.rs` | 1627 | none | Bounded, at most +10 | none | 04 |
| `crates/jcode-app-core/src/agent/interrupts.rs` | 637 | none | Bounded, no growth | none | 04 |
| `crates/jcode-app-core/src/agent.rs` | 1413 | plain | Bounded, at most +4 | none | 04 |
| `crates/jcode-app-core/src/server/client_actions.rs` | 1240 | plain | Bounded, no growth (`!cmd` call) | none | 04 |
| `crates/jcode-app-core/src/server.rs` | 2192 | none | Extract, at or under 500 | `server/{session_end,swarm_gc,shutdown,startup,construction,coordination_loops,maintenance_loops,bus_monitor}.rs`, `server/headless_recovery.rs` | 05 |
| `crates/jcode-app-core/src/server/client_disconnect_cleanup.rs` | 513 | none | Extract, at or under 470 | `server/session_end.rs` | 05 |
| `crates/jcode-app-core/src/server/comm_session.rs` | 1256 | none | Seam, bounded: swarm spawn and visible-session creation | `server/comm_stop.rs` | 05 |
| `crates/jcode-app-core/src/server/client_session.rs` | 2074 | plain | Seam, bounded: clear, resume and reload handlers | `server/session_retirement.rs` | 05 |
| `crates/jcode-app-core/src/server/swarm.rs` | 2303 | none | Seam, bounded: membership, plans and descendants | `server/swarm_inline_task.rs` | 05 |
| `crates/jcode-app-core/src/server/reload.rs` | 680 | none | Seam, bounded at 620 | `server/reload_exec.rs` | 05 |
| `crates/jcode-app-core/src/server/group_transfer.rs` | 799 | plain | Bounded: one transfer protocol | none | 05 |
| `crates/jcode-app-core/src/server/debug_command_exec.rs` | 975 | plain | Bounded: flat debug command table | none | 05 |
| `crates/jcode-app-core/src/server/client_processing.rs` | 987 | none | Bounded, no growth (phase 04 patch) | none | 05 |
| `crates/jcode-app-core/src/server/state.rs` | 1144 | none | Bounded, no growth (phase 04 patch) | none | 05 |
| `crates/jcode-app-core/src/overnight.rs` | 1276 | none | Seam, bounded: manifest, prompts, review | `overnight/supervisor.rs` | 05 |
| `crates/jcode-base/src/session/crash.rs` | 737 | none | Seam, bounded at 650 | `session/crash_scan.rs` | 05 |
| `src/cli/commands.rs` | 3482 | plain | Seam, bounded: command bodies outside this plan | `commands/server_stop.rs`, `commands/run.rs` | 05 |
| `src/cli/terminal.rs` | 1027 | none | Seam, bounded: terminal mode and theme | `terminal_crash.rs` | 05 |
| `src/cli/dispatch.rs` | 1622 | plain | Bounded (phase 10 adds 1 line) | `commands/repl.rs` | 05 |
| `crates/jcode-base/src/mcp/client.rs` | 1019 | v1 | Existing; extract, at or under 470 | `mcp/handle.rs`, `mcp/stdio_child.rs`, `mcp/client_tests.rs` | 06 (record owner `phase04-extensions`) |
| `crates/jcode-base/src/mcp/pool.rs` | 769 | plain | Extract, at or under 360 | `connect.rs`, `leases.rs`, `pool_tests.rs` (phase 06 section 4) | 06 |
| `crates/jcode-base/src/mcp/manager.rs` | 1480 | plain | Extract, at or under 460 | `connections.rs`, `tool_calls.rs`, two test files | 06 |
| `crates/jcode-base/src/provider/chatgpt_web_instance.rs` | 1403 | plain | Extract, at or under 480 (phase 07 removes discovery `:90-166`) | `cdp.rs`, `process.rs`, `session_export.rs`, tests | 06 |
| `crates/jcode-base/src/hooks.rs` | 614 | v1 | Existing; extract, at or under 400 | `hooks/observer.rs`, `hooks/gate.rs`, `hooks/feedback.rs` | 06 (record owner `phase04-extensions`) |
| `crates/jcode-provider-claude-code-runtime/src/process.rs` | 561 | plain | Extract, at or under 430 | `child_handle.rs` | 06 |
| `crates/jcode-app-core/src/tool/lsp.rs` | 1027 | plain | Extract, at or under 460 | `tool/lsp/client.rs`, `tool/lsp_tests.rs` | 06 |
| `crates/jcode-app-core/src/tool/selfdev/build_queue.rs` | 1070 | none | Extract, at or under 440 | `selfdev/build_process.rs`, `selfdev/build_actions.rs`, `selfdev/test_actions.rs` | 06 |
| `crates/jcode-voice/src/dictation.rs` | 690 | none | Extract, at or under 440 | `dictation/command.rs`, `dictation/focus.rs` | 06 |
| `crates/jcode-tui/src/tui/app/dictation.rs` | 549 | none | Extract, at or under 430 | `dictation/process.rs`, `dictation_tests.rs` | 06 |
| `crates/jcode-sdk/src/launch.rs` | 1048 | plain | Extract, at or under 500 | `launch_process.rs`, `launch_home.rs`, `launch_unit_tests.rs` | 06 |
| `crates/jcode-app-core/src/tool/mod.rs` | 1771 | v1 | Existing bounded (max 1768, already exceeded); first touching change renews | none (phases 06 and 09 add `mod` lines) | 06 (record owner `phase00-crate-jcode-app-core`) |
| `crates/jcode-app-core/src/tool/browser.rs` | 1385 | none | Seam, bounded at about 1265: one Firefox-bridge provider and its CLI | `tool/browser_schema.rs` | 07 |
| `crates/jcode-base/src/browser_detect.rs` | 628 | plain | Extract, about 420 | `browser_detect/system_default.rs`, `browser_detect/executable.rs` | 07 |
| `crates/jcode-app-core/src/tool/bg.rs` | 1168 | plain | Extract, at or under 430 (phase 04 patches first under the interim bound) | `bg/input.rs`, `bg/format.rs`, `bg/select.rs`, `bg/wait.rs`, `bg/processes.rs`, `bg_tests.rs` | 10 |
| `crates/jcode-protocol/src/wire.rs` | 1120 | none | Bounded, +14: one serde-tagged enum | payloads in `jcode-background-types` | 10 |
| `crates/jcode-protocol/src/wire/events.rs` | 1207 | plain | Bounded, +22: same reason | same | 10 |
| `crates/jcode-harness-api/src/events.rs` | 689 | plain | Bounded, +20: parity test needs the enum here | none | 10 |
| `crates/jcode-app-core/src/server/client_lifecycle.rs` | 3987 | v1 | Existing bounded (max 3973, already exceeded); renewed by L00-09 at G2, before the first change (K35) | a new per-family process dispatch module, extracted by phase 05; phase 10 delivers its request-dispatch patch against that extraction | 05, integrator (K35; record owner `application-server`) |
| `crates/jcode-app-core/src/server/runtime_commands.rs` | 1160 | plain | Bounded: one `#[path]` test module | none | 10 |
| `crates/jcode-tui/src/tui/dialog.rs` | 1332 | plain | Bounded, +14 | `dialog_processes.rs` | 10 |
| `crates/jcode-tui/src/tui/app/state_ui.rs` | 2182 | plain | Bounded, +4 | none | 10 |
| `crates/jcode-tui/src/tui/app/remote/key_handling.rs` | 2071 | none | Bounded, +4 | none | 10 |
| `crates/jcode-tui/src/tui/app/remote/server_events.rs` | 3499 | none | Bounded, +3 | `app/processes_dialog.rs` | 10 |
| `crates/jcode-tui/src/tui/app.rs` | 2799 | plain | Bounded, +1 | none | 10 |
| `crates/jcode-tui/src/tui/info_widget.rs` | 2272 | plain | Bounded, +3 | `info_widget_processes.rs` | 10 |
| `crates/jcode-tui/src/tui/info_widget_swarm_background.rs` | 744 | none | Bounded, +4 | `info_widget_processes.rs` | 10 |
| `crates/jcode-tui/src/tui/session_picker.rs` | 2315 | plain | Bounded, +3 | `process_badge.rs` | 10 |
| `crates/jcode-tui/src/tui/session_picker/render.rs` | 968 | none | Bounded, +4 | `process_badge.rs` | 10 |
| `src/cli/args.rs` | 1243 | none | Bounded, +2 | `src/cli/processes.rs` | 10 |
| `crates/jcode-sdk/src/client.rs` | 1752 | plain | Bounded, +1 | `client/processes.rs` | 10 |
| `sdk/typescript/src/client.ts` | 1551 | plain | Bounded, +16 | `processes.ts` | 10 |
| `sdk/typescript/src/protocol.ts` | 616 | plain | Bounded, +12 | `processes.ts` | 10 |
| `crates/jcode-harness-api-server/src/translate.rs` | 3474 | plain | Bounded, +8 | `translate/processes.rs` | 10 |
| `crates/jcode-harness-api-server/src/lib.rs` | 967 | plain | Bounded, +1 | none | 10 |
| `crates/jcode-telemetry-core/src/lib.rs` | 2723 | none | Bounded, +2 | `process_supervision.rs` | 10 |
| `telemetry-worker/src/worker.js` | 2506 | none | Bounded, +1 | none | 10 |
| `.github/workflows/ci.yml` | 902 | v1 | Existing bounded at 1000, renewed by L00-08 | none | 00 (record owner `phase00-ci`) |
| `crates/jcode-build-support/src/prune.rs` | 631 | plain | Extract, about 440 plus a FreeBSD body of about 25 (inline tests `:441-631` move out) | `crates/jcode-build-support/src/prune_tests.rs` (new, 250 or less) | 08 |

That is 85 rows: 79 new decisions and 6 existing ones.

### 10.2 Rules for owning phases

- **Expiring decisions.** `architecture/extraction-decisions.json` holds eight decisions at the baseline. Six cover files in section 10.1 (above). The other two are `crates/jcode-app-core/src/server/client_lifecycle_tests.rs` and `crates/jcode-base/src/auth/mod.rs`, which no phase edits; the table at the end of this bullet gives their values. All eight expire on 2026-12-07 or 2026-12-08, and two already exceed `max_lines`. L00-09 renews `client_lifecycle.rs` at G2 (K35). Each of the other five must be renewed, with new `sha256`, `max_lines` and `expires` and the existing owner's reviewer, by the first leftovers change that touches the file. The gate fails that change otherwise.
- **The `prune.rs` decision (phase 08 L08-08).** The path is `crates/jcode-build-support/src/prune.rs`, 631 lines at the baseline (`git show 314c250d67:<path> | wc -l`). Phase 08 L08-08 moves its inline tests (`:441-631`, 191 lines) to `prune_tests.rs` and adds a FreeBSD body, so the file needs a decision before that change. L00-09 writes it with these values: `owner` `phase08-scratch-isolation` (no manifest record exists yet; the phase 08 change adds it, K33); `reviewer` the root integrator; `disposition` `bounded-exception`; `max_lines` 631; `sha256` of the bytes at the G2 commit; `expires` 2027-03-01; `responsibilities` "Retention of the immutable version store: keep the newest installs and every referenced or running version, delete the rest"; `caller_effect_paths` "install, self-dev publish and `/update` call `prune_old_versions`, which deletes version directories"; `state_authority` "`builds/versions/<label>` and the build manifest"; `interfaces` "`prune_old_versions` and `running_executable_ids`"; `destinations` "inline tests to `prune_tests.rs` (250 or less); the file keeps about 440 lines plus the FreeBSD body of about 25"; `checks` "existing `prune.rs` tests pass unchanged on Linux, macOS and Windows, and on FreeBSD (L08-08)"; `migration` "phase 08 L08-08 extracts in the change that first edits the file"; `rollback` "revert that change; the decision returns to the baseline bound"; `alternatives` "leave the tests inline, which leaves the file over 500 lines after the FreeBSD body is added"; `reason` "pending extraction"; `rereview_trigger` "first change by phase 08 (L08-08)". L08-08 cites this decision.
- **The two decisions outside section 10.1.** Both stay with their record owners. Both are outside every leftovers scoped gate (`scripts/architecture/scope.py:29-45` keeps only errors for paths in scope), so no leftovers change renews them unless it touches the file. A phase that comes to touch either file adds a section 10.1 row and renews the decision in that change, with these values:

  | Field | `crates/jcode-app-core/src/server/client_lifecycle_tests.rs` | `crates/jcode-base/src/auth/mod.rs` |
  | --- | --- | --- |
  | Baseline lines | 1797, already over its `max_lines` of 1796; the stored `sha256` (`04fe8d93...`) no longer matches the bytes | 1685, equal to its `max_lines` of 1685; the stored `sha256` (`7a9514fe...`) matches |
  | `owner` (record owner) | `application-server` | `phase08-provider-controls` (the harmonization plan's phase 08, not this plan's phase 08) |
  | `reviewer` | the owner's reviewer, `root coordinator kitten` | the same |
  | `disposition` | `bounded-exception` | `bounded-exception` |
  | `max_lines` | 1797 | 1685 |
  | `sha256` | `a10821ff8e98fd3afc237db90a165b51cf9d2dd6d2d3db62641d1f18cdd02654` at the baseline, refreshed at each touching change | `7a9514fe4b80b2d2ad0b59348ec8dbcc9da106cfe752c1e23553d66d5171570f` at the baseline, refreshed at each touching change |
  | `expires` | 2027-03-01 at renewal (2026-12-08 now) | 2027-03-01 at renewal (2026-12-08 now) |
  | `reason` | Pre-existing oversized test composition; no leftovers phase edits it. | Pre-existing oversized auth registry; no leftovers phase edits it. |
  | `rereview_trigger` | Any leftovers change that edits it, any new shared fixture, or 2027-03-01. | Any new provider probe, any byte change, or 2027-03-01. |
  | `responsibilities`, `caller_effect_paths`, `state_authority`, `interfaces`, `alternatives` | Keep the existing text. | Keep the existing text. |
  | `destinations` | A fixtures module (mock provider and environment guards) and a reload and recovery child module, each 500 lines or less (the existing text). | `auth/status_probes.rs` and `auth/status.rs`, each 500 lines or less (the existing text). |
  | `checks` | The `client_lifecycle` socket tests pass on these bytes. | `auth::account_control` tests (7) pass; the `windows-base` cohort runs the three auth tests. |
  | `migration` | The owner extracts in the change that first edits the file. | The owner extracts in the change that first edits the file. |
  | `rollback` | Revert the touching change; the decision returns to the baseline bound. | Revert the touching change; the decision returns to the baseline bound. |
  | Owning phase | none (phase 05 L05-18 touches it only if its `RuntimeCommand` move forces a test edit; that change then renews it) | none |
- **Files at or under 500 lines.** A touched file at or under 500 lines needs no decision, only a record and a header. Phases list these in their own section 10.
- **New-file budgets.** No file this plan creates exceeds 500 lines, test files included (README K34, section 3 decision 7). Phase 04's `background/tests/*` files are split to 500 lines or less, as K34 rules and the table above records.
- **Rows that leave the table.** A phase that drops a planned change to a row's file removes the row's decision in the same change. Otherwise the decision's `sha256` goes stale and fails the next unrelated change to the file.

## 11. Handoffs and completion gates

Handoffs:
- **To phase 01 (X1).** In the change that creates `crates/jcode-process`:
  - add records under `phase01-process-primitives` and render headers;
  - append `jcode-process` cohort entries (`kind: lib` on all four OSes, FreeBSD included), and in L01-10 the entries with `step: cgroup-delegated` and `step: user-manager` that the L00-10 steps run;
  - prove the residual cohort rule with `python3 -m scripts.architecture.check --only crates/jcode-process/src/lib.rs` showing no `unknown ownership` error.
- **To phases 01 to 10.**
  - Apply the owner table, the fragment rule and the header rule of section 3.
  - Execute their section 10.1 rows.
  - Remove their `pending` allowlist entries as sites migrate.
  - Add their suites to `scripts/ci_test_cohorts.json`. Phase 04 L04-23 replaces `bash-process` and adds `tool::bash::windows_tests::`, `background::tests::ownership::` and `background::tests::reload_handoff::`. Phase 07 L07-07 adds the live Chromium entry with `JCODE_REQUIRE_CHROMIUM=1`. The suites from phase 03 L03-09, phase 09 L09-04 and phase 10 L10-06 and L10-11 go in as well.
- **To phase 06.** Allowlist classes are as in section 4.2. L06-15 sets the class and reason of every entry it owns.
- **To phase 11 (F1).**
  - Switch the quality step to `--enforce`.
  - Run the `git grep` cross-check of section 8.
  - Prove that zero `pending` entries remain.
- **To the README owner.**
  - Phase 11 L11-16 verifies that the `milestone-graph.json` outputs for G0, G1 and G2 equal the Produces lines above.
  - Note that section 3.2's header promise is met per change, not up front: records cannot precede their files (`scripts/architecture/manifest.py:58`, `:97`).

Completion gates:
- **G0.**
  - L00-01 to L00-05 and L00-12 are merged.
  - `node --test "scripts/plan/*.test.mjs"` and both validators exit 0.
  - `python3 -m scripts.architecture.check --changed-from <G0 base>` exits 0.
- **G1.**
  - L00-06 to L00-08, L00-10 and L00-11 are merged.
  - A CI run on the merge commit shows the cohort summary with zero failures on `ubuntu-latest`, `macos-latest` and `windows-latest` and in the `FreeBSD process suites` job, and both Linux capability probes passing.
  - `check_raw_spawns.py --report` runs in the quality job.
  - `check --changed-from <G1 base>` exits 0.
- **G2.**
  - L00-09 is merged.
  - Its acceptance grep prints nothing for all 85 paths, and the `client_lifecycle.rs` decision carries the G2 `sha256`.
  - `check --changed-from <G2 base>` exits 0.
