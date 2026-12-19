# Phase 14: Rollout and operations

Execution mode: serial. One release owner runs the phase. Inside it, the tooling tasks L14-01 to L14-05 run in parallel lanes (section 6).

Depends on: Q1 for P1, and P1 for P2 ([milestone-graph.json](milestone-graph.json)). Through Q1 it inherits M3, F1 and every parallel milestone. Named deliverables it consumes: U3 (the user guide, the runbook, the `process_supervision` telemetry event, the changelog text), M1 and M3 (downgrade and kill switch proven), M2 (legacy discovery proven on upgraded installs), and Q1's `qualification.yml`, `scripts/qualification/soak.py`, `bars.json` and `report.json`.

Produces:
- **P1, canary release.** The release source fixed (D16: the release repository is a build-time constant that defaults to the repository that built the binary, and the fork's release and preview workflows publish), the version bumped to `X.Y.Z`, a working prerelease channel for canaries built from the exact Q1 commit and published as `vX.Y.Z-preview.N` with seven archives (the six hosted targets and FreeBSD x86_64, built in a FreeBSD VM, D15); a runtime identity verifier; a release-artifact drill that exercises upgrade, legacy cleanup, the kill switch and a downgrade on seven targets (six hosted runners, and FreeBSD in a VM on 15.1 and 14.5); a telemetry dashboard and threshold checker; alert and support sections in the runbook; and a recorded canary exit decision.
- **P2, stable release and operations.** The stable release `vX.Y.Z` on macOS, Linux, Windows and FreeBSD (nine files, FreeBSD required, D15), its changelog and release notes, a 14-day monitoring window with alert responses, the scheduled kill-switch removal release, the incident closure record for F01 to F44, and the final worktree and branch cleanup.

`X.Y.Z` is the root `Cargo.toml` package version of the candidate commit: the next minor version after the newest stable release when P1 starts (at the time of writing `v1.2.4`, so `1.3.0`). The baseline `Cargo.toml` says `1.1.0`, so task L14-12 bumps it. "The release repository" below is the repository that builds and publishes: by D16 the fork `SiavZ/jcode`, written `<release repo>`; the owner's alternative is in section 11.

The sections follow the template of [README section 7](README.md#7-phase-file-template); the header lines above are section 1.

## 2. Goal, findings covered and limits

Phase 14 owns no finding ([FINDINGS.md](FINDINGS.md)). It proves on shipped artifacts and on real users' daemons that the fixes qualified by Q1 are what users run, watches them, and closes the incident.

| Scope | What P1 and P2 prove | Task |
| --- | --- | --- |
| F01 to F09, F25 (shell) | The drill reproduces the F01 and F02 leak with the previous stable artifact, and shows that the candidate artifact ends session processes, adopts the old leak as legacy and reaps it on request | L14-03 |
| F02, F04, F13 to F16, F19, F38, F42 to F44 (lifecycle) | Drill steps D3, D5 and D6 on the artifacts; alert A7 watches the session-end path in the field | L14-03, L14-04 |
| F10, F11, F20 to F24, F26 to F30 (escapes, services, browser) | Ring 0 daily census of the incident signatures and Q1's soak harness run on the canary artifacts | L14-02, L14-07 |
| F31, F32, F41 (surfaces, governance) | Alerts A4 and A5; the support playbook uses `/processes` and `jcode processes` | L14-04, L14-05 |
| F33 (legacy) | Drill step D2; the D13 user communication | L14-03, L14-08 |
| F12, F35, F36 (engineering) | The stable release workflow and exact-commit CI pass on all platforms | L14-09 |
| F17, F18, F34, F37, F39, F40 (ledger, scratch, primitives) | Identity checks I1 to I6 on two daemons sharing one home; drill step D5 | L14-02, L14-03 |
| All, F01 to F44 | The incident closure record links every finding to its Q1 trace and to the stable release | L14-11 |

Limits:
- **Telemetry cannot tell a canary from a stable build.** The event field `version` is the root package version (`crates/jcode-telemetry-core/src/state_support.rs:229-230`, `crates/jcode-build-meta/src/lib.rs:112-114`), so `1.3.0-preview.7` and `1.3.0` both report `1.3.0`. Canary metrics are therefore read only while no stable `vX.Y.Z` exists, filtered to `build_channel = 'ci_release'` (section 3.3). After stable, the same filter measures canary and stable together, which is the intent.
- **Opted-out users are invisible.** `JCODE_NO_TELEMETRY`, `DO_NOT_TRACK` and the marker files stop every event (`TELEMETRY.md:46-47`, `:508-517`). Ring 0 hosts keep telemetry enabled, so the coverage floor never depends on volunteers.
- **The updater never rolls a fleet back.** Automatic checks install only a newer version (`crates/jcode-update-core/src/lib.rs:385-394`, `crates/jcode-app-core/src/update_stable.rs:1-6`). A fleet-wide rollback is therefore a newer patch release (section 7.3, R2). Per-user downgrade exists (R3).
- **FreeBSD is required.** D15 makes FreeBSD x86_64 a supported OS and D16 makes its archive a required stable asset. At the baseline `release.yml` builds `jcode-freebsd-x86_64` as best effort (`.github/workflows/release.yml:775-784`, `continue-on-error: true`, not in the `release` job's `needs`, finalization passes `--allow-missing freebsd-x86_64`, `:988-989`), although `RELEASING.md:204-214` already lists it among nine required files. L14-14 makes the workflow match, and gives `preview.yml` a FreeBSD build, so the canary carries the archive too (section 4.5, FreeBSD drill job). No release of either repository has ever carried a FreeBSD asset (section 3.1), so the drill's previous FreeBSD binary is phase 12's B0 build. Qualification of supervision on FreeBSD is phase 13's (D15); the release notes state phase 13's measured FreeBSD limits. The drill meets those limits as measured rows, not as gaps (section 4.5): F-1, F-3 and F-4 shape step D2, and F-2 shapes steps D3 and D6 on 14.5.
- **Windows canary binaries are unsigned.** The prerelease pipeline publishes unsigned Windows binaries (`RELEASING.md:66-67`); only `release.yml` signs (`.github/workflows/release.yml:633-770`). Canary participants on Windows accept that, as every preview participant already does.

## 3. Evidence and entry conditions

Every `path:line` was re-read by this writer at `314c250d67`. Live repository state was read with `gh` on 2026-12-01.

### 3.1 How jcode releases today

| Fact | Evidence | Status |
| --- | --- | --- |
| Stable releases come from a `vX.Y.Z` tag push to `release.yml`, never for `-preview.` tags. Every job needs `create-release`, which runs only when `github.repository == '1jehuang/jcode'`, so the whole workflow is skipped in the fork (zero `release.yml` and zero `preview.yml` runs exist in `SiavZ/jcode`, and the fork has no release). `preview.yml` has the same gate (`:41`, `:231`) | `.github/workflows/release.yml:41-44`, `:58-65`, `:86`; `gh run list -R SiavZ/jcode --workflow release.yml` (read-only, 2026-12-01) | VERIFIED |
| `jcode update`, the installers and the release links all name `1jehuang/jcode`: `GITHUB_REPO` is a private const used for the latest-release API URL, the commits URL, an `html_url`, the git clone URL, the stable and preview release listings and the dev-guard compare URL; `JCODE_UPDATE_RELEASE_URL` replaces only the latest-release URL and only under a sandboxed `JCODE_HOME`; `scripts/install.sh:4` and `scripts/install.ps1:51` hard-code the repo and prefer `https://jcode.sh/releases` metadata (`install.sh:5`, `install.ps1:55`); `get_asset_name()` has no FreeBSD arm | `crates/jcode-app-core/src/update.rs:31`, `:176-210`, `:272`, `:352`, `:745`; `update_stable.rs:102`; `update_preview.rs:146`; `update_dev_guard.rs:128-129`; `crates/jcode-update-core/src/lib.rs:141-175` | VERIFIED |
| Build metadata is already injected at build time: `crates/jcode-build-meta/build.rs` emits `cargo:rustc-env=JCODE_*` lines, reruns on `JCODE_RELEASE_BUILD` and `JCODE_BUILD_SEMVER`, and `src/lib.rs:16-32` exposes them with `env!`. `JCODE_CI_BUILD` is read with `option_env!` in the telemetry crates and is not part of build-meta | `crates/jcode-build-meta/build.rs:134-141`, `:172-173`; `crates/jcode-telemetry-core/src/state_support.rs:328` | VERIFIED |
| Secrets the fork lacks and the workflows need: `DEPLOY_KEY` (checkout and the ssh agent, `release.yml:256`, `:273`, `:369`), `JUSTRUST_API_KEY` (the hosted Linux build fails without it, `release.yml:403-406`, `preview.yml:133`), the Azure signing secrets and variables (`:649-655`), `HOMEBREW_DEPLOY_KEY`, `AUR_SSH_KEY`, `DISCORD_RELEASE_WEBHOOK`. The git dependencies in `Cargo.toml` files are public https URLs, so no ssh key is needed to build | `.github/workflows/release.yml`; `crates/jcode-app-core/Cargo.toml:109`; `crates/jcode-tui-mermaid/Cargo.toml:22` | VERIFIED (that the fork lacks the secrets is INFERRED from the fork never having run them) |
| The fork's own `ci.yml` runs on pushes to `master` (`.github/workflows/ci.yml:67-74`). Its latest run (2026-10-05, run 37348056079) failed two mandatory jobs. `Quality Guardrails` failed because 20 production files crossed the 1200-line ratchet of `scripts/check_code_size_budget.py` (for example `crates/jcode-base/src/jev.rs` at 1987 lines). `Build & Test (ubuntu-latest)` failed because `tui::app::tests::test_mouse_scroll_events_are_classified_as_scroll_only` panicked at `crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01.rs:202`. `Build & Test (macos-latest)` and `(windows-latest)` passed. The macOS failure that blocks `release.yml` for `v1.2.0` is on upstream's commit | `gh run view 37348056079 -R SiavZ/jcode --log-failed` (read-only) | VERIFIED |
| The fork has created no workflow run since 2026-10-08, when a scheduled `Update weekly stars chart` run was skipped. The merge of PR #28 into `master` on 2026-12-01 (`5d330e295`) has no check runs and no commit statuses. Actions are enabled for the repository (`enabled: true`, `allowed_actions: all`) and every workflow is `active`, so the cause is outside what the read-only API shows: account-level Actions or billing state, or a repository setting the API does not report | `gh api repos/SiavZ/jcode/actions/runs`, `gh api repos/SiavZ/jcode/commits/5d330e295/check-runs`, `gh api repos/SiavZ/jcode/actions/permissions` (read-only, 2026-12-01) | VERIFIED |
| The size ratchet still fails on today's master. `python3 scripts/check_code_size_budget.py` on local `master` `2a9211f6e` exits 1 with 6 new oversized files and 22 oversized files that grew. `Quality Guardrails` is a mandatory release job (`scripts/check_release_ci.py:21-22`) | local run, 2026-12-01 | VERIFIED |
| The stable workflow requires exact-commit CI and a tag equal to the `Cargo.toml` version; it publishes with `--latest` | `.github/workflows/release.yml:149-167`, `:1089`; `scripts/quick-release.sh:206-208` | VERIFIED |
| Release notes come from `changelog/v<version>.json` | `.github/workflows/release.yml:110-118`, `changelog/README.md:1-5` | VERIFIED |
| After publication: installer smoke, Discord, Homebrew tap, AUR | `.github/workflows/release.yml:1094-1264` | VERIFIED (research p14, lines re-read for 1089 and 775-784) |
| Every tag-triggered `release.yml` run since `v1.0.3` failed: `v1.2.4` with "Tag does not match the package version" (run 46430086114), `v1.2.0` with "Build & Test (macos-latest) has non-success conclusion" (run 46397007166) | `gh run list -w release.yml`, `gh run view --log` | VERIFIED |
| `v1.1.9` and `v1.2.1` to `v1.2.4` were published by `scripts/publish_linux_release_direct.sh` with only Linux tarballs (`jcode-linux-x86_64.tar.gz`; `v1.2.1` also has `jcode-linux-aarch64.tar.gz`) and marked `--latest` | `scripts/publish_linux_release_direct.sh:1-4`, `:149-155`; `gh release view v1.2.4` | VERIFIED |
| The stable updater falls back to the newest stable release that has this platform's asset, so macOS and Windows users stay on `v1.2.0` today | `crates/jcode-app-core/src/update_stable.rs:1-6`, `:20-30` | VERIFIED |
| A tagged release can be pinned to an exact commit | `scripts/quick-release.sh:19`, `:25-31`, `:90-92` (`--remote --source-commit <sha>`) | VERIFIED |
| `preview.yml` publishes `v1.0.0-preview.N` prereleases (`--prerelease --latest=false`) and refuses to publish once `v1.0.0` exists; every run now fails with "v1.0.0 stable tag exists, preview publishing has ended" (run 46429273950) | `.github/workflows/preview.yml:3-11`, `:30`, `:41`; `scripts/preview_release.py:37-45`, `:111-130` | VERIFIED |
| The same `v1.0.0-preview` pin is in `reconcile_preview_release.py:16`, `verify_preview_arm_runtime.py:20` and `build_preview_linux_hosted.sh:40` | files | VERIFIED |
| Preview builds cover six targets on runners `ubuntu-22.04`, `ubuntu-24.04`, `macos-latest`, `macos-15-intel`, `windows-latest`, `windows-11-arm` | `.github/workflows/preview.yml:72-94` | VERIFIED |
| `preview.yml` has no FreeBSD job at the baseline, and master is byte-identical to it for `preview.yml`, `release.yml` and `freebsd-smoke.yml` (`git log 314c250d67..master` on the three files is empty). `publish` needs `[quiet-and-ci, build, native-arm-runtime]` and `preview_release.py:19-20` fixes `ASSETS` to the six `jcode-{linux,macos,windows}-{x86_64,aarch64}.tar.gz` files; `inventory()` (`:68-75`) refuses any other set, so a seventh archive fails `publish` | `.github/workflows/preview.yml:64-97`, `:229-253`; `scripts/preview_release.py:19-20`, `:68-75` | VERIFIED |
| No release of `SiavZ/jcode` exists (it has tags only) and no release of `1jehuang/jcode` carries a FreeBSD asset: `v1.1.9`, `v1.2.1` to `v1.2.4` are Linux only, `v1.2.0` has macOS, Linux and Windows, the newest `v1.0.0-preview.N` and five `selfdev-linux-*` prereleases have no FreeBSD file. The `build-freebsd` job was `skipped` in the failed `v1.2.4` run | `gh release list` and `gh release view <tag> --json assets` on both repositories, 2026-12-01; run 46430086114 | VERIFIED |
| `freebsd-smoke.yml` boots `vmactions/freebsd-vm@v1` (a major tag, not a commit), release `15.1`, `usesh: true`, `mem: 6144`, `cpu: 4`, default rsync sync, and its last five runs on `1jehuang/jcode` concluded `success`. Phase 00 L00-11, phase 12 L12-18 and phase 13 L13-30 name the same `@v1`, so this phase does too | `.github/workflows/freebsd-smoke.yml:50-61`; `gh run list -w freebsd-smoke.yml`; phases 00, 12 and 13 | VERIFIED |
| The FreeBSD VM source sync omits `.git`, so a VM build records `git_hash = unknown` unless `JCODE_BUILD_GIT_HASH` is set; the baseline `build-freebsd` sets neither it nor `JCODE_BUILD_GIT_DATE` | `.github/workflows/release.yml:803-856` (comment at the `lock_snapshot` step); `crates/jcode-build-meta/build.rs:35-52` | VERIFIED |
| `scripts/compat/fetch_baselines.py` does not exist yet. L12-01 plans it, and L12-18 adds `--os freebsd`: B0 is built in the VM from the `314c250d67` worktree, and `"b1": null` is allowed for FreeBSD while no release carries the asset | phase 12 L12-01, L12-18; `find` over the repository finds no `scripts/compat/` | VERIFIED |
| FreeBSD `ps` accepts `ps -axwwo pid,ppid,lstart,command`: `-a`, `-x` and `-w` group, `-ww` uses as many columns as needed, `lstart` prints the start time in strftime `%c` format, `command` last is never truncated | FreeBSD 15.1 `ps(1)` manual page (man.freebsd.org); the VM run of L14-03 is the proof on the images | VERIFIED |
| The shipped client already has a prerelease channel: `UpdateChannel::Preview` accepts `vX.Y.Z-preview.N` and `selfdev-*` prereleases with this platform's asset and `SHA256SUMS`, compared by semver precedence | `crates/jcode-config-types/src/update_policy.rs:8-28`; `crates/jcode-app-core/src/update_preview.rs:43-62`, `:93-109`, `:169-202`; `crates/jcode-update-core/src/lib.rs:385-394` | VERIFIED |
| `jcode update --channel preview|stable`, `--prerelease`, `--stable`; after installing, `jcode update` runs `server reload --force` | `src/cli/args.rs:378-395`; `src/cli/hot_exec.rs:421`, `:523` | VERIFIED |
| Automatic update checks run every 30 minutes and never downgrade | `crates/jcode-app-core/src/update.rs:40`, `:80-95` | VERIFIED |
| Per-user downgrade: `jcode server promote <version>` pins the shared server channel to an installed version and `jcode server reload --force` applies it, but `reload_exec_target` refuses a candidate whose binary file is strictly older than the running one and re-execs the current build instead, so the downgrade works when the previous binary file is newer (a fresh install, or a touched file); the installer takes `--version <tag>` and writes fresh files | `src/cli/args.rs:863-891`; `crates/jcode-app-core/src/server/reload_exec_target.rs:37-111`, `util.rs:179-212`; `scripts/install.sh:31`, `:80-88` | VERIFIED |
| `jcode publish-build --source <dir> --version <v> --channel stable --launcher <path>` installs an extracted archive into the version store; the store hard-links or copies, so bytes are unchanged | `scripts/install.sh:566-571`; `crates/jcode-build-support/src/lib.rs:248-251` | VERIFIED |
| `scripts/update_rehearsal.py` already sandboxes `JCODE_HOME`, `JCODE_RUNTIME_DIR` and `JCODE_INSTALL_DIR` for updater rehearsals | `scripts/update_rehearsal.py:371-387` | VERIFIED |
| There is no version-bump script: the release commit edits `Cargo.toml`, `Cargo.lock` and `changelog/` | `RELEASING.md:107` | VERIFIED |
| `changelog/index.json` lists up to `1.1.0`; no entry exists for `v1.2.0` to `v1.2.4`, and `v1.0.2` is missing from the index | `changelog/index.json`, `ls changelog` | VERIFIED |
| `RELEASING.md:5-27` still describes `selfdev-linux-<commit>` prereleases, but `selfdev-linux.yml` now publishes stable releases (`--prerelease=false --latest`, `:170`, `:177`) | files | VERIFIED |

### 3.2 Runtime identity

| Fact | Evidence | Status |
| --- | --- | --- |
| Every daemon writes `~/.jcode/servers.json` with `pid`, `version`, `git_hash`, `socket`, `started_at` | `crates/jcode-base/src/registry.rs:17-38`, `:190-191` | VERIFIED |
| `jcode version --json` prints the binary's `version`, `semver`, `git_hash`, `git_tag`, `release_build` | `src/cli/commands/report_info.rs:434-463` | VERIFIED |
| A runtime override can change the reported identity: `JCODE_RUNTIME_RELEASE_SEMVER` and `JCODE_RUNTIME_RELEASE_GIT_{HASH,DATE,TAG}` | `crates/jcode-build-meta/src/lib.rs:1-8`, `:44-94` | VERIFIED |
| The debug `server:info` command returns `version` and `git_hash` without a session | `crates/jcode-app-core/src/server/debug_server_state.rs:276-317` | VERIFIED |
| Debug commands other than production group transfer need `display.debug_socket` or `JCODE_DEBUG_CONTROL` | `crates/jcode-app-core/src/server/debug.rs:43-47`, `crates/jcode-app-core/src/server/util.rs:13-25` | VERIFIED |
| Debug `create_session:<dir>`, `tool:<name> <json>` and `destroy_session:<id>` drive tools without a model | `crates/jcode-app-core/src/server/debug_session_admin.rs:15-46`, `:109-112`; `crates/jcode-app-core/src/server/debug_command_exec.rs:233-253`; precedent `scripts/test_swarm_debug.py:18-66` | VERIFIED |
| On the audit Mac at 2026-12-01, two daemons share one `JCODE_HOME`: `forest` runs `314c250d67` (pid 43423) and `lighthouse` runs `5d330e295` (pid 48734), while `builds/shared-server` points at `b92374aa49`, a third build | `~/.jcode/servers.json`, `~/.jcode/builds/shared-server-version` | VERIFIED |
| On macOS `ps -o comm=` shows the launch path `~/.jcode/builds/stable/jcode`, a symlink, for both daemons; `lsof -p <pid> -a -d txt -Fn` shows the real image under `builds/versions/<id>/jcode` | live commands | VERIFIED |
| Linux `/proc/<pid>/exe` resolves the running image; Windows `(Get-Process -Id <pid>).Path` returns it | OS behavior | INFERRED |
| Phase 03 writes `processes/instances/<token>.json` (`DaemonInstance { token, pid, start_time, version, socket, started_at }`) and holds `instances/<token>.lease` locked for the image's life | [03](03-ownership-ledger-and-supervisor.md) section 4.2 and line 71 | INFERRED (plan contract) |
| `std::fs::File::lock` is `flock` on Unix and `LockFileEx` over the whole file on Windows, so a non-blocking lock attempt from another process fails while the daemon holds it | Rust std docs | INFERRED |

AGENTS.md rules this phase applies: a private socket and `JCODE_HOME` plus `JCODE_TEST_SESSION=1` for every synthetic run, never the user's daemon or sessions (`AGENTS.md:80-86`); `cargo build` proves nothing until the daemon that serves the session runs the new image (`AGENTS.md:88-93`); resolve symlinks before inspecting a binary (`AGENTS.md:110-112`). The live observation above shows why the symlink is not evidence: the identity verifier reads the running process image.

### 3.3 Telemetry and docs

| Fact | Evidence | Status |
| --- | --- | --- |
| Phase 10 adds the daily `process_supervision` event with 13 counters, `window_hours` and `supervision_enabled`, stored in `process_supervision_details` and kept 365 days | [10](10-user-client-and-api-surfaces.md) L10-14 | INFERRED (plan contract) |
| The shared envelope carries `build_channel` and `is_ci`; official CI release builds report `ci_release` because both workflows set `JCODE_CI_BUILD=1` | `crates/jcode-telemetry-core/src/lib.rs:719-728`; `crates/jcode-telemetry-core/src/state_support.rs:309-332`; `.github/workflows/preview.yml:29`, `.github/workflows/release.yml:303` | VERIFIED |
| `events` has `version`, `os`, `created_at`, `event_id`, `build_channel`, `is_ci`; `session_start` and `session_crash` are stored in the main database (`BULK_EVENTS` lists only three other events) | `telemetry-worker/schema.sql` (events table), `telemetry-worker/src/worker.js:24` | VERIFIED |
| Dashboards are single-statement `.sql` files run by `scripts/run-dashboard.mjs` through `npm run <name>`; worker tests run with `node --test test/*.test.mjs` | `telemetry-worker/scripts/run-dashboard.mjs:1-40`, `telemetry-worker/package.json:8`, `:22`, `:27` | VERIFIED |
| A rollout precedent exists: `telemetry-worker/CONCURRENCY_ROLLOUT.md` (deployment, CI-tagged verification, "the Worker rollout alone does not update installed binaries") | file | VERIFIED |
| The TUI "Updates" box shows unseen commit subjects, not changelog JSON | `crates/jcode-tui/src/tui/ui_changelog.rs:159-198` | INFERRED (research p14) |
| Release-tooling Python tests run in `ci.yml` | `.github/workflows/ci.yml:208-225` | VERIFIED |
| `scripts/test_preview_release.py` is 606 lines | `wc -l` | VERIFIED |

### 3.4 Entry conditions for P1

1. Q1 is complete: `qualify.py gate` applies `scripts/qualification/bars.json` to `report.json` and exits 0 on the candidate commit, and the three sign-offs are recorded ([13](13-production-qualification.md) L13-28, section 11.1).
2. The candidate commit is on `master` of the release repository `SiavZ/jcode` (D16), where the baseline lives, and L14-13 and L14-14 are merged, so the publishing workflows run there. The workflow gates at the baseline name only `1jehuang/jcode` (`.github/workflows/release.yml:65`, `.github/workflows/preview.yml:41`); L14-14 widens them. The fork is far ahead of upstream (`git rev-list --left-right --count 314c250d67...upstream/master` after `git fetch upstream` gives the current numbers; 1765 ahead and 137 behind on 2026-12-01). Shipping through upstream instead is the owner's alternative (D16); it needs upstream's acceptance of the integration branch and its own release, and then `<release repo>` is `1jehuang/jcode`.
3. The candidate commit's root `Cargo.toml` version is `X.Y.Z` and `Cargo.lock` matches (L14-12), so the tag check of `release.yml` passes later without a source change. At the baseline the version is `1.1.0`, and without L14-12 the canary tag would be `v1.1.0-preview.N`.
4. Exact-commit CI is green on the candidate in the release repository, including every mandatory job (`Build & Test` on ubuntu, macos and windows, Quality Guardrails and Windows ARM64 Release Configuration; `scripts/check_release_ci.py:21-26`): `python3 scripts/check_release_ci.py <sha> --repo <release repo> --timeout 0` exits 0 (L14-15).
5. The telemetry worker with phase 10's L10-14 changes is deployed and migration `0033_process_supervision.sql` is applied in production (`npm run migrate:process-supervision`, then `npx wrangler deploy`).
6. U3 docs are merged: `docs/PROCESS_SUPERVISION.md` and `docs/PROCESS_INCIDENT_RUNBOOK.md`.

## 4. Proposed modules and owners

### 4.1 File tree and line budgets

```
.github/workflows/preview.yml                       282 -> ~300   dispatch-only publication, semver from Cargo.toml (L14-01), FreeBSD VM build (L14-14)
.github/workflows/process-supervision-drill.yml     new, 200      seven-target artifact drill: six hosted jobs and the FreeBSD VM job (L14-03)
Cargo.toml, Cargo.lock                              1 line each   version `X.Y.Z` (L14-12)
crates/jcode-build-meta/build.rs, src/lib.rs        +25, +6       `JCODE_RELEASE_REPO` and `release_repo()` (L14-13)
crates/jcode-app-core/src/update.rs, update_stable.rs, update_preview.rs, update_dev_guard.rs, and their tests   `GITHUB_REPO` removed, `release_repo()` used (L14-13)
crates/jcode-update-core/src/lib.rs                 +6           FreeBSD arm of `get_asset_name` (L14-13)
scripts/install.sh, scripts/install.ps1             +20 each      `JCODE_RELEASE_REPO`, fork default, FreeBSD x86_64 (L14-13)
scripts/test_install_release_repo.sh                new, 80       stubbed-curl test of the installer's URLs (L14-13)
.github/workflows/release.yml                       over 1200, +40 gates, secrets fallback, FreeBSD required (L14-14)
scripts/check_release_ci.py                         unchanged     run with `--repo <release repo>` (L14-15)
RELEASING.md                                        also: release repository, nine required assets (L14-14)
scripts/preview_release.py                          152 -> ~167   tag pattern and window check (L14-01), seventh asset (L14-14)
scripts/reconcile_preview_release.py                86, 1 line    tag pattern (L14-01)
scripts/verify_preview_arm_runtime.py               55, 1 line    tag pattern (L14-01)
scripts/build_preview_linux_hosted.sh               136, 3 lines  tag pattern (L14-01)
scripts/test_preview_release.py                     606, ~12 lines changed expectations (L14-01, section 10)
scripts/test_preview_release_canary.py              new, 220      generalized tag and window tests (L14-01)
tests/test_preview_linux_hosted.py                  278, ~6 lines tag pattern cases (L14-01)
scripts/test_reconcile_preview_release.py           156, ~4 lines tag pattern cases (L14-01)
scripts/release/release_assets.py                   new, 200      download, SHA256SUMS check, extract, hash (L14-02)
scripts/release/verify_runtime_identity.py          new, 400      checks I1 to I6 and census mode (L14-02)
scripts/release/test_verify_runtime_identity.py     new, 300      fake daemon, fake registry, fake ledger (L14-02)
scripts/release/process_supervision_drill.py        new, 495      steps D0 to D6, `--previous-binary` (L14-03)
scripts/release/test_process_supervision_drill.py   new, 270      step plan, FreeBSD `ps` parsing and evidence parsing with a fake jcode (L14-03)
telemetry-worker/process-supervision.sql            new, 120      dashboard (L14-04)
telemetry-worker/scripts/check-process-supervision.mjs  new, 220  alerts A1 to A8 (L14-04)
telemetry-worker/test/process-supervision-rollout.test.mjs  new, 300  SQL and checker on node:sqlite (L14-04)
telemetry-worker/package.json                       +2            `process-supervision`, `process-supervision:check` (L14-04)
docs/PROCESS_INCIDENT_RUNBOOK.md                    patch to phase 10: "Release monitoring alerts", "Support playbook" (L14-05)
RELEASING.md                                        rewrite of "Opt-in v1 preview channel" as "Prerelease and canary channel" (L14-01)
changelog/vX.Y.Z.json, changelog/index.json         P2 entry (L14-08)
docs/audits/leftoversissue/implementation/ROLLOUT.md          evidence record for P1 and P2 (L14-06, L14-07, L14-09, L14-10)
docs/audits/leftoversissue/implementation/INCIDENT_CLOSURE.md  F01 to F44 closure record (L14-11)
```

Owner of every new file: `phase14-rollout-operations`, recorded only in `architecture/process-supervision-ownership.json` through the phase 00 integrator (K33). `.github/workflows/*.yml` and `ci.yml` entries are staged by root (phase 00 section 6).

### 4.2 The canary channel (decision)

The shipped client already has a working prerelease channel; only publication is closed. The smallest canary is to reopen publication for deliberate dispatches, keyed to the next release version:
- `preview.yml` loses its `push` trigger and publishes only from `workflow_dispatch`. The owner ended the automatic preview series at `v1.0.0` (`scripts/preview_release.py:111`); a canary is a deliberate act, so automatic per-push previews stay off.
- The tag becomes `v<Cargo.toml version>-preview.<run_number>`, computed in the `quiet-and-ci` job and passed to later jobs as a job output. `JCODE_BUILD_SEMVER` stays the transport (`RELEASING.md:70-71`).
- `require_preview_window(repository, tag)` refuses when the stable tag `v<base>` already exists, because a preview of a released version would sort below it and nobody would receive it. For `v1.0.0-preview.N` this is today's rule.
- The four other `v1.0.0-preview` patterns accept `v<major>.<minor>.<patch>-preview.<N>` with the same digit rules; `build_preview_linux_hosted.sh` additionally requires the base to equal the `Cargo.toml` version, as it already does for `-selfdev.N`.
- Nothing changes in the client. Any build from `1.1.0` on can join with `jcode update --channel preview` (changelog `v1.1.0.json`, "One-command prerelease switching").

A canary built this way sorts above every `1.2.x` stable and below `vX.Y.Z`. Preview-channel users stay on the canary after the stable release, because the preview channel only considers prereleases (`update_preview.rs:93-109`); the canary exit message tells them to run `jcode update --stable`.

### 4.3 Rings

| Ring | Who | How they get the canary | Evidence |
| --- | --- | --- | --- |
| Ring 0 | Two hosts per OS run by the implementing team as daily drivers, with telemetry on: the 18-core audit Mac and one more macOS host, one Linux x86_64 and one Linux aarch64 host, one Windows x86_64 host and one Windows aarch64 host, and two FreeBSD x86_64 VM hosts, one on 15.1 (Q1's FreeBSD 15.1 VM host) and one on 14.5, both run as the non-root user. The Q1 reference Mac, Linux VM and Windows VM ([13](13-production-qualification.md) section 9.6) count. | `jcode update --channel preview`, the real packaged path | Daily L14-02 identity and census JSON in `ROLLOUT.md` |
| Ring 1 | Users already on the preview channel, and users who opt in after the announcement | automatic preview updates, or `jcode update --channel preview` | Telemetry dashboard (L14-04) and issues labelled `process-supervision` |
| Artifact drill | GitHub runners on the six hosted preview targets, and FreeBSD x86_64 in a VM on 15.1 and 14.5 | `gh release download` of the exact tag | L14-03 evidence artifacts |

### 4.4 Runtime identity proof (L14-02)

`verify_runtime_identity.py --jcode-home <dir> [--socket <path>] --expect-tag <tag> [--archive <file> | --binary <file>] [--expect-supervision true|false] [--json]` runs these checks for one daemon, or for every daemon in `servers.json` when `--socket` is absent:

| Check | Pass rule |
| --- | --- |
| I1 registry | `servers.json` has an entry for the socket with a live `pid` |
| I2 image | the running image path of that pid: `/proc/<pid>/exe` on Linux, the first `txt` entry of `lsof -p <pid> -a -d txt -Fn` on macOS, `(Get-Process -Id <pid>).Path` on Windows, `sysctl -n kern.proc.pathname.<pid>` on FreeBSD (`KERN_PROC_PATHNAME`, which needs no procfs); never `ps -o comm` or a launcher symlink |
| I3 bytes | the SHA-256 of that image equals the SHA-256 of the `jcode` binary inside the release archive for `--expect-tag`, after the archive itself matched `SHA256SUMS` (`release_assets.py`, downloading the public asset when `--archive` is absent). With `--binary <file>` it equals the SHA-256 of that file and no archive is read: the FreeBSD drill uses it for B0, the previous build, which `fetch_baselines.py` has already verified by digest and `version --json` |
| I4 build | running that image as `version --json` with every `JCODE_RUNTIME_RELEASE_*` variable removed prints `semver` equal to the tag without `v`, and a `git_hash` equal to the registry's |
| I5 ledger | exactly one `processes/instances/*.json` has this `pid` and `version`, and a non-blocking exclusive lock on its `.lease` fails, so the image that owns the ledger is this daemon |
| I6 supervision | `jcode --socket <socket> processes list --scope all --json` answers online with a JSON object whose top-level `supervision_enabled` equals `--expect-supervision` (default `true`) |

`--census` adds one check, C1, for Ring 0. It lists processes that match the incident signatures and are not members of a live record:
- The signatures are argv containing `--remote-debugging-port`, `JCODE_RELOAD_DETACH_COMMAND`, `/.jcode/scratch` or `\.jcode\scratch`.
- On Unix it reads `ps -axo pid=,ppid=,etime=,command=` (valid in the macOS and FreeBSD `ps`; on FreeBSD orphans go to PID 1) and keeps rows whose parent is PID 1 or a user-manager subreaper (on Linux a `systemd --user` process adopts orphans, so PPID 1 alone would miss them). On Windows it reads `Get-CimInstance Win32_Process` and keeps rows whose parent PID is not alive.
- It drops every PID listed in `member_pids` of a non-terminal record in the `processes` array of `jcode processes list --scope all --json` (K50, C5).
- C1 passes when nothing is left.

The result is one JSON object per daemon, `{ tag, socket, pid, image, sha256, checks: {I1..I6, C1}, verdict }`. It carries no command lines: C1 reports counts and PIDs only.

### 4.5 The release-artifact drill (L14-03)

`process_supervision_drill.py --candidate <tag> --previous <stable tag> --out <dir>` runs in a fresh sandbox. The environment is the one `update_rehearsal.py` uses plus process overrides:
- sandbox paths: `JCODE_HOME`, `JCODE_RUNTIME_DIR`, `JCODE_INSTALL_DIR`;
- isolation flags: `JCODE_TEST_SESSION=1`, `JCODE_NO_TELEMETRY=1`, `JCODE_NO_AUTO_UPDATE=1`, `JCODE_DEBUG_CONTROL=1`;
- shortened windows: `JCODE_PROCESSES_ORPHAN_GRACE=30s`, `JCODE_PROCESSES_SCAN_INTERVAL=2s`, `JCODE_PROCESSES_TERMINATION_GRACE_MS=1000`.

Every workload is `python3 -c "import time; time.sleep(900)" DRILLTOKEN_<uuid>_<step>`, started in the background with `&` through the debug `tool:bash` command. The drill's oracle finds token processes through `ps` (Unix) or `Get-CimInstance Win32_Process` (Windows), never through jcode. That is the same principle as Q1's oracle ([13](13-production-qualification.md) section 4.3).

| Step | Action | Expected |
| --- | --- | --- |
| D0 | Download both archives, check `SHA256SUMS`, extract; scan the candidate binary for the bytes `JCODE_FAILPOINTS` | Checksums match; the scan finds nothing (the Q1 handoff, [13](13-production-qualification.md) section 7) |
| D1 | Install the previous stable with `publish-build`; `server start`; create a session; start token A in the background; destroy the session | Token A is alive with no jcode parent: the baseline leak (F01, F02) |
| D2 | Install the candidate with `publish-build`; `server reload --force` (the command `jcode update` runs, `src/cli/hot_exec.rs:523`); run L14-02 checks I1 to I6 | Identity passes. Token A is listed by `processes list --scope legacy --json` and is still alive (D13 default `notify`; discovery is phase 03 L03-11, proven by phase 12 M2). `processes reap --legacy` ends it |
| D3 | Create a session; start token B; destroy the session | Token B is gone within `termination_grace_ms + scan_interval + 5 s`; its record reads `Reaped` with `SessionEnded` |
| D4 | Set `[processes] supervision = false` in the sandbox `config.toml` (a live key, [03](03-ownership-ledger-and-supervisor.md) section 7.2). Start tokens C and D in two sessions and destroy both. Run `processes kill <C's record>`. Set `supervision = true` and run `server reload --force` | Both halves of D14 ([03](03-ownership-ledger-and-supervisor.md) section 7.3). Automatic stops are suppressed: after the destroys, C and D are alive, the audit holds `would_terminate` lines for both, and the top-level `supervision_enabled` of `processes list --json` is `false`. An explicit user stop still works: `kill` ends C with `UserCancel`. After re-enabling and the reload, D is gone and its record reads `Reaped`, so turning supervision back on lost nothing |
| D5 | Start token E with the bash tool's `lifetime: "retained"`, and token F in a live session. Downgrade by path R of R3: set the mtime of the extracted previous binary to now, install it with `publish-build`, run `server reload --force`. Return: do the same with the candidate. Then repeat the pair by path P: `touch` the previous binary, `server promote <previous>`, `server reload --force`; then `touch` the candidate, `server promote <candidate>`, `server reload --force`. Last, with the previous binary untouched and older, run `server promote <previous>` and `server reload --force` once and check that the daemon stays on the candidate (the downgrade guard; phase 12 L12-14). Phase 12 L12-14 and K50 define both paths | After each downgrade, I3 matches the previous archive, `processes/` is unchanged byte for byte, and E and F are alive. After each return, identity passes, E is `Retained` (K17 rule 3) and F is owned by its restored session. Destroying F's session ends F |
| D6 | `server stop --force --json` | `cleanup` is `daemon`; only E is alive (D6 keeps `Retained`); the drill stops E with `processes kill`, and the oracle then finds no token |

#### FreeBSD drill job (D15)

GitHub hosts no FreeBSD runner, so the seventh target runs in a VM. Job `freebsd` of `process-supervision-drill.yml` runs on `ubuntu-latest` and boots `vmactions/freebsd-vm@v1`, the ref that `freebsd-smoke.yml:50` and phases 00, 12 and 13 already use (so this phase adds no new action and pins nothing they do not). The matrix is `release: ["15.1", "14.5"]`, the releases of phase 13's `freebsd` job (K49), with `usesh: true`, `mem: 6144`, `cpu: 4`, `cache-after-prepare: true` and `timeout-minutes: 240` (a B0 cache miss builds for up to 180 minutes, as L12-18 sets). `prepare` installs `rust cmake gmake pkgconf bash git python3` and creates the user `drill` (`pw useradd drill -m`). Every drill step runs as `drill`, never as root, for the reason of phase 13 section 9.10: root never gets EPERM and reads every process, which would hide F-3 and F-5.

- **Download on the host.** The VM holds no GitHub token, so a host step runs `gh release download <candidate> -p jcode-freebsd-x86_64.tar.gz -p SHA256SUMS -D dist` before the VM starts, and the rsync sync carries `dist/` in. The drill resolves the candidate's commit with `gh api repos/<release repo>/commits/<candidate> --jq .sha` on the host and passes it in.
- **Steps.** D0 to D6 all run, unchanged. D0 also checks that the candidate binary's `version --json` `git_hash` is the short form of that commit, which is the proof that the canary FreeBSD archive was built from the exact Q1 commit (L14-14 passes `JCODE_BUILD_GIT_HASH` into the VM). On the 15.1 leg D0 runs `version --json` of the archive built on 14.5, and `uname -r` in the log reads `15.1-RELEASE`: that is the drill acceptance that the 14.5 build runs on 15.1.
- **The previous binary.** No stable release has ever carried a FreeBSD asset (section 3.1), so D1 cannot download one. The previous binary is phase 12's B0: in the VM the job runs `python3 scripts/compat/fetch_baselines.py --os freebsd --out baselines` and reads key `b0` (L12-01 and L12-18). B0 is the `314c250d67` build, the one that leaks, so D1 shows the F01 and F02 leak exactly as it does on the other targets. The host `actions/cache` key is `compat-b0-314c250d6759-x86_64-unknown-freebsd-<release>-<rustc version>`; it carries the VM release so each leg builds and restores its own B0, because a build made on 15.1 is not assumed to run on 14.5. The drill gets `--previous-binary <b0> --previous-label v1.1.0`; with it D0 does not read `SHA256SUMS` for the previous binary and identity checks use `--binary <b0> --expect-tag v1.1.0` (B0's `update_semver`). Once a stable release carries `jcode-freebsd-x86_64.tar.gz`, the host step finds it with `gh release view <previous> --json assets` and the job passes `--previous <tag>` instead, so B0 is used only while no release has the asset.
- **The oracle.** `LC_ALL=C ps -axwwo pid,ppid,lstart,command`, filtered on `DRILLTOKEN_<uuid>`. FreeBSD `ps` takes `-a -x -w` grouped, `-ww` removes the width limit and `command` last is never cut; `lstart` is strftime `%c`, which `LC_ALL=C` fixes as five fields (`Mon Dec  1 10:00:00 2026`), the form macOS prints, so one parser serves both. A token's identity is `(pid, lstart)`.
- **Measured limits (phase 13 register, no gap).** F-3 and F-1: token A of D1 is older than the new daemon's `PROC_REAP_ACQUIRE`, so it is outside that daemon's reaper subtree. D2 expects it from `processes list --scope legacy` (found by the legacy pass of phase 03 L03-11 through marker and scan) and expects `processes reap --legacy` to end it by a signal matched on identity; the expectation text of D2 is unchanged. F-4: pid reuse is guarded by `(pid, ki_start)`, as in phase 13 section 8.1b. F-2: on 14.5 `PROC_REAP_KILL` is not atomic against forks, so D3 and D6 rely on the repeat-until-empty loop, and their time bound holds because the drill workloads do not fork in a race; the race itself is phase 13's `qual_freebsd_fork_race`. The drill never crashes the daemon, never starts a setuid child and starts no browser, so F-1's crash case, F-5 and F-9 are phase 13's.

The D5 expectations are the outcomes phase 12 M1 and M3 prove on development builds. If phase 12 records a different outcome for a pre-plan daemon holding plan records, the root reconciles that row before L14-03 lands (section 11, request C3).

### 4.6 Monitoring: metrics, thresholds and responses (L14-04)

`process-supervision.sql` returns one row per `(version, os)` for the last 7 days. It counts only `process_supervision` events with `is_ci = 0` and `build_channel = 'ci_release'`. Each row has:
- `installs`: distinct telemetry ids;
- `install_days`: number of events, since there is at most one per day;
- `ks_installs`: installs with any event where `supervision_enabled = 0`;
- the sum of each of the 13 counters;
- `session_starts` and `session_crashes`, from `session_start` and `session_crash` rows with the same filters.

It never outputs a telemetry id. `check-process-supervision.mjs --version <X.Y.Z> --baseline <previous stable version> [--json]` applies the thresholds. It exits 0 when no page alert fires, 1 on a page alert, and 2 on bad input.

| Alert | Signal (per OS, 7 days) | Watch | Page | Runbook branch and response |
| --- | --- | --- | --- | --- |
| A1 Kill switch | `ks_installs / installs`; the daily event is sent even when every counter is zero (L10-14, K50), so installs with `supervision_enabled = 0` are counted | `ks_installs >= 1` | `ks_installs >= 2` and ratio > 5 % | "supervision broke something": hold promotion, open an issue, read the reports, ship a fix canary |
| A2 Escapes | `escape_detected / records_registered` | > 5 % with `escape_detected >= 10` | none (detected escapes are handled; unhandled ones are caught by A7, Ring 0 C1 and Q1's escape bars) | "Escape suspected": compare with Q1's escape-rate bars ([13](13-production-qualification.md) section 9.3: 0 missed of 10000 unstressed, at most 10 of 10000 on stressed macOS, 0 missed with a Linux cgroup leaf) and the measured rates in `report.json`; a workload that escapes in the field goes into phase 13's escape harness |
| A3 Identity lost | `identity_lost / records_registered` | > 2 % with `records_registered >= 1000` | > 10 % | "Daemon down": check crash reports and A6; repeated `Lost` means daemons die with live records |
| A4 Hot processes | `hot_notified / install_days` | > 0.5 | > 2 | "Hot process": a page means the incident class is recurring; collect `jcode processes list --json` from reporters |
| A5 Caps | `cap_refused / install_days` | > 0.2 | > 1 | "caps reached": cap refusals mean the D12 caps are too low for real work; raise the defaults in the next canary with Q1's measurement updated |
| A6 Crashes | `(session_crashes / session_starts)` for `X.Y.Z` divided by the same ratio for `--baseline` | > 1.2 | > 1.5, with `session_starts >= 200` for `X.Y.Z` | "Daemon down": hold or roll back (section 7.3) |
| A7 Session-end path | `terminated_daemon_stop / (terminated_daemon_stop + terminated_session_end)` | > 0.5 with denominator >= 100 | none | "Leaked after session end": processes are being cleaned only at daemon stop, which points at a session-end path regression (F02, F14) |
| A8 Silence | events for `X.Y.Z` | Canary: fewer than 2 installs on an OS at day 7 (blocks exit) | Stable: zero events for `X.Y.Z` on an OS 48 h after publication | "Daemon down" or a telemetry pipeline fault: run L14-02 on a Ring 0 host of that OS and `npm run health` |

Informational, never alerting: `legacy_reaped / legacy_discovered` (how many users clean up D13 leftovers), `retention_expired / retained`, `residuals_adopted / records_registered`.

The thresholds live in the checker alone. A page alert during the canary blocks P1 exit; after stable it starts the response in the runbook's "Release monitoring alerts" section.

### 4.7 Interfaces

| Interface | Shape | Consumer |
| --- | --- | --- |
| `release_assets.py` | `fetch(tag, target, dest) -> Path`, `verify_sums(archive, sums)`, `extract_binary(archive) -> Path`, `sha256(path)`; target names from `preview.yml:72-94`, plus `jcode-freebsd-x86_64` for the FreeBSD archive | L14-02, L14-03 |
| `verify_runtime_identity.py` | CLI of section 4.4; exit 0 when every requested check passes | L14-03 D2 and D5, L14-07, L14-09, support playbook |
| `process_supervision_drill.py` | CLI of section 4.5; writes `<out>/drill-<target>.json` with one entry per step | `process-supervision-drill.yml`, L14-06, L14-09 |
| `npm run process-supervision` | the dashboard rows, `--json` for machines | L14-07, L14-10 |
| `npm run process-supervision:check -- --version X.Y.Z --baseline W` | alert lines `A<n> <os> <watch or page> <value> <threshold>` | L14-07, L14-10 |

### 4.8 Release source and fork pipeline (D16)

Decision (README K50): the product ships from `SiavZ/jcode`. The owner may instead ship through upstream; that needs upstream's acceptance of the integration branch and its own release, and then `<release repo>` below is `1jehuang/jcode` and L14-13 and L14-14 reduce to their repository default.

What the baseline does, from the update path read end to end: `jcode update` and the 30-minute auto check call `fetch_latest_release_blocking`, which builds `https://api.github.com/repos/{GITHUB_REPO}/releases/latest` from the private const `GITHUB_REPO = "1jehuang/jcode"` (`update.rs:31`, `:203-210`). The stable and preview channels list `{GITHUB_REPO}/releases` (`update_stable.rs:102`, `update_preview.rs:146`), the asset is chosen by `get_asset_name()` (`jcode-update-core/src/lib.rs:141-175`) and checked against `SHA256SUMS` (`update.rs:314-344`). A fork build would therefore replace itself with an upstream build at the next check, and the plan's work would be gone.

The fix has four parts:
1. **Build-time constant.** `crates/jcode-build-meta/build.rs` emits `cargo:rustc-env=JCODE_RELEASE_REPO=<owner>/<name>`, taken from the first of: the env var `JCODE_RELEASE_REPO`; the env var `GITHUB_REPOSITORY` (set by every Actions run, so a CI release names the repository that built it); the `owner/name` parsed from `git remote get-url origin` (https and ssh forms); the literal `SiavZ/jcode`. It declares `rerun-if-env-changed` for both variables, as it does for `JCODE_BUILD_SEMVER`. `jcode-build-meta` exposes `release_repo() -> &'static str`. `JCODE_UPDATE_RELEASE_URL` stays the sandboxed test override.
2. **Updater and installers.** Every use of `GITHUB_REPO` calls `release_repo()`. The installers default to the fork and honour `JCODE_RELEASE_REPO`; they use `jcode.sh` metadata only when the user sets `JCODE_RELEASE_METADATA_BASE`, because `jcode.sh` serves upstream releases. `get_asset_name` gains the FreeBSD x86_64 arm (`jcode-freebsd-x86_64`, matched through the existing `.tar.gz` rule at `update.rs:297-311`), so a FreeBSD build can update itself.
3. **Workflows.** `release.yml` and `preview.yml` run in the fork (L14-14): both repositories pass the gate, secrets the fork lacks are optional, the Linux builds fall back to plain cargo on GitHub runners (their glibc baseline is that of `ubuntu-22.04`, which the release notes state), Windows may ship unsigned as the canary already does, and FreeBSD is required.
4. **The stable pipeline's two failures.** The version check ("Tag does not match the package version", `scripts/apply_release_recovery.py:35-38`) is fixed by L14-12: the tag must equal `Cargo.toml` at the tagged commit, and the tag SHA must equal the pushed commit (`release.yml:80`). The exact-commit CI gate (`release.yml:149-167`, `check_release_ci.py:21-26`) is fixed by L14-15: every mandatory job green on that SHA.

The preview channel reopens through L14-01 (dispatch-only, version-keyed tags) plus L14-14 (the gate and the fork-ready build).

Other places that name `1jehuang/jcode` and are not changed: the self-dev log URL and repo URL (`tool/selfdev/logs.rs:6`, `tool/selfdev/mod.rs:38`), provider setup URLs, OAuth text and the agentgrep and mermaid git dependencies. They are links and dependencies, not the release source.

## 5. Tasks and sequencing

| Task | Milestone | Files touched (budget) | Work | Acceptance check |
| --- | --- | --- | --- | --- |
| L14-01 | P1 | The prerelease files of section 4.1 (all at or under their budgets); `RELEASING.md` | Section 4.2. Remove the `push` trigger; compute the tag from `Cargo.toml` in `quiet-and-ci` and pass it as `needs.quiet-and-ci.outputs.tag` to every job that reads `JCODE_BUILD_SEMVER`; generalize the five tag patterns and the window check; rewrite the preview release notes text (`preview_release.py:98-111`) to name the canary version and say that builds from 1.1.0 on can run `jcode update --channel preview`; rewrite the `RELEASING.md` preview section and drop the stale `selfdev-linux` prerelease paragraph. | `python3 scripts/test_preview_release.py`, `python3 scripts/test_preview_release_canary.py`, `python3 scripts/test_reconcile_preview_release.py`, `python3 tests/test_preview_linux_hosted.py` and `python3 tests/test_ci_workflow_guards.py` pass. The new tests prove: `v1.3.0-preview.1` is accepted when `Cargo.toml` says `1.3.0`; `v1.3.0-preview.01`, `v1.3.0-preview.0` and a base different from `Cargo.toml` are refused; the window refuses when `refs/tags/v1.3.0` exists and allows it when only `v1.2.4` exists. `actionlint -shellcheck= .github/workflows/preview.yml` exits 0, and `grep -n "^  push:" .github/workflows/preview.yml` prints nothing. |
| L14-02 | P1 | `release_assets.py` (200), `verify_runtime_identity.py` (400), `test_verify_runtime_identity.py` (300); one line in `ci.yml` (root) | Section 4.4, with the FreeBSD I2 and the `--binary` option. | `python3 -m unittest scripts/release/test_verify_runtime_identity.py` passes. It covers: a fake daemon process whose image differs from the archive fails I3; a registry `git_hash` that differs from `version --json` fails I4; an unlocked lease fails I5; a symlinked launcher path is never used as the image; I6 reads the top-level `supervision_enabled` of a fake `processes list --json` object and fails on a mismatch with `--expect-supervision` or on a bare array; a PPID-1 process with `--remote-debugging-port` that is a record member (listed in `member_pids` inside `processes`) passes C1, and one that is not fails C1; the JSON output contains no argv; on FreeBSD (a fake `sysctl`) I2 reads `kern.proc.pathname.<pid>`, and `--binary` passes I3 for equal bytes, fails it for different bytes and reads no archive. On the audit Mac, `verify_runtime_identity.py --jcode-home ~/.jcode --expect-tag <tag of forest's build>` reports two daemons and fails I3 for the one that does not match, which reproduces the observation of section 3.2. |
| L14-03 | P1 | `process_supervision_drill.py` (495), `test_process_supervision_drill.py` (270), `.github/workflows/process-supervision-drill.yml` (200); one line in `ci.yml` (root) | Section 4.5. The workflow takes `candidate` and `previous` inputs and runs a matrix over the six runners of `preview.yml:72-94`, with `timeout-minutes: 45`, and a job `freebsd` in a FreeBSD VM on 15.1 and 14.5 (section 4.5, FreeBSD drill job; `timeout-minutes: 240`); it uploads `drill-<target>.json` and `drill-freebsd-<release>.json`. The script gains `--previous-binary <file> --previous-label <semver>`, which replaces `--previous` when the previous stable has no asset for the target. | `python3 -m unittest scripts/release/test_process_supervision_drill.py` passes with a fake `jcode` that records calls. It proves: the step order; each step's verdict parsing; D4 fails when C survives `kill`; D4 fails when D survives the re-enable; D4 fails when `supervision_enabled` of the fake list object is not `false` while off; the sandbox never names the real home. The same file proves: a FreeBSD `ps -axwwo pid,ppid,lstart,command` sample parses, a token row is matched by `(pid, lstart)`, and with `--previous-binary` D0 does not read `SHA256SUMS` for the previous binary. `actionlint` passes on the new workflow, and a guard case in `tests/test_ci_workflow_guards.py` finds `vmactions/freebsd-vm@v1`, the matrix `["15.1", "14.5"]` and `usesh: true` in job `freebsd`. On a dispatch, the `freebsd` job log shows `15.1-RELEASE` and `14.5-RELEASE`, `id -u` of the drill step is not 0, the previous binary is B0 (`version --json` `git_hash` of `314c250d67`'s short form), and the 15.1 leg ran the archive built on 14.5. A dispatch with `candidate = previous =` the current stable fails at D2, which proves that the drill detects a pre-plan candidate. |
| L14-04 | P1 | `process-supervision.sql` (120), `check-process-supervision.mjs` (220), `process-supervision-rollout.test.mjs` (300), `package.json` (+2) | Section 4.6. | `cd telemetry-worker && npm test` passes. The new test loads `schema.sql` into `node:sqlite`, inserts fixture `events` and `process_supervision_details` rows (two versions, three OSes, CI and non-CI, `release` and `ci_release`), runs the SQL and the checker, and asserts: CI and non-`ci_release` rows are excluded; each of A1 to A8 fires at its watch and page boundaries and not one unit below; the output never contains a telemetry id; every alert id appears as a heading in `../docs/PROCESS_INCIDENT_RUNBOOK.md`. `node scripts/run-dashboard.mjs process-supervision.sql` parses the file as one statement. |
| L14-05 | P1 | Patch to phase 10's `docs/PROCESS_INCIDENT_RUNBOOK.md`: sections "Release monitoring alerts" and "Support playbook" (section 9.2 and 9.3 text) | Each alert A1 to A8 gets a heading, its signal, and the decision-tree branch it enters. The playbook gets the three cases of section 9.3 and its FreeBSD case. | Phase 10's `documented_processes_commands_parse` test still passes, so every `jcode processes` line in the runbook is a valid command. The L14-04 test finds all eight alert ids. `grep -nE 'TO[D]O|TB[D]' docs/PROCESS_INCIDENT_RUNBOOK.md` prints nothing. |
| L14-06 | P1 | `implementation/ROLLOUT.md` | Canary publication. Check entry conditions 1 to 6 of section 3.4 and record the evidence. Dispatch `release.yml` in the release repository once with its dry-run input set, and record that every job passes without the secrets the fork lacks (L14-14). Dispatch `qualification.yml` on the candidate commit if Q1 ran on a different commit. Dispatch `preview.yml` with `expedite: true` on the candidate commit. Run `process-supervision-drill.yml` with the new tag and the current stable. Create the label `process-supervision` in `<release repo>`. | `gh release view vX.Y.Z-preview.N -R <release repo> --json isPrerelease,assets` shows `isPrerelease: true`, seven archives (the six hosted targets and `jcode-freebsd-x86_64.tar.gz`) and `SHA256SUMS`. The dry run of `release.yml` concluded `success`, including `build-freebsd`. All eight drill jobs pass (six hosted targets, FreeBSD 15.1 and FreeBSD 14.5), and the FreeBSD `git_hash` check of D0 matches the candidate commit, and their JSON is linked in `ROLLOUT.md`. `gh label list -R <release repo> --search process-supervision` prints the label. |
| L14-07 | P1 | `implementation/ROLLOUT.md` | Run the canary. Move Ring 0 hosts with `jcode update --channel preview`. Post the Ring 1 announcement through the preview release notes and the Discord preview announcement. Each day on each Ring 0 host, run `verify_runtime_identity.py --census --expect-tag vX.Y.Z-preview.N` and record the JSON. Run Q1's `soak.py` against the extracted canary binary for 24 h on one Ring 0 host per OS (request C2). Run `npm run process-supervision:check` daily. Triage `process-supervision` issues against the blocker classes of section 8. Record the exit decision. | The exit criteria of section 9.1 hold and are recorded with links. P1 is complete when `ROLLOUT.md` holds the signed exit decision. |
| L14-08 | P2 | `changelog/vX.Y.Z.json`, `changelog/index.json` | Write the entry of section 9.4 in the format of `changelog/README.md`. Add `X.Y.Z` to the top of `index.json`. | `python3 scripts/test_generate_release_notes.py` passes. `scripts/generate_release_notes.sh vX.Y.Z` (run after the tag exists) prints the highlight and the "Upgrading" lines of section 9.4. `python3 -c "import json;d=json.load(open('changelog/index.json'));assert d['entries'][0]['version']=='X.Y.Z'"` exits 0. |
| L14-09 | P2 | `implementation/ROLLOUT.md` | Stable promotion. Confirm P1 exit still holds. The stable commit is the canary commit plus the L14-08 commit; `git diff --name-only <canary> <stable>` lists only files under `changelog/`. Wait for exact-commit CI on the stable commit. Run `scripts/quick-release.sh --remote --source-commit <stable sha> vX.Y.Z`. Watch `release.yml` to success. Do not use `publish_linux_release_direct.sh` or `selfdev-linux.yml` for this version, because both ship Linux only (section 3.1). Run the drill on `vX.Y.Z`. Move Ring 0 hosts with `jcode update --stable` and run identity checks. | The `release.yml` run for `vX.Y.Z` concludes `success`. `gh release view vX.Y.Z --json assets` lists exactly the nine platform files of `RELEASING.md:204-214` (Linux x86_64 and aarch64, macOS aarch64 and x86_64, the Windows x86_64 and aarch64 `.exe` and `.tar.gz`, and `jcode-freebsd-x86_64.tar.gz`, which is required) plus `SHA256SUMS` and `release-provenance.json`; `python3 scripts/verify_public_release.py vX.Y.Z --repo <release repo> --sha <stable sha>` exits 0. All eight drill jobs (six hosted targets, FreeBSD 15.1 and 14.5) pass on `vX.Y.Z`. Every Ring 0 host passes I1 to I6 with `--expect-tag vX.Y.Z`. The Homebrew tap and AUR steps of `release.yml` succeeded when their credentials exist in the release repository, and are skipped, not failed, when they do not. |
| L14-10 | P2 | `implementation/ROLLOUT.md` | Run stable operations for 14 days. Run `npm run process-supervision:check -- --version X.Y.Z --baseline W` daily and apply the responses of section 4.6. Ring 0 runs census daily. Confirm the kill-switch removal release with phase 12 (section 11). | 14 daily checker outputs are recorded, and every watch or page alert has a written disposition. There is no open blocker issue. L12-17 (milestone M4) and its entry condition are copied into `ROLLOUT.md` with `X.Y.Z` filled in, word for word from phase 12 section 7.7: "release N (`X.Y.Z`) stable for at least 28 days; N+1 the first minor release after N; no open B1 or B3 blocker issue and alert A1 below its watch threshold for the last 14 days before the N+1 tag; Q1's suites minus the kill-switch cases pass on the N+1 candidate". |
| L14-12 | P1 | `Cargo.toml`, `Cargo.lock` | Version bump (section 4.8). Read the newest stable release of `<release repo>` (`gh release list -R <release repo> --exclude-pre-releases -L 1`), take the next minor version `X.Y.Z`, set `[package] version` in `Cargo.toml` and update the root package entry of `Cargo.lock` (`cargo update -w --offline` or the workspace build, which rewrites only that entry). The commit changes only these two files and `changelog/` is untouched until L14-08. It lands before the Q1 candidate commit is chosen. If Q1 already ran on an older commit, L14-06 re-dispatches `qualification.yml` on the commit that contains it. | `python3 -c "import tomllib,sys;assert tomllib.load(open('Cargo.toml','rb'))['package']['version']==sys.argv[1]" X.Y.Z` exits 0; `git diff --name-only <parent> HEAD` lists only `Cargo.toml` and `Cargo.lock`; `cargo metadata --locked --format-version 1 >/dev/null` exits 0; the L14-01 test that computes the canary tag from the real `Cargo.toml` asserts the base is `X.Y.Z` and not `1.1.0`. |
| L14-13 | P1 | The update, installer and asset files of section 4.1 (`jcode-build-meta`, `jcode-app-core` update modules and tests, `jcode-update-core`, `install.sh`, `install.ps1`, `test_install_release_repo.sh`; one line in `ci.yml` through root) | D16 release source (section 4.8). `build.rs` emits `JCODE_RELEASE_REPO`; `release_repo()` replaces every use of `GITHUB_REPO`; the installers take the repository from `JCODE_RELEASE_REPO` and default to `SiavZ/jcode`, and use `https://jcode.sh/releases` metadata only when the user sets `JCODE_RELEASE_METADATA_BASE`; `get_asset_name` gains the FreeBSD x86_64 arm and the installer maps FreeBSD x86_64 to `jcode-freebsd-x86_64`. | `cargo test -p jcode-build-meta release_repo` passes: the env override wins, then `GITHUB_REPOSITORY`, then an `origin` URL in https and in ssh form, then the fallback `SiavZ/jcode`. `cargo test -p jcode-app-core update` and `cargo test -p jcode-update-core` pass with the tests that named the repo string rewritten to use `release_repo()` (`update_preview_tests.rs:6`, `update_stable_tests.rs:7-27`) and a FreeBSD asset-name case. `git grep -n 'GITHUB_REPO' -- crates src` prints nothing. `bash scripts/test_install_release_repo.sh` passes: with `JCODE_RELEASE_REPO=example/none` and a stub `curl` on `PATH`, every recorded request names `example/none`, and none names `1jehuang` or `jcode.sh`. A binary built with `GITHUB_REPOSITORY=SiavZ/jcode` and run against a local server through `JCODE_UPDATE_RELEASE_URL` (sandboxed `JCODE_HOME`) asks for a release listing of `SiavZ/jcode` in its stable and preview fallbacks (the existing `update_rehearsal.py` flow). |
| L14-14 | P1 | `.github/workflows/release.yml`, `.github/workflows/preview.yml`, `scripts/preview_release.py` (the `REPOSITORY` fallback and `ASSETS`), `scripts/test_preview_release.py`, `tests/test_ci_workflow_guards.py`, `RELEASING.md` | Fork-ready workflows (section 4.8). (1) The repository gates (`release.yml:65`, `preview.yml:41`, `:231`) accept `SiavZ/jcode` and `1jehuang/jcode`. (2) Steps that use `DEPLOY_KEY` run only when it is set. (3) Without `JUSTRUST_API_KEY`, the Linux builds in both workflows run `cargo build --release --locked` on `ubuntu-22.04` and `ubuntu-22.04-arm`. (4) Windows signing steps use the documented `WINDOWS_SIGNING_REQUIRED=false` path when the Azure secrets are absent, and the release notes say the Windows binaries are unsigned. (5) `build-freebsd` loses `continue-on-error`, joins the `release` job's `needs`, and the `--allow-missing freebsd-x86_64` branch and the "async" comment go; a failed FreeBSD job is rerun with `gh run rerun --failed`, because the release stays a draft until all nine files exist. (6) Homebrew, AUR and Discord steps stay gated on their credentials and on `1jehuang/jcode`. (7) `RELEASING.md` names the release repository instead of "the canonical `1jehuang/jcode`", states the nine required files with FreeBSD required, and keeps the Windows-signing and Homebrew text as conditions. (8) `preview.yml` gains job `build-freebsd` (`needs: quiet-and-ci`, `runs-on: ubuntu-latest`, `timeout-minutes: 180`, no `continue-on-error`) with the recipe of `release.yml:803-856` (`vmactions/freebsd-vm@v1`, `usesh: true`, `mem: 6144`, `cpu: 4`, the same `prepare`, `JCODE_BUILD_SEMVER` from `needs.quiet-and-ci.outputs.tag`), built from `github.sha` and uploaded as `preview-jcode-freebsd-x86_64`; `publish.needs` gains `build-freebsd`; `ASSETS` in `preview_release.py` gains `jcode-freebsd-x86_64.tar.gz` and the inventory message says seven assets. (9) Both FreeBSD jobs use `release: "14.5"`, the oldest supported release (phase 13 and K49 support 15.1 and 14.5), so one archive runs on both; FreeBSD runs binaries built on an older release, and the drill's 15.1 leg proves it (section 4.5). `release.yml:803` changes from `"15.1"`. (10) Both jobs pass the commit into the VM, because the VM sync omits `.git` and `build.rs` would record `unknown`: a host step sets `JCODE_BUILD_GIT_HASH` (`git rev-parse --short HEAD`), `JCODE_BUILD_GIT_DATE` (`git log -1 --format=%ci`) and `JCODE_BUILD_GIT_DIRTY=false`, the VM script exports them, and after the build the job fails unless `jcode version --json` shows that `git_hash`. | `actionlint -shellcheck= .github/workflows/release.yml .github/workflows/preview.yml` exits 0. `python3 tests/test_ci_workflow_guards.py` passes with new cases: both repositories pass the gate and a third does not; `build-freebsd` has no `continue-on-error` and is in `release.needs`; `grep -n 'allow-missing freebsd' .github/workflows/release.yml` prints nothing; no job fails when `DEPLOY_KEY` and `JUSTRUST_API_KEY` are empty (the guard test reads the `if:` conditions). `python3 scripts/test_preview_release.py` passes with `REPOSITORY` defaulting to the fork. `python3 scripts/test_preview_release.py` also passes with new cases: six archives plus `jcode-freebsd-x86_64.tar.gz` is accepted, the six without it is refused, and an eighth name is refused. The guard test finds `build-freebsd` in `publish.needs` of `preview.yml`, no `continue-on-error` on it, `release: "14.5"` and `JCODE_BUILD_GIT_HASH` in both workflows. In a dispatch of `preview.yml` the FreeBSD job log shows `14.5-RELEASE` and a `git_hash` equal to `github.sha` shortened. The real proof is the dry run of L14-06. |
| L14-15 | P1 | none in this repository unless a fix is needed; `implementation/ROLLOUT.md` | Exact-commit CI green in `<release repo>` (the stable pipeline's second failure, section 3.1). On the candidate commit run `python3 scripts/check_release_ci.py <sha> --repo <release repo> --timeout 0` and read each failing mandatory job with `gh run view <run> -R <release repo> --log-failed`. First restore run creation: the fork has created no run since 2026-10-08 (section 3.1). Check the owner account's Actions and billing state and the repository's Actions settings, fix the cause, then dispatch `ci.yml` on `master` once with `gh workflow run ci.yml -R <release repo> --ref master`. Then fix each failing job at its cause through the normal PR gate. The known causes are:<br>- `Quality Guardrails`: the size ratchet (6 new oversized files and 22 that grew on 2026-12-01). Split each file by phase 00's extraction rule, with headers. Never run `check_code_size_budget.py --update` to admit new debt; run it only after a split shrinks a file.<br>- `Build & Test (ubuntu-latest)`: `test_mouse_scroll_events_are_classified_as_scroll_only` (run 37348056079). Reproduce it on Linux and fix the cause; don't mark it ignored.<br>Upstream's macOS failure on `v1.2.0` is not evidence about the fork. Never edit `MANDATORY_JOBS` to pass. | A push to `master` creates a `ci.yml` run for the pushed SHA (`gh run list -R <release repo> --workflow ci.yml --event push -L 1 --json headSha`). `python3 scripts/check_code_size_budget.py` exits 0 on the candidate. `check_release_ci.py <sha> --repo <release repo> --timeout 0` exits 0 on the candidate commit and on the later stable commit, and `gh run list -R <release repo> --workflow ci.yml --branch master -L 1 --json conclusion` prints `success`. |
| L14-11 | P2 | `implementation/INCIDENT_CLOSURE.md`; `implementation/STATE.md` (through phase 00) | Write the closure record (section 9.5). Clean up worktrees and branches (section 9.6). Record the P1 and P2 outputs in `milestone-graph.json` through the root. | `for i in $(seq -w 1 44); do grep -q "^| F$i |.*| closed |" docs/audits/leftoversissue/implementation/INCIDENT_CLOSURE.md \|\| echo "F$i"; done` prints nothing. The section 9.6 commands print nothing. The `git worktree list` output is pasted into `STATE.md`. |

Order: L14-01 to L14-05 and L14-12 to L14-15 run in parallel as soon as Q1's artifacts exist on master, except that L14-14 follows L14-01 (both edit `preview.yml`), and L14-12 and L14-15 should land before Q1 picks its candidate commit. L14-06 waits for all nine and for the entry conditions. L14-07 follows L14-06 and completes P1. L14-08 starts during the canary window. L14-09 follows P1 and L14-08. L14-10 follows L14-09. L14-11 closes P2. Any fix during the canary lands on master through the normal gate and produces a new canary `vX.Y.Z-preview.N+1` through L14-06, which restarts the 7-day window.

## 6. Parallel lanes, dependencies and locks

| Lane | Tasks | Exclusive files |
| --- | --- | --- |
| Channel | L14-01, then L14-14 | the prerelease scripts and tests, `preview.yml`, `release.yml`, the `RELEASING.md` preview and release sections |
| Source | L14-12, L14-13, L14-15 | `Cargo.toml`, `Cargo.lock`, the build-meta, update and installer files of L14-13 |
| Verification | L14-02, L14-03 | `scripts/release/**`, `process-supervision-drill.yml` |
| Telemetry | L14-04 | the three new telemetry files and the two `package.json` lines |
| Docs | L14-05, L14-08 | the runbook patch (phase 10 integrates), `changelog/` |
| Release owner | L14-06, L14-07, L14-09 to L14-11 | `implementation/ROLLOUT.md`, `INCIDENT_CLOSURE.md`; the only person who dispatches workflows, pushes tags or deploys the worker |

Locks:
- `ci.yml`, `architecture/*.json` and `STATE.md` changes go through root (phase 00 section 6).
- `docs/PROCESS_INCIDENT_RUNBOOK.md` belongs to phase 10; L14-05 is a patch.
- The telemetry worker deployment is serialized with any other worker deploy; the release owner checks `npx wrangler deployments list` before deploying.
- No other release of `<release repo>` may be tagged between the canary and the stable tag. A different release would change the A6 baseline and could move `releases/latest` away from `vX.Y.Z`.

## 7. Configuration, migration, rollback and data scope

### 7.1 Configuration

No new `[processes]` key. The drill uses existing `JCODE_PROCESSES_*` overrides (README section 3.4). Canary participation uses the existing `[features] update_channel` key and `JCODE_UPDATE_CHANNEL` (`crates/jcode-config-types/src/lib.rs:1244-1245`, `crates/jcode-base/src/config/env_overrides.rs:412-416`, INFERRED from research p14).

### 7.2 Migration

- Users: every start of `X.Y.Z`, the first one included, runs legacy discovery (phase 03 L03-11) and shows one notice (phase 10 L10-12). Nothing is killed by default (D13). Phase 12 M2 proves this on upgraded installs; drill step D2 replays it on the artifacts.
- Telemetry: migration `0033` only adds a table. It is applied before the canary (entry condition 5).
- Release tooling: the preview tag pattern widens. Old `v1.0.0-preview.N` releases still satisfy it, so `preview-recovery.yml` keeps working on them.

### 7.3 Rollback levers

| Lever | Scope | How | Proven by |
| --- | --- | --- | --- |
| R1 Kill switch (D14) | one user | `[processes] supervision = false` or `JCODE_PROCESSES_SUPERVISION=false`. Automatic terminates become `would_terminate` audit lines. An explicit user stop (`bg cancel`, `/processes`, `jcode processes kill`, all `UserCancel`) still terminates. The ledger keeps being written, so setting it back to `true` loses nothing | phase 12 M3; drill D4 |
| R2 Fleet rollback | everyone on stable | A patch release `vX.Y.(Z+1)` whose only source change sets the default of `supervision` to `false`, cut with `quick-release.sh --remote --source-commit`. The release notes tell users how to turn supervision back on. A newer version is the only rollback the updater delivers (section 2, limits) | Drill D4 on the patch artifacts before tagging |
| R3 Downgrade | one user | Path R: the installer with `--version <previous tag>` (fresh files), then `jcode server reload --force`. Path P: `jcode server promote <previous version>` then `jcode server reload --force`, which downgrades only when the previous binary file is not older than the running one (a fresh install or a touched file); otherwise the downgrade guard keeps the current build | phase 12 M1 and L12-14; drill D5 |
| R4 Canary withdrawal | canary participants | Publish `vX.Y.Z-preview.N+1` with the fix, or tell participants to run `jcode update --stable`. A broken prerelease is never deleted: deleting a tag that clients already installed breaks their `SHA256SUMS` lookups | L14-06 rerun |

R2 is used only for a page alert that the runbook marks fleet-wide (A1 or A6). Every other alert uses R1 for the affected users and a fix canary.

### 7.4 Data scope

- Telemetry: the dashboard and checker read aggregates only and never print telemetry ids. Ring 0 hosts are not identified in telemetry. Their evidence is local JSON in `ROLLOUT.md`, which holds hashes, versions, PIDs and counts, never command lines or paths under a user's home.
- Support evidence: section 9.3 asks users to review audit lines before attaching them. Audit lines carry the redacted `command_summary` ([03](03-ownership-ledger-and-supervisor.md) lines 75 and 365) and a `cwd`.
- The drill and the identity tests touch only their sandbox and runner temp directories.

## 8. Failures, races, cancellation and security

- **Wrong daemon measured.** Several daemons can share one home (F39; two on the audit Mac today). The verifier checks every registry entry and names the socket, and Ring 0 records all of them. A host passes only when every daemon serving sessions passes.
- **Stale registry.** An exec reload keeps the PID and rewrites the image. I2 and I3 read the live image, so a registry row written before an exec cannot pass for the new build. A registry row whose PID is dead fails I1.
- **Spoofed identity.** I4 strips `JCODE_RUNTIME_RELEASE_*` and I3 compares bytes, so a wrapper override cannot fake the version.
- **Drill leftovers.** The drill kills every `DRILLTOKEN_<uuid>` process it can still see in a `finally` block, through the OS, and then deletes the sandbox. The workflow runs on ephemeral runners.
- **Release race.** `preview_release.py` already refuses a moved master or a changed tag during staging (`scripts/preview_release.py:85-130`). `quick-release.sh --source-commit` refuses a commit that is not the pinned one. The lock in section 6 prevents a different tag between canary and stable.
- **Telemetry blind spots.** Opt-outs and offline hosts are not counted. Ring 0 C1, Q1's soak and issue reports cover what telemetry cannot see. An A8 page after stable is treated as an outage until L14-02 proves the daemons are current.
- **Blocker classes for issues labelled `process-supervision`.**
  - B1, false kill: a process was terminated that D2, D3 or D4 say must live. Examples are a process of a live session, a retained process before its TTL, or a `user-handoff` process (K23).
  - B2, leak: an owned process is alive after its session ended and the grace period passed. It is not retained, is not the documented macOS double-fork residual (D10), and is not a FreeBSD descendant of a crashed daemon before the next start has found it (F-1 of phase 13's register).
  - B3, hang or data loss: hang or data loss in daemon stop, reload or session end.
  - During the canary, a confirmed B1 or B3 stops it at once: the reporter uses R1 and the fix ships as a new canary. A confirmed B2 blocks promotion until it is fixed and Q1's harness covers it.
  - After stable, B1 or B3 at the scale of A1 triggers R2.
- **Spawn after session end (K46).** A turn that outlives its session gets `OwnerEnded` on spawn. A user can see this as "my command was refused", which is expected and is not a B1. The playbook explains it.
- **Security.** The workflows use only `GITHUB_TOKEN` with the permissions `preview.yml` already has. The worker deploy uses the existing maintainer Wrangler credentials, never CI secrets. No new secret is added.

## 9. Surface contracts and acceptance

### 9.1 Canary exit criteria (P1)

All must hold at the decision, for the current canary `vX.Y.Z-preview.N`:
1. At least 7 days since publication, and every Ring 0 host ran it as a daily driver for at least 5 of them.
2. Every Ring 0 daily record passes I1 to I6 and C1.
3. Q1's `soak.py`, driven by `scripted_provider.py`, passed 24 h on one Ring 0 host per OS against the canary binary, with Q1's soak bars ([13](13-production-qualification.md) section 9.5): zero settled-unowned token processes at every checkpoint (oracle of section 4.3), zero client disconnects from the stray-line budget, daemon RSS at the end at most the 1-hour RSS plus 64 MiB, descriptors within section 9.2, and the legacy notice shown once per start with no legacy process killed before stage 5.
4. All eight drill jobs passed on the canary artifacts: the six hosted targets, and FreeBSD 15.1 and 14.5 (the 15.1 leg runs the archive built on 14.5).
5. Coverage: at least 2 installs per OS and 30 install-days in total in the dashboard.
6. No page alert in the last 7 days. Every watch alert has a written disposition in `ROLLOUT.md`.
7. No open B1, B2 or B3 issue.
8. The Q1 report still passes `qualify.py gate` with the defaults the canary ships, and no default was changed during the canary without a new Q1 measurement.

### 9.2 Stable promotion criteria (P2) and monitoring

- **Promotion:** all of 9.1 hold on the day of tagging; the stable source equals the canary source except `changelog/`; `release.yml` succeeds on every required platform; the drill passes on the stable artifacts; and Ring 0 passes identity on `vX.Y.Z`.
- **Monitoring:** the 14-day window of L14-10 with the alert table of section 4.6.
- **The runbook's "Release monitoring alerts" section** (L14-05) has one heading per alert, `A1` to `A8`. Each heading holds the signal, the threshold, the first command to run, and the decision-tree branch of phase 10's runbook:
  - A1 enters "supervision broke something" (a branch phase 10 L10-15 adds, K50);
  - A2 enters "escape suspected";
  - A3 and A6 enter "daemon down";
  - A4 enters "hot process";
  - A5 enters "caps reached" (a branch phase 10 L10-15 adds, K50);
  - A7 enters "leaked after session end";
  - A8 enters "daemon down".
- **First command for A3, A6 and A8:** `jcode processes list --scope all --json` (an object: `supervision_enabled`, `lineage`, `processes`) on a Ring 0 host of the alerting OS, then `verify_runtime_identity.py`.

### 9.3 Support playbook (runbook section, L14-05)

| Report | Diagnose | Answer |
| --- | --- | --- |
| "My dev server was killed" | `jcode processes show <id> --json` or the audit history gives the reason. `SessionEnded` means its session ended (D2). `RetentionExpired` means the TTL passed (D4). `HotProcess` means `hot_action = "terminate"` was configured (D12). `UserCancel` means someone stopped it. | Keep it past the session with `bg retain <task> [ttl]`, the bash tool's `lifetime: "retained"`, or `r` in `/processes`. TTL defaults are 24 h, maximum 7 days, configurable. If the reason does not match what happened, it is a B1: ask for the evidence bundle below. |
| "A process leaked" | `jcode processes list --scope all --json` shows whether jcode owns it and in which state. `Legacy` means a pre-upgrade leftover: `jcode processes reap --legacy`. `OrphanPending` means a crashed daemon's session can still be resumed within `orphan_grace`. Not listed: check whether it was started outside jcode or by a `user-handoff` launch (K23). | Evidence bundle: `jcode version --json`; `verify_runtime_identity.py --json`; `jcode processes list --scope all --json`; the audit day files `$JCODE_HOME/processes/audit/<yyyy-mm-dd>.jsonl` for the day (kept 14 days) after the reporter has read them, since they contain redacted command summaries and working directories; and `ps -o pid,ppid,lstart,command -p <pid>` for the process. A confirmed case is a B2. |
| "Supervision broke something" | The reporter's description, plus the evidence bundle. A command refused with `OwnerEnded` came from a turn that outlived its session (K46), which is expected. A refusal with `CapExceeded` names the cap (D12). | Immediate relief: `[processes] supervision = false` (R1). Automatic stops then stop, but `jcode processes kill`, `/processes` and `bg cancel` still stop what the user asks. Ask them to turn it back on once a fix ships; nothing is lost while it is off. Label the issue as B1 or B3. |

FreeBSD case (D15). Phase 13's register rows F-1 to F-9 are the answers; this row is the lookup.

| Report | Diagnose | Answer |
| --- | --- | --- |
| "On FreeBSD a process stayed after a crash" or "a browser will not start" | `uname -r` (supported: 15.1 and 14.5, the matrix of phase 13's `freebsd` job and K49; 14.4 is not supported, its end of life is 2026-12-31 per `research/06-freebsd.md:152`, and the list is updated from that file when 15.2 or 14.6 ships), then `jcode processes list --scope all --json`. After a daemon crash, descendants sit under pid 1 until the next start finds them (F-1); `ps -axo pid,ppid,lstart,command` shows them. Records marked `Degraded` or `Unattributed` name a child that changed uid or hides its environment (F-3, F-5). A browser that exits at once needs `sysctl kern.ipc.shm_allow_removed=1` (F-9). | Start the daemon: it finds the leftovers by ledger, marker and scan, and ends them after `orphan_grace`. For `Unattributed` members stop the owning process by hand. For the browser run `sysctl kern.ipc.shm_allow_removed=1`, and add `kern.ipc.shm_allow_removed=1` to `/etc/sysctl.conf` to keep it. A leak on 14.5 (or on an unsupported 14.4 or 15.0 host) that a second `jcode processes kill <id>` ends is the non-atomic `PROC_REAP_KILL` of F-2, not a B2. |

### 9.4 User communication

- **Changelog `vX.Y.Z.json`:**
  - `title` "Processes stop with their session".
  - `highlights` opens with phase 10's text (L10-15): "Processes started by agents now stop when their session ends; see and keep them with /processes or jcode processes". It adds "jcode now provides a session-owned headless browser with a CDP endpoint, so agents no longer launch their own Chrome".
  - `improvements` names `bg retain`, retention TTLs, CPU-hot notifications, caps and port display.
  - `fixes` names the incident classes in user terms: background `&` commands outliving their session; servers and browsers left running after the daemon stopped or crashed.
  - A final `improvements` item reads: "Upgrading: when it starts, jcode lists processes that older versions left running as legacy, and never stops them on its own; review them with /processes or stop them with jcode processes reap --legacy. To turn supervision off, set processes.supervision = false."
- **Release notes:** rendered from the JSON by `generate_release_notes.sh`. The FreeBSD limits of section 2 are one line in `improvements` that names F-1 to F-9 of phase 13's register in user terms, for example "on FreeBSD a crashed daemon leaves its processes running until the next start finds and ends them". A "Known limits" line in `improvements` names each entry of Q1's residual-risk register ([13](13-production-qualification.md) section 11.3) in user terms, for example "on macOS a process that double-forks outside the scratch directory and carries no jcode marker can escape cleanup".
- **In-app:** phase 10's once-per-start `LegacyDiscovered` notice and the `/processes` command. The TUI Updates box shows commit subjects, so the subject of the L14-08 commit is "Process supervision: processes stop with their session; see /processes".
- **Announcements:** Discord is automatic from `discord-release.yml`. The canary announcement is the preview release notes (L14-01 text) plus one post in the same channel.

### 9.5 Incident closure record (L14-11)

`implementation/INCIDENT_CLOSURE.md` has:
- the incident summary (README section 1);
- the stable version `X.Y.Z` with its commit and `release.yml` run;
- the canary tags and their drill runs;
- the Q1 report link.

It then has one row per finding, `| F<nn> | <finding title> | <owner milestone> | <Q1 check name from traceability.json> | <stable version> | closed |`, 44 rows. A finding is `closed` only when its Q1 trace passed on every OS it applies to and no open blocker issue names it. The record also lists the measured residual risks from Q1 (macOS unmarked double fork, macOS PID-reuse window, Windows processes created outside the job) as accepted limits, not as closed findings.

### 9.6 Worktree and branch cleanup

The rule for the implementing team, applied at P2 close and checked by L14-11:
- Every worktree created for this plan lives under its session scratchpad.
- Once its PR is merged, it is removed with `git worktree remove <path>`, its local branch is deleted, `git worktree prune` runs, and the main checkout fast-forwards to the merged trunk.
- A worktree with uncommitted or unmerged work is never force-removed. It is pushed to its branch, or reported in `STATE.md` "Still open".
- Branches listed in `STATE.md` "Current work and ownership" and "Repository integration" are deleted locally and on the remote once merged.

Acceptance, run in the main checkout. Each loop prints nothing:
- `for b in <branches from STATE.md>; do git branch --list "$b"; done`
- `for b in <branches from STATE.md>; do git ls-remote --heads origin "$b"; done`
- `git worktree list | grep -F -f <(printf '%s\n' <branches from STATE.md>)`

The full `git worktree list` output is pasted into `STATE.md`.

### 9.7 Per-surface acceptance

| Surface | Contract | Proof |
| --- | --- | --- |
| macOS (arm64, x86_64), Linux (x86_64, aarch64), Windows (x86_64, aarch64) | Drill D0 to D6 on canary and stable artifacts | L14-03, L14-06, L14-09 |
| FreeBSD x86_64 (15.1 and 14.5, D15) | Canary and stable archives built on 14.5 in a VM (L14-14); drill D0 to D6 in a FreeBSD VM as a non-root user, previous binary B0 until a release carries the asset, limits F-1 to F-4 recorded as measured rows; the 15.1 leg runs the 14.5 build | L14-03, L14-06, L14-09, L14-14 |
| CLI | `jcode update --channel preview` and `--stable` move Ring 0 hosts; `jcode processes` commands in the runbook parse | L14-07, L14-09, L14-05 |
| TUI | The legacy notice and `/processes` are reached from the release notes text; no new TUI surface | phase 10 U2, U3 |
| SDK | The TypeScript SDK preview publication follows `preview.yml`'s existing `publish-sdk` job unchanged | L14-06 |
| Telemetry | Counters only, aggregates only | L14-04 |

## 10. Header policy and extraction ledger

New Python, JavaScript, workflow and SQL files carry the version-1 header in their comment syntax: `#` for Python and workflow YAML, `//` for JavaScript and `.mjs`, `--` for `.sql` (`render_headers.py` writes the syntax of each language, phase 00 L00-12, which lists SQL). `scripts/architecture/headers.py:23-26` maps `#` and `//` markers by language. Headers are rendered by `scripts/architecture/render_headers.py` from records in `architecture/process-supervision-ownership.json`, owner `phase14-rollout-operations`. Data and docs files (`.json`, `.md`) get ownership records only.

| Existing file | Lines | Decision | Owner |
| --- | ---: | --- | --- |
| `scripts/test_preview_release.py` | 606 | Bounded exception. About 12 lines of expectations change, because `require_preview_window` takes the tag and the tag pattern widens. All new tests go to `test_preview_release_canary.py`. Reason: one test module per publication script. Re-review trigger: the next new behavior in `preview_release.py`. | existing record owner, decision through phase 00 G2 |
| `.github/workflows/release.yml` | over 1200 | Bounded exception. About 40 lines change (the repository gate, the secret fallbacks, FreeBSD made required), all in existing jobs. Reason: one workflow per release. Re-review trigger: the next new job. Decision through phase 00 G2. | existing record owner |
| `telemetry-worker/src/worker.js` | 2506 | Not touched by this phase (phase 10 L10-14 owns its change). | telemetry owner |
| `RELEASING.md`, `docs/PROCESS_INCIDENT_RUNBOOK.md`, `changelog/*` | docs | Documentation; no extraction decision. | existing, phase 10, release owner |

Files under 500 lines that this phase changes get a header and a record if they lack one: `preview.yml` (282), `preview_release.py` (152), `reconcile_preview_release.py` (86), `verify_preview_arm_runtime.py` (55), `build_preview_linux_hosted.sh` (136), `test_reconcile_preview_release.py` (156), `tests/test_preview_linux_hosted.py` (278). `python3 -m scripts.architecture.check --changed-from <base>` passes for the touched scope.

## 11. Handoffs and completion gates

Completion gates:
- **P1** is done when L14-01 to L14-07 and L14-12 to L14-15 pass and `ROLLOUT.md` records the canary exit decision with the evidence of section 9.1, including the FreeBSD archive in the canary and the FreeBSD drill legs on 15.1 and 14.5.
- **P2** is done when L14-08 to L14-11 pass: `vX.Y.Z` is published on every platform `release.yml` requires, 14 days of monitoring are recorded, the kill-switch removal release is scheduled, the closure record lists F01 to F44 as closed, and the cleanup checks print nothing.

Milestone outputs to record in `milestone-graph.json`:
- P1 and P2 outputs: the P1 and P2 items of this file's header Produces list, which are the single source (K51, phase 11 L11-16).

Deliverables this phase needs from sibling phases. README K50 accepted C1, C2 and C4 and amended C3, C5 and C6 as written here; C7 is settled by K49 and phase 12 L12-18:

| ID | From | Exact deliverable |
| --- | --- | --- |
| C1 | phase 10 L10-14 through F1 | The `process_supervision` payload also carries the shared envelope fields `build_channel` and `is_ci` from `telemetry_envelope()` (`crates/jcode-telemetry-core/src/lib.rs:719-728`), and the daemon sends the event every 24 hours even when every counter is zero, so A1 and A8 count installs with supervision off. Without the envelope fields the dashboard cannot exclude CI drills and source builds. Accepted. |
| C2 | Q1, L13-24 | `scripts/qualification/soak.py` accepts `--binary <path>` and `--hours <n>` and runs against a sandbox home with a release binary. The canary has no `qualification` feature (L13-01), so the `qualify.py signals` bar, which reads the qualification signal log, is reported as `not_applicable` on such a run and every other bar of section 9.5 applies unchanged. Accepted. |
| C3 | phase 12 M1 and M3 | Phase 12 L12-14 proves both downgrade paths and records the outcome for a session-owned and a retained process across downgrade and re-upgrade, so that drill step D5 asserts the same outcome: path R (reinstall the previous release with fresh files, then `jcode server reload --force`) and path P (`jcode server promote <previous>`, `src/cli/args.rs:863-891`, then `reload --force`, which downgrades only when the previous binary file is not older than the running one, because `reload_exec_target` refuses a strictly older candidate, `reload_exec_target.rs:37-111`). Amended: the sequence phase 14 first proposed does not downgrade on its own. |
| C4 | phase 12 | The kill-switch removal task is L12-17 on milestone M4 (after P2). Its entry condition is phase 12 section 7.7, identical to this phase's proposal: release N (`X.Y.Z`) stable for at least 28 days; N+1 the first minor release after N; no open B1 or B3 blocker issue and A1 below its watch threshold for the last 14 days before the N+1 tag; Q1's suites minus the kill-switch cases pass on the N+1 candidate. L14-10 copies it. Accepted. |
| C5 | phase 11 F1 | The frozen `OwnedProcessSummary` exposes member PIDs as `member_pids` (every live member PID, at most 1024; `members_preview` holds only 16), so that census check C1 can exclude record members without a second request per record. Amended: phases 03, 10 and 11 carry the field. |
| C6 | phase 10 L10-15 | `docs/PROCESS_INCIDENT_RUNBOOK.md` keeps its decision-tree branch names ("hot process", "leaked after session end", "legacy orphans", "retained past need", "escape suspected", "daemon down") and adds two: "supervision broke something" (A1) and "caps reached" (A5), because the alert headings link to them. The "Support playbook" section is added by L14-05. Amended. |
| C7 | phase 12 L12-18 | The FreeBSD build of B0 passes `JCODE_BUILD_GIT_HASH` (the short form of `314c250d67`), `JCODE_BUILD_GIT_DATE` and `JCODE_BUILD_GIT_DIRTY=false` into the VM, as L14-14 does for the release and canary builds, because the VM sync omits `.git` and `build.rs` would record `unknown`; otherwise the `git_hash` check of `fetch_baselines.py` cannot pass for B0. Phase 14's drill reads B0 through `fetch_baselines.py --os freebsd --out <dir>` (key `b0`). Accepted: phase 12 L12-18 passes the three variables and checks the reported hash. |

Handoffs out:
- To phase 13: the drill repeats the L13-01 failpoint byte check on the shipped binaries (step D0).
- To phase 12: the drill replays M1, M2 and M3 outcomes on release artifacts (D2, D4, D5). On FreeBSD it uses phase 12's B0 as the previous binary (C7).
- To phase 00 root: two `ci.yml` lines for the new unit tests, the new workflow file, ownership records, and the `test_preview_release.py` extraction decision.

README contract findings for the root, all settled by README K50:
1. **Releases came only from upstream (settled, D16).** README section 1 calls `314c250d67` the "master" baseline. It is master of the fork `SiavZ/jcode`, and at the baseline every publishing workflow runs only in `1jehuang/jcode` and `jcode update` fetches upstream releases. D16 makes the fork the release source by default: L14-13 makes the release repository a build-time constant, L14-14 lets the fork's workflows publish, and there is no upstream-integration step. The owner's alternative is to ship through upstream, which needs upstream's acceptance of the integration branch and its own release.
2. **The automatic prerelease channel is closed.** README section 4 assumes a canary path. Automatic preview publication ended at `v1.0.0` by design, and every `preview.yml` run now fails. P1 has to reopen it (L14-01).
3. **Stable releases fail today (settled).** The stable `release.yml` has failed for every tag since `v1.0.3` (upstream runs 46430086114 and 46397007166), and recent stable versions shipped Linux only. The causes are a `Cargo.toml` version that differs from the tag (L14-12) and exact-commit CI that is not green (L14-15). FreeBSD becomes a required asset (L14-14). P2 does not use the direct Linux script.
4. **FreeBSD (settled, D15 and D16).** FreeBSD is a supported OS and a required stable asset. L14-14 makes `release.yml` require it and L14-13 lets the updater select it. Phase 13 qualifies supervision on it and states its measured limits, and the release notes repeat them. The canary carries a FreeBSD archive (L14-14), the drill runs it in a VM on 15.1 and 14.5 (L14-03), and the previous binary is B0 while no release carries a FreeBSD asset (request C7).
5. **The `canary` channel in AGENTS.md is stale (settled).** AGENTS.md:74 says `~/.jcode/builds/canary/jcode` exists for canary flows. Only a debug command creates it (`update_canary_symlink`, `crates/jcode-build-support/src/lib.rs:995-999`, called from `server/debug_command_exec.rs:687`), and the audit Mac's build store has no `canary` directory. The self-dev "canary" is a manifest field (`crates/jcode-build-support/src/lib.rs:65-84`), not a release channel. Phase 10 L10-15 corrects the line.
