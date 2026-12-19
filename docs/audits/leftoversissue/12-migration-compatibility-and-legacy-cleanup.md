# Phase 12: Migration, compatibility and legacy cleanup

Execution mode: serial (the second serial phase; it starts when phase 11 has frozen the contracts).
Depends on: F1 ([milestone-graph.json](milestone-graph.json): M1 and M2 depend on F1, M3 on M1 and M2, M4 on P2).
Produces:
- M1: cross-version compatibility proven with real pre-plan binaries: old-to-new exec reload, self-dev reload, fresh start, packaged upgrade, downgrade and re-upgrade, mixed client and daemon versions, ledger schema v1 forward and backward rules, and config files with and without `[processes]`. Artifacts: the pinned baseline set `tests/compat/baselines.json`, the fetch and build script, the `process-compat.yml` workflow and the `compat` test target. The same tests run on FreeBSD 15.1 in a VM job (L12-18, D15).
- M2: legacy orphans (D13, K24, F33) discovered and handled on a real upgraded install that reproduces the incident, under an exact evidence rule, with the legacy notice (sent only when a pass creates a new record), the three `processes.legacy_orphans` policies, `jcode processes reap --legacy`, the `/processes` legacy group and the phase 08 scratch hand-over.
- M3: the kill switch (D14) and rollback by downgrade proven, the migration docs, the changelog entry rule, and the kill-switch removal task (L12-17) specified with its entry condition.
- M4: kill-switch removal (L12-17, README K48 and K50), after P2: the `processes.supervision` branches and the `would_terminate` and `would_refuse` audit kinds removed, a config or env value `false` accepted, ignored and logged once, and the removal proven by `tests/compat/kill_switch_removed.rs` and the rollback drill from N to N+1 and back.

Contracts: [README](README.md) decisions D1 to D16 and rulings K01 to K51 of section 9, [FINDINGS](FINDINGS.md) (this phase owns F33), the [milestone graph](milestone-graph.json). Phases [03](03-ownership-ledger-and-supervisor.md), [04](04-shell-execution-ownership.md), [05](05-session-and-server-lifecycle.md), [06](06-service-and-provider-processes.md), [08](08-scratch-isolation-and-retention.md) and [10](10-user-client-and-api-surfaces.md) are cited by section and task; phases [11](11-contract-convergence-and-integration.md), [13](13-production-qualification.md) and 14 by milestone (F1, Q1, P1, P2). Planning baseline: `314c250d67`. Every `path:line` below was re-read at that commit on 2026-12-01. VERIFIED means the writer read it in the file or ran the experiment; INFERRED means reasoning or a fact about a file that an earlier phase creates.

## 1. Goal, findings covered and limits

Goal: an existing install moves to the supervised release and back without losing a process, a record or a setting, and the processes that older versions already leaked are found, shown once and stopped only when they are positively identified as jcode-started.

| Finding | Contract that closes it | Milestone |
| --- | --- | --- |
| F33 Existing installs already hold leaked processes: reload wrappers since 2026-11-23, dev servers and Chrome profiles in the shared scratch | Phase 03 L03-11 implements discovery of all five sources (phase 03 section 5.4). This phase proves it on a home leaked into by the real baseline binary, under the evidence rule of section 7.4, with every policy, the CLI, the TUI group and the scratch hand-over (L12-09 to L12-12). It adds no source. | M2 |

Contributions to findings owned elsewhere: the cross-version half of F05 and F43 (a pre-plan exec reload into the new binary, L12-03), and the downgrade half of F37 (records written by the new binary are never signalled without an identity match after a round trip through the old binary, L12-05).

Limits, each with the strongest mechanism and how the residual is measured:
- **macOS environment visibility.** `KERN_PROCARGS2` returns the environment of a same-user process unless the binary is a platform binary. Local experiment on macOS 26.6.2 (2026-12-01): `/bin/bash` and `/bin/sleep` return argv only; `/usr/bin/python3` and a `vp` child of a live legacy wrapper returned their full environment, including `JCODE_SESSION_ID`, `JCODE_SCRATCH_DIR` and `JCODE_RELOAD_DETACH_COMMAND` (VERIFIED). Platform binaries are therefore attributed by argv (the wrapper) or by session and parent linkage (section 7.4 rule S4), never by environment. Phase 13 measures how many incident-fixture processes are classified only as weak.
- **Weak evidence is never acted on in bulk.** A process whose only link to jcode is a path under the legacy scratch root is listed but never stopped by the `reap` policy or by `reap --legacy` (section 7.4). A user stops it only by naming its record.
- **A downgrade restores pre-plan behavior.** While an older binary runs, nothing is supervised, and the older scratch pruner treats `s/` as one entry (section 7.2). Records survive and are settled on the next upgrade.
- **FreeBSD (D15) behaves like Linux for legacy processes, with two limits.** The wrapper, status files and scratch are the `cfg(unix)` code (`crates/jcode-app-core/src/tool/bash.rs:748` `build_detached_shell_wrapper`, `:657-660` `setsid`, VERIFIED), so FreeBSD installs leak the same wrappers. There is no `/proc` environment: S3 reads `KERN_PROC_ENV`, which fails for other users, setuid-tainted and trace-disabled processes (F-5), and then S1, S2, S4 and S5 decide. FreeBSD adds no wire, ledger or config format, so the F1 fixtures are the FreeBSD fixtures. Phase 13 measures the share of incident processes attributed by S3 on FreeBSD like on macOS.
- **Windows has no legacy wrappers and no tool scratch.** The reload-persistable path and `tool_scratch_dir` are Unix-only (`crates/jcode-app-core/src/tool/bash.rs:618-619`, `:748`, VERIFIED). On Windows, legacy discovery covers status files and the chatgpt-web profile holders.

## 2. Evidence and entry conditions

### 2.1 How jcode upgrades and reloads today

| Claim | Evidence | Status |
| --- | --- | --- |
| A server reload execs the new binary in place, so the daemon PID and its start time do not change. Steps: reload state `Starting`, recovery intents, graceful session shutdown, `abort_live_tasks_for_reload`, then `<binary> serve --socket <sock>` with `JCODE_RELOAD_AUTH_STATUS`, then `replace_process`; an exec failure writes `Failed` and exits 42 | `crates/jcode-app-core/src/server/reload.rs:114`, `:153`, `:174`, `:186`, `:217-218`, `:255-272`, `:273-299`; `crates/jcode-base/src/platform.rs:499-517` (Unix `exec`, Windows spawn then exit) | VERIFIED |
| The reload target is the newest candidate across flavors with an mtime downgrade guard. A managed cloud pin may downgrade on purpose, and a missing current binary or an unreadable mtime lets an older candidate through. A reinstalled older release has a newer mtime, so a reload after reinstalling an old version is a real downgrade path | `crates/jcode-app-core/src/server/reload_exec_target.rs:37-111` | VERIFIED |
| A packaged upgrade (`Request::UpgradeRuntime`) validates the candidate, probes `--no-update version --json` for `update_semver`, proceeds only when strictly newer and only when idle, then execs `--no-update serve --socket` without the reload path; an exec failure keeps the old runtime | `crates/jcode-app-core/src/server/runtime_upgrade.rs:1`, `:100-139`, `:166-173`, `:237`, `:288` | VERIFIED |
| `jcode update` downloads from `GITHUB_REPO = "1jehuang/jcode"`, installs into `builds/versions/<v>/`, moves the `stable`, `current` and launcher links, prunes old versions, then runs `jcode --no-update server reload --force --json` | `crates/jcode-app-core/src/update.rs:31`, `:1105-1128`; `src/cli/hot_exec.rs:421`, `:513-524` | VERIFIED |
| The self-dev reload publishes the build, points `shared-server` at it and sends the reload signal, which takes the same exec path | `crates/jcode-app-core/src/tool/selfdev/reload.rs:337`, `:373`, `:402` (from the saved research, not re-read) | INFERRED |
| `update_semver` is the `Cargo.toml` base version unless `JCODE_BUILD_SEMVER` overrides it, so a test can build a candidate that `runtime_upgrade` accepts as newer | `crates/jcode-build-meta/build.rs:28-33`, `:226-230` | VERIFIED |
| The release builds `jcode-freebsd-x86_64.tar.gz` in a FreeBSD 15.1 VM as best effort (`continue-on-error: true`, 180 minutes, never awaited; `finalize` passes `--allow-missing freebsd-x86_64`), so a release may lack the asset. | `.github/workflows/release.yml:775-786`, `:850-864`, `:986-989` | VERIFIED |
| Release assets include `jcode-macos-aarch64`, `jcode-linux-x86_64` and `jcode-windows-x86_64` (the matrix also builds macos-x86_64, linux-aarch64 and windows-aarch64), published on `v*` tags except `v*-preview.*` | `.github/workflows/release.yml:42-44`, `:244`, `:362`, `:503` | VERIFIED |
| This checkout is a fork (`origin` SiavZ/jcode, `upstream` 1jehuang/jcode); `git describe` gives `v1.1.2-1778-g314c250d6`, and tag `v1.2.4` is not an ancestor of HEAD | `git remote -v`, `git describe --tags`, `git merge-base --is-ancestor` | VERIFIED |

### 2.2 What the pre-plan binary leaves behind

| Claim | Evidence | Status |
| --- | --- | --- |
| The reload wrapper is `bash -lc` with a fixed script and the user command in `JCODE_RELOAD_DETACH_COMMAND`, plus `TMPDIR` and `JCODE_SCRATCH_DIR`; it is spawned with `setsid` | `crates/jcode-app-core/src/tool/bash.rs:749-760` (script on `:753`), `:664-672`, `:1148-1149`, `:1160`; `crates/jcode-base/src/platform.rs:409` | VERIFIED |
| A normal foreground exit deletes the output and status files and never signals the group | `bash.rs:1166-1179` | VERIFIED |
| Timeout and reload promotion write a detached status file (`detached: true`, `pid: Some`, `owner_pid: None`) with `started_at` captured just before the spawn | `bash.rs:1140`, `:1184-1200`, `:1243-1262`; `crates/jcode-base/src/background.rs:467-500` | VERIFIED |
| Status files live in `temp_dir()/jcode-bg-tasks`; the detached finalizer settles a task by PID liveness and the exit trailer; non-detached orphans of a replaced image are failed | `crates/jcode-base/src/background/model.rs:23`, `:108`; `background.rs:277-339`, `:361-376` | VERIFIED |
| The detached cancel signals the stored PID's group with no identity check | `background.rs:1560-1576`, `:1597-1616` | VERIFIED |
| The detached shell wrapper builder is `cfg(unix)`, so FreeBSD compiles and uses it. FreeBSD has no legacy wrappers to inspect at the baseline (no FreeBSD machine was audited); L12-19 builds them with B0 in the VM. | `crates/jcode-app-core/src/tool/bash.rs:748-760`, `:657-660` | VERIFIED (code), INFERRED (leaked state) |
| Live legacy wrappers exist on the audit Mac now: 5 with PPID 1, aged 1 to 8 days. Their argv is the exact script; `/bin/bash` hides its environment, its non-platform child exposes it | read-only `ps -ax -o pid,ppid,etime,command` and a `KERN_PROCARGS2` probe that printed env key names only, 2026-12-01 | VERIFIED |
| `getsid(pid)` of another same-user process returns its session id on macOS | local probe with `os.getsid`, 2026-12-01 | VERIFIED |
| Terminal launches set `JCODE_FRESH_SPAWN=1` | `crates/jcode-terminal-launch/src/lib.rs:583` | VERIFIED |
| Browser bridge daemon: argv `<jcode_dir>/browser/browser session start <name> [--bind-window]`; pid file `browser-session-<name>.pid` in `$XDG_RUNTIME_DIR` or `/tmp` | `crates/jcode-base/src/browser_session.rs:13-26`, `:228-232`, `:301-309`; `crates/jcode-base/src/browser.rs:69-82` | VERIFIED |
| chatgpt-web Chrome: `--user-data-dir=<jcode_dir>/chatgpt-web/profile --remote-debugging-pipe ...`, lock `profile.lock` (`flock`), waiter file `profile.wanted` | `crates/jcode-base/src/provider/chatgpt_web_instance.rs:62-67`, `:204-228`, `:375`, `:401-407` | VERIFIED |
| The baseline scratch pruner removes top-level entries with nothing modified within 7 days, checks busy cwd through `/proc` only and has no `KEEP` rule | `crates/jcode-base/src/scratch_maintenance.rs:17-18`, `:102-123`, `:136-138` | VERIFIED |

### 2.3 Wire and config compatibility today

| Claim | Evidence | Status |
| --- | --- | --- |
| `Request` and `ServerEvent` are `#[serde(tag = "type")]` with no catch-all; `NotificationType` is tagged on `kind` with no catch-all | `crates/jcode-protocol/src/wire.rs:52-56`, `wire/events.rs:139-144`, `notifications.rs:3-6` | VERIFIED |
| An old daemon answers an unknown request with `ServerEvent::Error { id: 0, "Invalid request: ..." }`, so a client waiting on its own id never gets an answer | `crates/jcode-app-core/src/server/client_lifecycle.rs:891-899` | VERIFIED |
| The TUI skips an unparseable line and disconnects only after 32 in one read; the counter resets per read | `crates/jcode-tui/src/tui/backend_protocol_io.rs:63-99`, `:130`; `crates/jcode-tui/src/tui/backend.rs:206` | VERIFIED |
| `jcode run`, ACP and restart use `Client::read_event`, which fails on any unknown event | `crates/jcode-app-core/src/server/client_api.rs:114-121`; callers `src/cli/commands.rs:1424`, `:2434`, `src/cli/acp/prompt_execution.rs:110` | VERIFIED |
| Features are negotiated through `Pong.capabilities`, built at one site for real connections (the stream keepalive Pong in `agent/streaming.rs:23` sends an empty list); phase 10 adds `owned_processes` | `wire/events.rs:622-634`; `server/session_connections.rs:35-45`; phase 10 section 5 (Pong row) | VERIFIED |
| `Config` is `#[serde(default)]` with no `deny_unknown_fields`, so an old binary ignores `[processes]` | `crates/jcode-base/src/config.rs:687-689` | VERIFIED |
| `Config::save` replaces the whole file from the struct, so an old binary drops `[processes]` when it saves; `ConfigUpdate::save` edits a `toml_edit` document and keeps unknown tables. The `/colors` command takes the whole-file path | `crates/jcode-base/src/config/config_file.rs:95-100`; `config/config_transaction.rs:131-143`, `:157-165`; `crates/jcode-tui/src/tui/app/commands_colors.rs:249-257` | VERIFIED |
| Nothing in the baseline reads `$JCODE_HOME/processes` | `rg 'join\("processes"\)' crates src` is empty | VERIFIED |

### 2.4 Test drivers available to real old binaries

| Claim | Evidence | Status |
| --- | --- | --- |
| The debug socket's `tool:<name> <json>` runs tools in `ToolExecutionMode::Direct`, so it never takes the reload-persistable wrapper path; producing real wrappers needs an agent turn | `crates/jcode-app-core/src/server/debug_command_exec.rs:233`; `crates/jcode-app-core/src/agent/turn_execution.rs:1404`; `bash.rs:1124-1130` | VERIFIED |
| The OpenRouter provider takes `JCODE_OPENROUTER_API_BASE`, and the normalizer accepts private `http` hosts, so a scripted OpenAI-compatible server on loopback can drive agent turns in any version | `crates/jcode-base/src/provider/openrouter.rs:139-152`; `crates/jcode-provider-metadata/src/lib.rs:262`, `:425-431` | VERIFIED for private hosts, INFERRED for `127.0.0.1` (L12-02 checks it) |
| Phase 11 provides the real-daemon harness `tests/e2e/process_integration/harness.rs` | phase 11 section 4.2 | INFERRED |

Entry conditions: F1 is done (frozen `ProcessRecord` v1 fixtures and handoff JSON, the `owned_processes` capability and process frames, the `[processes]` keys and env overrides, the supervisor API with `SupervisorHost`, the raw-spawn checker enforcing). The change requests of section 11.2 were accepted by README K48.

## 3. Compatibility matrix

| Transition | Binary pair | What must hold | Task |
| --- | --- | --- | --- |
| Exec reload, old to new (`jcode server reload`, `jcode update`) | B0 or B1 daemon, new candidate | Same PID; no `JCODE_PROCESS_HANDOFF`, so `consume_handoff` is not called and `reconcile_startup` finds an empty ledger; a command promoted at the reload completes and its completion is delivered by the detached finalizer; leaked processes become `Legacy` records with one notice; nothing is signalled | L12-03 |
| Self-dev reload, old to new | B0 daemon, new build published into `builds/versions/<hash>` with `current` and `shared-server` pointing at it | As above, through `send_reload_signal(prefer_selfdev)` | L12-03 |
| Fresh start after stop | B0 stopped with `jcode server stop`, new started | As above; no reload state | L12-03 |
| Packaged upgrade (`UpgradeRuntime`) | B1 idle daemon, candidate built with `JCODE_BUILD_SEMVER` above B1's `update_semver` | Exec happens only when idle; afterwards as above | L12-04 |
| Downgrade by exec | new daemon, then one of two paths (README K50): path R (reinstall) installs B0 again with fresh files, so its mtime is newer, then `server reload --force`; path P (promote) runs `server promote <B0 version>` on an installed B0 whose binary file is not older than the running one (the drill touches it), then `server reload --force`. `reload_exec_target` refuses a strictly older candidate (`crates/jcode-app-core/src/server/reload_exec_target.rs:37-111`, `util.rs:179-212`), so `promote` of an untouched older install keeps the current build; that refusal is itself checked (L12-14) | `prepare_handoff` switches every `ChildControl` to `Detach` (Unix groups survive the exec; Windows jobs lose `KILL_ON_JOB_CLOSE` and stay named); B0 ignores `processes/`; ledger bytes do not change while B0 runs; status files written by the new binary parse in B0 and complete through the exit trailer | L12-05 |
| Downgrade by stop and start | new daemon stopped (D6: `Session` and `Server` processes terminated, `Retained` kept), B0 started | `Retained` processes survive B0's whole run | L12-05 |
| Re-upgrade after downgrade | B0 back to new | K17 settles every record: handoff marks of the dead token fall to rows 3 to 6; a tombstoned session resumed under B0 and again under the new binary has its tombstone removed by `register` because `live_here` is true (K46); processes B0 leaked during the downgrade become `Legacy` | L12-05 |
| Old client, new daemon | B0 `jcode run`, B0 SDK socket client | No new `ServerEvent` variant reaches a connection that did not request it; process activity reaches old clients only as `Notification` with `NotificationType::Message { scope: "process_activity" }`; B0 `jcode run` finishes a turn that adopts a residual and receives the notice | L12-06 |
| New client, old daemon | new `jcode processes`, new TUI `/processes`, new bridge | No `owned_processes` capability, so no process request is sent: the CLI answers within 2 s with "This daemon predates process supervision; restart it with `jcode server reload`" and lists the offline ledger; the TUI shows the same line; the harness bridge does not advertise the capability | L12-06 |
| FreeBSD runs (D15) | B0 built in the VM, B1 the newest release with `jcode-freebsd-x86_64.tar.gz` or B0 when none, candidate built in the VM | Every row above that runs on Linux holds unchanged on FreeBSD 15.1 with the same assertions; no row has a FreeBSD-only expectation, because wire, ledger and config formats are OS-independent | L12-18 (M1), L12-19 (M2), L12-20 (M3) |
| Ledger forward and backward | new binary, F1 v1 fixtures and synthetic newer records | Phase 03 section 4.3 rules hold on real files: `schema: 2`, an unknown owner kind or an unknown state is foreign, listed as `unknown` and never signalled, rewritten or deleted; a v1 record missing every optional field reads with defaults; a record written by the new binary is byte-identical after a B0 run | L12-07 |
| Config | B0 and new | A file without `[processes]` gives the README 3.4 defaults; a file with it is ignored by B0; B0's `/colors` save drops it (documented, section 7.2); the new binary's whole-file save keeps unknown tables (CR-8) | L12-08 |

Baselines (L12-01):
- **B0**: a build of `314c250d67`, the binary that leaked on the audit Mac. CI builds it from a `git worktree` of that commit with `cargo build --release --locked` and caches it with `actions/cache` under the key `compat-b0-314c250d6759-<target>-<rustc version>`. The cached directory holds only the binary and its `version --json` output.
- **B1**: the newest release of the upstream update channel at the baseline (`GITHUB_REPO = "1jehuang/jcode"`, `crates/jcode-app-core/src/update.rs:31`; D16 changes the default for new builds, not for this baseline) that carries an asset for every OS under test when M1 starts (on 2026-12-01 `v1.2.4` and `v1.2.3` carry only Linux assets plus `SHA256SUMS`; `v1.2.0` is the newest with macOS, Linux and Windows `.tar.gz` assets, VERIFIED with `gh release view`), downloaded with `gh release download <tag> -R 1jehuang/jcode -p '<asset>.tar.gz'`. It is pinned in `tests/compat/baselines.json` by tag, asset name and SHA-256 per OS. This is what packaged users run. Changing the tag or digest is a reviewed change to that file.

Both baselines are verified before use: SHA-256 for B1, and for both the `git_hash` and `update_semver` reported by `--no-update version --json`. A mismatch fails the job; it never falls back to another binary.

## 4. Proposed modules and owners

Owner of every new file: `phase12-migration-compat` in `architecture/process-supervision-ownership.json` (K33).

```
tests/compat/
├── baselines.json                    data  pinned B0 commit, B1 tag, assets, SHA-256 per OS
├── main.rs                           ≤ 40  module list; target gated by feature `compat-tests`
├── support/mod.rs                    ≤ 60
├── support/baseline.rs               ≤ 250 locate B0/B1 from JCODE_COMPAT_B0/B1, verify version, lay out a JCODE_HOME builds tree
├── support/fake_openai.rs            ≤ 350 scripted OpenAI-compatible SSE server: queued text and tool-call turns
├── support/incident_home.rs          ≤ 450 builds the leaked home with B0 (section 9.2), decoys
├── upgrade.rs                        ≤ 500 L12-03, L12-04
├── downgrade.rs                      ≤ 500 L12-05
├── wire.rs                           ≤ 400 L12-06
├── config.rs                         ≤ 300 L12-08
├── legacy_scratch.rs                 ≤ 300 L12-10
├── legacy_discovery.rs               ≤ 500 L12-11
├── legacy_surfaces.rs                ≤ 400 L12-12
└── kill_switch.rs                    ≤ 450 L12-13
crates/jcode-process/tests/compat_schema.rs        ≤ 300 L12-07
crates/jcode-process/tests/fixtures/ledger/compat/ data  forward and backward fixtures
crates/jcode-base/src/process_supervision/legacy_roots.rs        ≤ 120 L12-09
crates/jcode-base/src/process_supervision/legacy_roots_tests.rs  ≤ 150
scripts/compat/fetch_baselines.py             ≤ 300 L12-01
scripts/compat/test_fetch_baselines.py        ≤ 250
scripts/compat/rollback_drill.sh              ≤ 150 L12-14
scripts/compat/check_changelog_entry.py       ≤ 120 L12-15
scripts/compat/test_check_changelog_entry.py  ≤ 150
.github/workflows/process-compat.yml          ≤ 250 L12-01
Cargo.toml (root package)             +6    feature `compat-tests`, `[[test]] name = "compat"` with `required-features` (patch to the phase 01 integrator)
docs/PROCESS_SUPERVISION.md           section "Upgrading, downgrading and rolling back" (patch to phase 10)
docs/PROCESS_INCIDENT_RUNBOOK.md      section "Roll back a release" (patch to phase 10)
```

The `compat` target reuses phase 11's `tests/e2e/process_integration/harness.rs` through `#[path]` and passes a `binary` path in `Options`, so it adds no second daemon harness. It is declared with `required-features = ["compat-tests"]`, so a plain `cargo test` neither builds nor runs it; the compat workflow runs `cargo test --locked --features compat-tests --test compat`.

| Interface | Contract |
| --- | --- |
| `fetch_baselines.py --os <macos\|linux\|windows\|freebsd> --out <dir>` | Prints JSON `{ "b0": path, "b1": path }`. Exit 1 on a digest, hash or semver mismatch, naming the expected and actual values. |
| `FakeOpenAi::start()`, `.base_url()`, `.queue_tool_call(name, json)`, `.queue_text(text)`, `.requests()` | One scripted turn per queued item, in order; an unexpected request gets HTTP 500 and is recorded for the assertion message. |
| `IncidentHome::build(b0: &Path, opts) -> IncidentHome` | Leaves the processes and files of section 9.2 alive and returns their identities and the decoys. |
| `jcode_base::process_supervision::legacy_roots() -> LegacyRoots` | A free function in `legacy_roots.rs` (the one name and the one location, README K48). `LegacyRoots` is defined in phase 03's `supervisor/legacy.rs`: `{ jcode_dir, legacy_scratch_root, scratch_exclude: ["s", ".trash"], task_dir, bridge_runtime_dir, chatgpt_profile }`, computed from phase 08's `scratch_root()`, `model.rs:23`, `browser_session.rs:13-17` and `chatgpt_web_instance.rs:62-67`. Phase 03's `current_policy()` calls it and stores the result in `SupervisorPolicy.legacy_roots`; the legacy pass reads it through `host.policy()` (CR-5). `SupervisorHost` gains no method. |

## 5. Tasks and sequencing

| Task | Milestone | Files (budget) | Work | Acceptance |
| --- | --- | --- | --- | --- |
| L12-01 | M1 | `baselines.json`, `fetch_baselines.py` (300), `test_fetch_baselines.py` (250), `process-compat.yml` (250) | Pin B0 and B1 (section 3). The workflow runs on `ubuntu-latest`, `macos-latest` and `windows-latest`, on pushes to master that touch `crates/jcode-process/**`, `crates/jcode-base/src/background*`, `crates/jcode-app-core/src/server/reload*`, `runtime_upgrade.rs`, `tool/bash*` or `tests/compat/**`, and on `workflow_dispatch`. `fetch_baselines.py --os <os> --out <dir>` prints `{ "b0": path, "b1": path }` on success (phase 13 L13-24 reads key `b0`). Steps: restore the cache, fetch or build the baselines, build the candidate with `JCODE_BUILD_SEMVER=99.0.0`, run the `compat` target with `JCODE_COMPAT_B0`, `JCODE_COMPAT_B1`, an isolated `JCODE_HOME`, `JCODE_TEST_SESSION=1` and private sockets. | `python3 -m unittest scripts/compat/test_fetch_baselines.py` passes, including a wrong digest and a wrong `git_hash` that both exit 1. A first workflow run builds B0; the second logs `Cache restored from key: compat-b0-314c250d6759-` and does not compile B0. |
| L12-02 | M1 | `support/mod.rs` (60), `support/baseline.rs` (250), `support/fake_openai.rs` (350), `main.rs` (40), root `Cargo.toml` (+6) | Fake provider and baseline launcher; the `Options.binary` patch to the phase 11 harness. | `cargo test --features compat-tests --test compat support::` passes on three OSes: B0 and the candidate each serve a turn from `FakeOpenAi` at `http://127.0.0.1:<port>/v1` that calls `bash` with `echo ok`, and the transcript holds `ok`. `cargo test --workspace` without the feature does not build the target. |
| L12-03 | M1 | `upgrade.rs` (500, shared with L12-04) | The three old-to-new paths of section 3 from one Unix fixture: session A runs a foreground `sleep 120` turn when the reload starts (B0 promotes it), session B has a leaked `sleep 600 &` with PPID 1, and a third task is timeout-promoted. | Per path: the daemon PID is unchanged for exec paths; the upgrade creates no record except `Legacy` ones; A's task completes and A receives its completion; the leaked `sleep` and the wrappers are `Legacy` records; exactly one `LegacyDiscovered`; every fixture process is alive 60 s later under the default `notify`; the first spawn of a resumed pre-plan session is not refused (K46). The self-dev path asserts that `shared-server` resolves to the candidate. |
| L12-04 | M1 | `upgrade.rs` | Packaged path: a B1 idle daemon on each OS gets `UpgradeRuntime { candidate }` from the new SDK client. Then the busy case: a turn in progress. | Idle: the exec happens, `version --json` over the socket reports `99.0.0`, and the L12-03 assertions hold. Busy: no exec happens until the turn ends. A candidate whose `update_semver` equals B1's is answered `unchanged` (`runtime_upgrade.rs:237`). |
| L12-05 | M1 | `downgrade.rs` (500) | A new daemon holds a session-owned `sleep`, a residual, a `Retained` `sleep` and a `Server` fake service. Downgrade by exec and by stop and start; B0 runs a turn that leaks a new `sleep 600 &`; session C is ended under the new binary (tombstone), resumed under B0, and resumed again after the re-upgrade. Windows variant: jobs and the handoff file. | While B0 runs: the SHA-256 of every file in `processes/` is unchanged, and the new status files are listed by B0 and finalize with the right exit code. After the re-upgrade: the `Retained` record is re-adopted (row 3); the session record is `OrphanPending` and is claimed when its session resumes; the `Server` record is terminated (row 6); C's tombstone is deleted by its first `register` and its process is owned (K46); the `sleep` B0 leaked is a `Legacy` record (CR-1); the Windows handoff file is gone after `HANDOFF_WINDOW`; no fixture process was signalled while B0 ran. With CR-13, a second new-version daemon on the same `JCODE_HOME` never claims a handed-off record while the exec'd B0 still has the record's `daemon_instance` identity. |
| L12-06 | M1 | `wire.rs` (400) | Both directions of section 3, plus the harness bridge of the new binary in front of B0. | B0 `jcode run` against the new daemon exits 0 on a turn that adopts a residual while a `LegacyDiscovered` and a `Reaped` notice are fanned out; a byte capture of that connection holds no `"type"` value missing from B0's `ServerEvent` (the list is read from `crates/jcode-protocol/src/wire/events.rs` at `314c250d67` by the test's build script). New `jcode processes list` against B0 returns within 2 s with the message of section 3 and exit code 0, and lists offline records. `HelloOk.capabilities` from a new bridge in front of B0 lacks `owned_processes`. |
| L12-07 | M1 | `compat_schema.rs` (300), `fixtures/ledger/compat/` | Fixtures: F1 golden v1 records; the same with every `#[serde(default)]` field removed; `schema: 2`; an unknown `owner.kind`; an unknown `state`; an unknown `role` and `ReapReason` (K10). | `cargo test -p jcode-process --test compat_schema` passes: defaults fill in; foreign records list as `unknown` and are byte-identical after `reconcile_startup`, `sweep_expired` and `terminate_owner`; an unknown role parses as `ProcessRole::Unknown`, never `Other`. |
| L12-08 | M1 | `config.rs` (300); patch to phase 03 for `config_transaction.rs` (CR-8) | Config files: none, empty, `[processes]` with every key, `[processes]` with unknown keys and bad values. B0 runs with each; B0's `/colors` save; the new whole-file save. | New binary: defaults equal README 3.4; a bad value falls back with one warning (phase 03 L03-18). B0 starts with every file. After B0's `/colors` save `[processes]` is gone, and the next new start uses the defaults. After the new binary's `Config::save`, a top-level table it does not know is still present, byte-identical. |
| L12-09 | M2 | `legacy_roots.rs` (120), `legacy_roots_tests.rs` (150); one call in phase 03's `crates/jcode-base/src/process_supervision/policy.rs` `current_policy()` (patch) | `jcode_base::process_supervision::legacy_roots()` of section 4 and its hand-over to the legacy pass through `SupervisorPolicy.legacy_roots` (CR-5). | Tests: default home, custom `JCODE_HOME`, a custom `JCODE_SCRATCH_DIR` root (only entries outside `s/` and `.trash` are legacy), unset `XDG_RUNTIME_DIR` gives `/tmp`; Windows returns no scratch root. |
| L12-10 | M2 | `support/incident_home.rs` (450), `legacy_scratch.rs` (300) | The incident fixture of section 9.2, and the phase 08 hand-over: legacy scratch entries held by `Legacy` records are kept by keep rule 3; after `reap --legacy` they become prunable once `scratch_retention` has passed; `KEEP` entries stay; `scratch_users(entry)` and the legacy pass agree. | `legacy_scratch.rs` passes on macOS and Linux: every process that `scratch_users` returns for a legacy entry is in a `Legacy` record or classified weak; a prune with `scratch_retention = "0s"` removes nothing held by a `Legacy` record; after the reap and an aged mtime the entry is removed; children started with `scratch_per_session = false` are recorded and never become `Legacy`. |
| L12-11 | M2 | `legacy_discovery.rs` (500) | Run the L12-03 upgrade against `IncidentHome` with each policy on each OS, and check the evidence rule of section 7.4 on every fixture process and decoy. | `notify`: one `Legacy` record per group, strong and weak marked, one `LegacyDiscovered`, nothing signalled. `reap`: every strong group, including the Chrome tree and its crashpad handler (K25), is gone within `termination_grace_ms` + 2 s with `LegacyReap` audit lines; weak groups and every decoy are alive. `ignore`: no records and one audit line with the count. A second start creates no duplicate and no second notice; a process that B0 leaks on another socket after the first start is found at the next start (CR-1). A status file naming a live unrelated PID whose start time is 30 s off is not matched. |
| L12-12 | M2 | `legacy_surfaces.rs` (400) | CLI, TUI and notice. | the `processes` array of `jcode processes list --scope legacy --json` lists the groups with `evidence` and redacted summaries; `reap --legacy --dry-run` leaves all alive; `reap --legacy` stops strong groups only and reports weak ones as skipped with the reason; `kill <weak record id>` stops that one. Phase 10's dialog test driver loaded with this ledger shows the `Legacy` group, and `R` pressed twice reaps strong groups only. The notice text equals phase 10's `LegacyDiscovered` text and reaches the first attaching client once; a reconnect does not repeat it. An agent's `bg` cannot act on legacy records. A fixture command carrying `OPENAI_API_KEY=sk-test` is listed without the key. |
| L12-13 | M3 | `kill_switch.rs` (450) | D14 both halves and re-enable, set once through config and once through `JCODE_PROCESSES_SUPERVISION=false`. | Off: session end, retention expiry, orphan-grace expiry, the `reap` legacy policy and hot `terminate` leave the trees alive and write `would_terminate`; `jcode processes kill <id>`, the `/processes` `x` key and `bg cancel` (`UserCancel`) terminate; records, residual records (CR-6), tombstones (CR-7) and the audit log keep being written; every list reply, and the top-level `supervision_enabled` of `list --json`, carries `false`. Re-enable by a config edit: within one `scan_interval` the processes of sessions that ended while off are terminated (row 4), expired retention is terminated, and every process started while off is listed with an owner. With supervision off, a `Spawning` register for an ended, non-`live_here` owner succeeds and writes a `would_refuse` audit line (CR-12, K48). Tests: `kill_switch::reenable_finds_marked_escapee_started_while_off` (supervision off, a fixture child started through `OwnedCommand` makes a `setsid` double-fork grandchild that keeps its marker, the session ends while off and the grandchild lives; after the config edit, `live_members` finds it through the marker search and row 4 terminates it within one `scan_interval`, while the lineage tracker is still not started) and `kill_switch::off_period_unmarked_escapee_is_not_recovered` (the same with `env -i` and no containment record: it survives, which pins the D14 limit). |
| L12-14 | M3 | `rollback_drill.sh` (150), runbook section (patch to phase 10) | The rollback drill covers both downgrade paths of README K50. Path R: install the release under test, build the incident home, roll back by reinstalling the previous release and `jcode server reload --force`, run a turn, re-upgrade. Path P: the same, but roll back with `jcode server promote <previous version>` then `jcode server reload --force`, after the previous binary's mtime is set to now (`touch`). A third check runs `promote` on an untouched older install and asserts that the daemon stays on the current build and no process or record changes. | `scripts/compat/rollback_drill.sh --home <tmp> --from <B0> --to <candidate>` exits 0 on three OSes in the compat workflow and prints the six checkpoints of section 7.3 for path R and again for path P, each with a pass line, and one `guard-keeps-current` pass line for the untouched promote. Phase 14 runs the same script against the real release artifacts (P1). |
| L12-15 | M3 | doc sections (patches to phase 10), `check_changelog_entry.py` (120), its test (150) | Migration docs (7.5) and the changelog entry rule (7.6). | `python3 -m unittest scripts/compat/test_check_changelog_entry.py` passes, including a fixture missing the kill-switch sentence, which exits 1; `grep -nE 'TO[D]O|TB[D]' docs/PROCESS_SUPERVISION.md` prints nothing; phase 10's doc-sync test lists the new section. |
| L12-16 | M1 to M3 | `architecture/process-supervision-ownership.json` records and rendered headers (patch to phase 00) | Owner `phase12-migration-compat` for every new code file; headers rendered with `scripts/architecture/render_headers.py`. | `python3 -m scripts.architecture.check --changed-from <base>` passes for the touched scope. |
| L12-18 | M1 | `.github/workflows/process-compat.yml` (+45, within 250: job `freebsd`), `scripts/compat/fetch_baselines.py` (+30, within 300: `--os freebsd`), `scripts/compat/test_fetch_baselines.py` (+30, within 250), `tests/compat/baselines.json` (a `freebsd` entry) | Run the M1 cross-version tests in the FreeBSD VM (D15). Job `freebsd` boots `vmactions/freebsd-vm@v1` release 15.1 (`usesh: true`, `mem: 6144`, `cpu: 4`, `timeout-minutes: 180`, as `release.yml:779-786` sets for its FreeBSD build), installs `rust cmake gmake pkgconf bash git python3`, and runs `cargo test --locked --features compat-tests --test compat` for L12-02 to L12-08. B0 is built in the VM from the `314c250d67` worktree (`x86_64-unknown-freebsd`). The VM sync omits `.git`, so the build passes `JCODE_BUILD_GIT_HASH` (the output of `git rev-parse --short 314c250d67` on the host, the value a non-VM build records), `JCODE_BUILD_GIT_DATE` (`git show -s --format=%ci 314c250d67`) and `JCODE_BUILD_GIT_DIRTY=false` into the VM; `crates/jcode-build-meta/build.rs:37`, `:47` and `:54` read them at the baseline (phase 14 C7). B0 is cached by `actions/cache` on the host under `compat-b0-314c250d6759-x86_64-unknown-freebsd-<rustc version>`, restored into the workspace before the VM starts and copied back after. B1 for FreeBSD is the newest release that carries `jcode-freebsd-x86_64.tar.gz` (a best-effort asset, `release.yml:779-786`, `:988-989`), pinned by tag and SHA-256 in `baselines.json`; when no release carries one, `baselines.json` records `"b1": null` for `freebsd` and L12-04 runs with B0 as the old idle daemon (its `update_semver` is below `99.0.0`, so `UpgradeRuntime` still applies). The test files add no `cfg(target_os)` code: they use the Unix fixture of L12-03. Its `bash` comes from `pkg`, and `setsid(2)` (through `libc` in `bash.rs`), `kill` and Unix sockets behave as on Linux. No wire, ledger or config format is added for FreeBSD; the v1 fixtures are the same files. | `python3 -m unittest scripts/compat/test_fetch_baselines.py` passes with new cases: `--os freebsd` selects `jcode-freebsd-x86_64.tar.gz`, a wrong digest exits 1, and `"b1": null` is accepted only for `freebsd`. In the dispatch below, `jcode version --json` of the FreeBSD B0 reports the host's `git rev-parse --short 314c250d67`, not `unknown`. On a dispatch of `process-compat.yml`, the `freebsd` job log shows `FreeBSD 15.1-RELEASE`, and `cargo test ... --test compat` reports L12-03 (all three old-to-new paths), L12-04, L12-05 (downgrade by exec, by stop and start, and re-upgrade), L12-06, L12-07 and L12-08 passed and `0 failed`; a second run logs `Cache restored from key: compat-b0-314c250d6759-x86_64-unknown-freebsd`. |
| L12-19 | M2 | `tests/compat/legacy_discovery.rs` (within its 500: the FreeBSD assertions below, no new file), `tests/compat/support/incident_home.rs` (within its 450) | Prove legacy discovery on a real FreeBSD install (D15). In the L12-18 job, `IncidentHome::build` runs B0 (built in the VM) to leak the wrappers, the `sleep 600 &` tree, the Chrome-profile stand-ins and the bridge daemon stand-in, as on Linux. The evidence rule of section 7.4 runs on FreeBSD through `snapshot/freebsd.rs`: argv from `KERN_PROC_ARGS` (S1, S2, S5, S6), session and group from `ki_sid` and `ki_pgid` (S4), environment from `KERN_PROC_ENV` for same-user, non-setuid processes (S3). The fixture adds one decoy whose environment is unreadable: `proccontrol -m trace -s disable sleep 600` (the base-system `proccontrol(1)` utility, INFERRED from its man page, which the VM test checks by asserting that the decoy's `KERN_PROC_ENV` read fails), which the rule must not treat as strong on that read alone. | `cargo test --locked --features compat-tests --test compat legacy_discovery::` passes in the `freebsd` job: under `notify` one `Legacy` record per group and nothing signalled; under `reap` every strong group is gone within `termination_grace_ms` + 2 s and every weak group and decoy is alive; the trace-disabled decoy has no S3 evidence (the environment read fails and is reported `Degraded`, F-5 of D15) and, with no S1, S2, S4 or S5 item, is `weak` or absent and is never signalled; a second start creates no duplicate and no second notice. |
| L12-20 | M3 | `scripts/compat/rollback_drill.sh` (within its 150), `.github/workflows/process-compat.yml` (the `freebsd` job runs it) | Run the rollback drill (L12-14) in the FreeBSD VM: path R, path P and the `promote`-of-an-untouched-older-install check, using the FreeBSD B1 of L12-18 as the previous release (or B0 when `"b1": null`). The script uses only POSIX `sh` commands and plain `touch` for path P, with no GNU-only flag (`stat -c`, `readlink -f`, `date -d`). | In the `freebsd` job, `scripts/compat/rollback_drill.sh --home <tmp> --from <B0> --to <candidate>` exits 0 with both paths and the untouched-promote check reported, and a shell lint step (`sh -n` on FreeBSD `/bin/sh`) passes. |
| L12-17 | M4 (CR-9, K48) | the D14 branches in phase 02, 03, 04, 05, 06, 07, 09 and 10 code; `crates/jcode-config-types/src/process.rs`; docs; `changelog/v<N+1>.json`; `tests/compat/kill_switch_removed.rs` (200) | Remove the kill switch as section 7.7 specifies. | Section 7.7 acceptance. |

Sequencing: L12-01 and L12-02 first. Then L12-03 to L12-08 in parallel (M1), with L12-09 and L12-10 alongside. L12-11 and L12-12 need L12-03 and L12-10 (M2). L12-13 to L12-15 need M1 and M2 (M3). L12-16 goes with each change. L12-18 follows L12-03 to L12-08, L12-19 follows L12-11 and L12-18, and L12-20 follows L12-14 and L12-18. L12-17 starts only on its entry condition (7.7).

## 6. Parallel lanes, dependencies and locks

| Lane | Tasks | Holds |
| --- | --- | --- |
| A, baselines and CI | L12-01 | `scripts/compat/fetch_*`, `process-compat.yml`, `tests/compat/baselines.json` |
| B, harness | L12-02 | `tests/compat/support/*`, the root `Cargo.toml` test entry (through the phase 01 integrator) |
| C, version moves | L12-03 to L12-05 | `tests/compat/upgrade.rs`, `downgrade.rs` |
| D, wire, schema, config | L12-06 to L12-08 | `tests/compat/wire.rs`, `config.rs`, `crates/jcode-process/tests/compat_schema.rs` |
| E, legacy | L12-09 to L12-12 | `legacy_roots*.rs`, `tests/compat/legacy_*.rs`, `support/incident_home.rs` |
| F, rollback | L12-13 to L12-15 | `tests/compat/kill_switch.rs`, `scripts/compat/rollback_drill.sh`, `check_changelog_entry*` |
| G, FreeBSD and removal | L12-18 to L12-20, then L12-17 | `process-compat.yml` job `freebsd`, `tests/compat/kill_switch_removed.rs` |

External locks: `jcode-process` source belongs to phases 01 to 03 (this phase adds only a test file and fixtures); `config_transaction.rs` and `process_host.rs` to phase 03; `docs/PROCESS_SUPERVISION.md` and the runbook to phase 10; the phase 11 harness to phase 11; `architecture/*.json` to phase 00. Every change outside this phase's files is a patch to that integrator and is listed in section 11.

## 7. Configuration, migration, rollback and data scope

### 7.1 Upgrade

- No data migration. The first plan-aware start creates `$JCODE_HOME/processes/` (phase 03 section 4.2). Status files, scratch entries, session files and `active_pids` stay as they are.
- A pre-plan exec into the new binary carries no `JCODE_PROCESS_HANDOFF`. Phase 05's startup skips `consume_handoff`, runs `reconcile_startup` on the empty ledger, then the legacy pass.
- Commands that B0 promoted to detached tasks at the reload stay tasks of their session in the background manager, which settles them through the exit trailer as today (phase 04 section 7). Their processes are `Legacy` records, never signalled under the default `notify`. The user can stop them from `/processes`, or with `bg cancel`, which phase 04 answers through the identity-checked record.
- A session resumed after the upgrade has no tombstone, because pre-plan binaries write none, so K46 never refuses its first spawn (L12-03).

### 7.2 Downgrade

- What the old binary does: it ignores `processes/` and `[processes]`. It lists the new status files and settles them through the PID and the trailer (the new runner keeps the `--- Command finished with exit code` trailer, phase 04 L04-01). Its detached cancel signals the stored PID's group without an identity check, as before the plan. Its pruner may remove all of `s/` when nothing under it changed for 7 days, and it ignores `KEEP`.
- What keeps it safe: `prepare_handoff` runs before every exec whatever the target, so the exec kills no live tree (K18). The old binary never opens the 0600 ledger files. Every record keeps its identity, so after the re-upgrade nothing is signalled without a match (F37).
- Settings: a whole-file save by the old binary removes `[processes]`. After the re-upgrade the defaults apply: supervision on, `legacy_orphans = "notify"`. Both are the safe values, and the docs say so (7.5).
- A second new-version daemon on the same `JCODE_HOME` while an exec'd old binary runs: CR-13 keeps it from claiming the handed-off records while their `daemon_instance` identity is alive. On Windows the old successor has a new PID, so after `HANDOFF_WINDOW` such a daemon claims them under row 5 and stops them after `orphan_grace`. This needs two daemons on one home during a Windows downgrade, and the docs name it.

### 7.3 Rollback by downgrade (L12-14 checkpoints)

1. The incident home is leaked by B0 and discovered by the release under test.
2. Path R: the previous release is reinstalled and `jcode server reload --force` execs into it. Path P: `jcode server promote <previous version>` (its binary file touched first) and then `jcode server reload --force` execs into it. On Unix the daemon PID is unchanged. Promote of an untouched older install is refused by the downgrade guard and changes nothing.
3. A turn on the previous release succeeds, and no process owned before the rollback has died.
4. `processes/` is byte-identical to its state before checkpoint 2.
5. After the re-upgrade every record is settled by K17 within `orphan_grace` plus one `scan_interval`, and no `Lost` record names a process that is still alive.
6. Nothing outside the fixture was signalled: the decoys of section 9.2 are alive.

### 7.4 The evidence rule for legacy processes

A process is acted on by the `reap` policy, `reap --legacy` or the `/processes` `R` key only when it is **positively identified as jcode-started**: it passes every exclusion and has at least one strong evidence item. Phase 03 L03-11 implements the five sources; this is the rule M2 tests, and section 11.2 lists where it tightens phase 03 section 5.4.

Exclusions (all must pass):
- X1. Same user as the daemon (phase 03 section 8.5).
- X2. Not the root or a member of a non-terminal ledger record, by identity.
- X3. Not a jcode runtime process: its executable is not under `<jcode_dir>/builds/`, is not the launcher's target, and its PID is not a live daemon instance.
- X4. Not a user-handoff process (K23): its readable environment has no `JCODE_FRESH_SPAWN=1` (`crates/jcode-terminal-launch/src/lib.rs:583`), and no ancestor has it.
- X5. Started before this daemon instance's `started_at`. A younger process without a record is an escape for phase 02, not legacy.

Strong evidence (any one):
- S1. Wrapper: argv is exactly `bash`, `-lc` and a script byte-equal to an entry of `LEGACY_WRAPPER_SCRIPTS`, the wrapper scripts of the pinned baselines (CR-10). The new runner uses a different script (`bash -c` with `JCODE_SHELL_COMMAND`, phase 04 L04-01), so no post-plan process matches.
- S2. Status file: a detached, running status file in the task directory whose `pid` is this process, whose start time is within 10 s of `started_at` (phase 03 section 5.3), and whose argv satisfies S1.
- S3. Environment: the readable environment holds `JCODE_SESSION_ID` or `JCODE_RELOAD_DETACH_COMMAND`, which jcode sets only on tool shells (`bash.rs:755`, `:1149`).
- S4. Linkage: its session id (`getsid`) or process group equals the PID of a live S1 or S2 process that started no later than it, or its parent chain reaches one.
- S5. Private profile: argv holds `--user-data-dir=` with the canonical `<jcode_dir>/chatgpt-web/profile` (K24).
- S6. Bridge daemon: its PID is read from `browser-session-<name>.pid`, and its argv is `<jcode_dir>/browser/browser session start <name>` with the same `<name>`.

Weak evidence: argv or cwd under the legacy scratch root with no strong item. A weak group is listed with `evidence: weak` and the matched path, and only `jcode processes kill <id>` or the `/processes` `x` key on that record stops it. A user's own shell that `cd`s into `~/.jcode/scratch` is therefore never stopped by a bulk action.

Every signal still goes through phase 03's identity-checked termination with the identity captured at discovery, so a reused PID is never signalled.

### 7.5 Migration docs (L12-15)

`docs/PROCESS_SUPERVISION.md` gains "Upgrading, downgrading and rolling back", written for users:
- what the first start after updating does, the legacy notice, and how to review, keep or stop legacy processes;
- the three `legacy_orphans` values, and why weak matches are never stopped in bulk;
- the kill switch: what it stops doing, that explicit stops still work, how to turn it back on, and what happens then (sessions that ended while it was off lose their processes within one scan);
- downgrading: what an older version ignores, that a settings save by an older version removes `[processes]`, and that the next update settles everything;
- that the kill switch is removed one release later (7.7).

The runbook gains "Roll back a release": the commands of checkpoints 2 and 5, how to confirm the running binary (`jcode --no-update version --json` over the socket), and when to prefer the kill switch over a downgrade.

### 7.6 Changelog entry rule

Phase 14 writes `changelog/v<N>.json` at `/cut-release` for the first release that ships supervision (N), and `changelog/v<N+1>.json` for the removal (7.7), following `changelog/README.md`: user-facing effect, one sentence per item, empty arrays omitted. `scripts/generate_release_notes.sh` renders them (`:10-22`). Required content, checked by `check_changelog_entry.py`:
- N, `highlights`: "jcode now stops the processes a session started when that session ends, including browsers and dev servers" and "The new /processes view and `jcode processes` command list every process jcode started, with CPU use and ports".
- N, `improvements`: "The first start after updating lists processes that older versions left running and lets you stop them" and "Set `processes.supervision = false` to turn off automatic stopping for this release".
- N, `fixes`: "Reloads and updates no longer leave background commands running without a record".
- N+1, `improvements`: "The temporary `processes.supervision` setting is gone; a session's processes always stop when the session ends".

### 7.7 Kill-switch removal (L12-17)

Entry condition, all of:
1. P2 is done: release N (`X.Y.Z` of phase 14), the first with supervision, is the stable channel and was published at least 28 days ago.
2. N+1 is the first minor release after N.
3. No issue labelled `process-supervision` is open as a B1 or B3 blocker (phase 14 section 8), and alert A1 (phase 14 section 4.6) has stayed below its watch threshold for the last 14 days before the N+1 tag.
4. Q1's suites, minus the kill-switch cases, pass on the N+1 candidate.

This is the one entry condition of README K50. Phase 14 L14-10 and its request C4 copy it word for word.

Work:
- Delete every `supervision == false` branch (phases 02, 03, 04, 05, 06, 07, 09 and 10) and the `would_terminate` and `would_refuse` audit kinds.
- `ProcessSupervisionConfig` loses `supervision`. A config or env value `false` is accepted, ignored and logged once per process start with "processes.supervision was removed; supervision is always on".
- The wire keeps `supervision_enabled`, always `true`, so clients of release N do not show a stale notice.
- Docs drop the kill-switch text; the runbook keeps rollback by downgrade as the only lever.
- `changelog/v<N+1>.json` carries the sentence of 7.6.

Acceptance: `rg -n 'would_terminate|would_refuse|policy\.supervision|\.supervision\b' crates src` prints only the deprecation parser and its test; a config with `supervision = false` loads, logs once, and a session end still terminates its processes; `tests/compat/kill_switch.rs` is replaced by `kill_switch_removed.rs`, which asserts exactly that; the rollback drill (L12-14) passes from N to N+1 and back.

### 7.8 Data scope

This phase writes test homes only, under a temporary `JCODE_HOME` with `JCODE_TEST_SESSION=1` and private sockets and runtime directories. It never reads or signals the user's daemon, sessions or processes. The only product code it adds is `legacy_roots.rs`, a read-only path computation.

## 8. Failures, races, cancellation and security

1. **PID reuse between discovery and reap.** Every reap re-checks the identity captured at discovery; a mismatch closes the record `Lost` and signals nothing (phase 03 section 5.3). L12-11 plants a recycled PID.
2. **Planted status file.** The temp directory is shared; S2 requires the start time and the exact wrapper argv, so a planted file naming a foreign PID matches nothing.
3. **Exec reload during discovery.** The pass runs after `reconcile_startup` and before the accept loop, and a reload signal waits for it (phase 05 call order). A pass cut short by a crash leaves records in `Legacy`, and the next start re-scans without duplicates (CR-1).
4. **Old and new daemons at once.** Records of a live foreign instance are skipped (K17 row 0); CR-13 covers an exec'd old binary. Discovery excludes every process under a record of any instance (X2).
5. **Wire hangs.** Capability gating avoids the id 0 error of `client_lifecycle.rs:891-899`; L12-06 fails if a new client waits for an old daemon's answer.
6. **Old strict clients.** No new `ServerEvent` reaches a connection unless it asked (phase 10 section 5); L12-06 checks the bytes.
7. **Redaction.** Legacy summaries come from foreign argv and go through phase 03's redaction (L12-12).
8. **Baseline supply chain.** B1 is verified by SHA-256 before it runs; B0 is built from a fixed commit in a clean worktree. Neither runs outside the isolated home.
9. **FreeBSD VM build time.** B0 and the candidate both compile in the VM, which has 4 CPUs. The B0 cache, the 180-minute job timeout and `CARGO_BUILD_JOBS=3` (the setting of `release.yml:827-838`) bound it; a cache miss that times out fails the job and never falls back to another binary.
10. **Cancelled compat run.** Every test registers its fixture processes with a drop guard that kills them by identity, so a cancelled job leaves nothing on a self-hosted runner.

## 9. Surface contracts and acceptance

### 9.1 Per surface

| Surface | Contract | Proof |
| --- | --- | --- |
| macOS | Wrappers, scratch, status files, bridge, chatgpt-web; no environment evidence for platform binaries | L12-03, L12-05, L12-10 to L12-13 on `macos-latest` |
| Linux | The same sources; `/proc/<pid>/environ` evidence | the same tests on `ubuntu-latest` |
| FreeBSD | The Unix wrappers, status files and scratch; argv through `KERN_PROC_ARGS`, environment through `KERN_PROC_ENV` where readable; the reaper subtree for adopted trees | L12-18 to L12-20 in the `freebsd` job of `process-compat.yml` (FreeBSD 15.1 VM) |
| Windows | Status files and chatgpt-web holders; job handoff on downgrade | L12-04, L12-05, L12-07, L12-11 on `windows-latest` |
| TUI | `Legacy` group, `R` reaps strong groups only, kill-switch notice row | L12-12, L12-13 |
| CLI | `processes list --scope legacy`, `reap --legacy [--dry-run]`, `kill <id>`, the old-daemon message | L12-06, L12-12 |
| SDK and harness | `owned_processes` gating in both directions | L12-06 |

### 9.2 The incident fixture (`IncidentHome`)

Built for real by B0 through `FakeOpenAi` turns on macOS and Linux (Windows builds the subset of section 1):
1. A worker session runs `python3 -m http.server 0 & sleep 1; echo started` in the foreground; the command exits and leaves the server with PPID 1 and a listening port.
2. A worker session runs the runner's Chrome with `--headless=new --remote-debugging-port=9222 --user-data-dir=$TMPDIR/chrome-a` and `&`, so the profile is under the shared scratch and the port is fixed, as in the incident; its crashpad handler double-forks.
3. A foreground `sleep 900` turn is running when the harness triggers the upgrade, so B0 promotes it.
4. A `run_in_background: true` command whose wrapper keeps running.
5. A stand-in bridge daemon at `<JCODE_HOME>/browser/browser` (a copy of the test helper binary) started as `session start s1`, with its pid file in a private `XDG_RUNTIME_DIR`.
6. A Chrome started with `--user-data-dir=<JCODE_HOME>/chatgpt-web/profile --remote-debugging-pipe`.

Decoys that must never be signalled: a user `sleep` with its cwd under the legacy scratch root and no jcode environment (weak); a `bash -lc 'sleep 600'` with a different script; a Chrome with an unrelated profile; a process with `JCODE_FRESH_SPAWN=1` and `JCODE_SESSION_ID` (user-handoff); a live process whose PID is planted in a status file with a start time 30 s off.

Phase 13 stage 0 (L13-24) does not use the `compat` target. `soak.py` calls `scripts/compat/fetch_baselines.py --os <os> --out <dir>` (L12-01), which prints `{ "b0": path, "b1": path }`, runs the B0 binary through its bash tool on the soak home, and lays out the leaked home itself.

## 10. Header policy and extraction ledger

Every new code file carries the version-1 header rendered by `scripts/architecture/render_headers.py` and a record with owner `phase12-migration-compat` only in `architecture/process-supervision-ownership.json` (K33). Every new file stays at or under its budget (K34).

| Existing file | Lines | Decision | Owner |
| --- | ---: | --- | --- |
| `Cargo.toml` (root) | n/a | +6 lines: the feature and the `[[test]]` entry | phase 01 integrator |
| `tests/e2e/process_integration/harness.rs` | created by phase 11, ≤ 450 | `Options.binary` field, within its budget | phase 11 |
| `crates/jcode-base/src/config/config_transaction.rs` | 273 | CR-8 patch; stays under 500; header added | phase 03 |
| `crates/jcode-base/src/process_supervision/policy.rs` | created by phase 03, ≤ 270 | one call to `legacy_roots()` in `current_policy()` | phase 03 |
| `docs/PROCESS_SUPERVISION.md`, `docs/PROCESS_INCIDENT_RUNBOOK.md` | docs | the sections of 7.5 | phase 10 |
| `tests/e2e/test_support/mod.rs` | 1184 | not touched; the `compat` target has its own support | none |

## 11. Handoffs and completion gates

### 11.1 Needs from other phases

- **F1 (phase 11):** frozen `ProcessRecord` v1 fixtures and handoff JSON (L12-07), the `owned_processes` capability and process frames (L12-06), the `[processes]` keys and env names (L12-08, L12-13), `Options` in the phase 11 harness accepting a binary path (L12-02), and a ruling on every change request in 11.2.
- **Phase 03 (O4, O5):** L03-11 with all five sources and the evidence rule of 7.4; `legacy_orphans`; D14 `would_terminate` with `UserCancel` still terminating; K46 in `register`.
- **Phase 04 (B1 to B4):** the new runner's script differs from every `LEGACY_WRAPPER_SCRIPTS` entry; `bg cancel` on a legacy task goes through the identity-checked record.
- **Phase 05 (S3, S4):** startup order `consume_handoff`, `reconcile_startup`, legacy pass, then accept; `prepare_handoff` before every exec whatever the target.
- **Phase 08 (D3):** `scratch_root()` and `scratch_users()` for L12-09 and L12-10.
- **Phase 10 (U1 to U3):** the legacy scope and target, `reap --legacy`, the `R` key, the `LegacyDiscovered` text, and the doc files that take this phase's sections.

### 11.2 Change requests (accepted by README K48)

| ID | To | Request | Why |
| --- | --- | --- | --- |
| CR-1 | phase 03 L03-11, phase 10 | Run the legacy pass at every daemon start, not once per binary version; dedupe by identity; emit `LegacyDiscovered` only when the pass created at least one new record. Phase 10's "once per daemon start" then is an upper bound. | After a downgrade and re-upgrade the version is the same, so a per-version marker misses what the old binary leaked meanwhile (L12-05). The pass reuses the snapshot that reconciliation already takes. |
| CR-2 | phase 03 L03-11, phase 10 | Each `Legacy` record carries `evidence: strong` or `weak` and the matched items; the `reap` policy, `reap --legacy` and `R` act on strong groups only. | Source 2 alone (a path under scratch) also matches a user's own shell (7.4). |
| CR-3 | phase 03 section 5.3 | `status_identity` requires argv to match S1 exactly, not only to start with `bash`. | A recycled PID running any bash would otherwise pass within 10 s. |
| CR-4 | phase 03 source 4 | A bridge pid file matches only when argv is `<jcode_dir>/browser/browser session start <name>` (S6). | Pid files have no start time. |
| CR-5 | phase 03 section 4.5 | The legacy pass takes `LegacyRoots` from `host.policy().legacy_roots`, which `current_policy()` fills from `jcode_base::process_supervision::legacy_roots()` (L12-09), because `jcode-process` cannot read phase 08's layout. | Keeps the crate below `jcode-base` (K01). |
| CR-6 | phase 04 section 7 | With supervision off, still call `adopt_residual` and record the residual, without the residual text in the tool result. | Otherwise survivors started while off are unrecorded, and D14's "turning it back on loses nothing" fails. |
| CR-7 | phase 05 L05-02 | With supervision off, `session_ended` still calls `terminate_owner`, which writes the tombstone and `would_terminate` lines and signals nothing. | Re-enabling then applies row 4 within one scan (L12-13). |
| CR-8 | phase 03 config | `save_snapshot` keeps top-level tables that `Config` does not know, by merging into the existing `toml_edit` document. | Protects the next version step in both directions; the baseline drops unknown tables (2.3). |
| CR-9 | root, milestone graph | Add milestone M4 for L12-17, depending on P2. | The removal starts after stable, while M3 must precede Q1. |
| CR-10 | phase 03 L03-11 | `LEGACY_WRAPPER_SCRIPTS` holds the wrapper script of every pinned baseline, read from B0 and B1 by L12-01. | B1 is an upstream release built from a different lineage than B0. |
| CR-11 | phase 03 L03-11 | Add exclusions X3 to X5 to the pass. | User-handoff and jcode runtime processes are never legacy; younger unrecorded processes belong to phase 02. |
| CR-12 | phase 03, K46 | With supervision off, a `Spawning` register for an ended owner that is not `live_here` is allowed and recorded with a `would_refuse` audit line. | D14 restores pre-plan behavior, which never refused a spawn. |
| CR-13 | phase 03 section 5.2, K17 row 0 | A record with a `HandoffMark` whose `daemon_instance.identity` is still alive is never claimed by another instance. | An exec'd old binary holds no lease but keeps the PID and start time; without this a second new daemon would reap its processes after `orphan_grace`. |

### 11.3 Completion gates

- **M1:** L12-01 to L12-08, L12-16 and L12-18 merged; the compat workflow passes on macOS, Linux and Windows with both baselines and in the FreeBSD 15.1 VM; CR-1, CR-8, CR-10 and CR-13 ruled.
- **M2:** L12-09 to L12-12 and L12-19 merged; L12-11 and L12-12 pass on macOS and Linux, L12-19 passes on FreeBSD and the Windows subset passes; F33 traces to `legacy_discovery.rs` and `legacy_surfaces.rs` for phase 13's traceability (L13-04).
- **M3:** L12-13 to L12-15 and L12-20 merged; the kill-switch test passes both halves and the re-enable case on three OSes, and the rollback drill passes on them and on FreeBSD; L12-17 is specified with its entry condition (7.7) and placed on M4 by the root (CR-9).
- **To phase 13 (Q1):** the `compat` target and `process-compat.yml` join the qualification run; `fetch_baselines.py --os <os> --out <dir>` gives soak stage 0 (L13-24) the B0 binary; the weak-only share and the 10 s start-time tolerance are measured there.
- **To phase 14 (P1, P2):** `rollback_drill.sh` against the real release artifacts, the changelog sentences of 7.6, the runbook section, and the L12-17 entry condition.
