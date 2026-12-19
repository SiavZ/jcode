# Phase 08: Scratch isolation and retention

Execution mode: parallel.
Depends on: O1 (ledger record schema) and O5 (`[processes]` config with `scratch_per_session` and `scratch_retention`) for D1; D1, O2 (ledger read API) and X2 (process snapshot with argv and cwd) for D2; D2 for D3 ([milestone-graph.json](milestone-graph.json), README section 9.6).
Produces:
- D1: per-session scratch directory handed to every tool child as `JCODE_SCRATCH_DIR` (and `TMPDIR` on Unix), with every consumer moved to it.
- D2: a ledger-aware, cross-platform prune that never deletes an entry under a live process, a live session, a live Chromium profile lock or a `KEEP` file, and that lets no lock or record without a live holder pin an entry past `scratch_retention` (K28).
- D3: the legacy shared `~/.jcode/scratch` handled by the same safe prune, a query for its live users, and the documented `TMPDIR` semantics and rollback.

## 1. Goal, findings covered and limits

| Finding | Contract that closes it | Milestone |
| --- | --- | --- |
| F18 One shared scratch directory serves every session; pruning is age-based, its busy check reads `/proc` only, and it ignores `SingletonLock` | Each session gets `<scratch root>/s/<key>/`. The prune keeps an entry while any of the eight conditions in section 4.2 holds, and a holder that is not live keeps it only within `scratch_retention` (K28), using the ledger, the cross-platform process snapshot and Chromium's profile locks on every OS. Deletion is rename-then-remove so an in-use entry on Windows is never half deleted. | D1, D2, D3 |

The prune also serves D10 (scratch paths as argv and cwd markers) and D13: phase 03's legacy pass (its section 5.4, source 2) finds processes under the legacy root, and the D3 query `scratch_users` answers the same question for phase 12.

Limits:
- Between the final busy check and the rename there is a window of milliseconds in which a new process could start inside a legacy or closed-session entry. Entries of live sessions are never candidates, so the window only affects reuse of an abandoned path. Phase 13 measures it with a stress test.
- On Windows, the X2 snapshot may not provide every process's cwd. Windows refuses to rename a directory with open handles inside it, so the rename step itself is the backstop there.
- Files outside the scratch root that a session creates are not covered.
- On FreeBSD (D15, limit F-5), cwd and open files come from `KERN_PROC_CWD` and `KERN_PROC_FILEDESC`, which fail for a setuid-tainted, jail-restricted or trace-disabled process, and `kf_path` can be empty. Such a process is reported `Degraded` and may keep an entry only through the other rules; a holder older than `scratch_retention` that hides its cwd and files is not seen. Phase 13 records this in its register.

Skipped on purpose: a size cap, per-session quotas, deleting a session's scratch at session end (retention keeps evidence for `scratch_retention`), and moving legacy entries.

## 2. Evidence and entry conditions

| Claim | Evidence | Tag |
| --- | --- | --- |
| `tool_scratch_dir()` takes no session; returns the daemon's own `JCODE_SCRATCH_DIR` or `jcode_dir()/scratch`; Unix only | `crates/jcode-app-core/src/tool/bash.rs:619-631` | VERIFIED |
| `configure_tool_env` sets `TMPDIR` and `JCODE_SCRATCH_DIR` to that one directory; Unix only, so Windows children get neither | `bash.rs:666-672` | VERIFIED |
| Spawn paths that call it: `build_shell_command` (`:699`, call `:721`) used by foreground (`:976`) and background (`:1317`); `build_detached_shell_wrapper` (`:749`, call `:758`) used by the reload-persistable path (`:1146`). Each call site has `ctx.session_id` and sets `JCODE_SESSION_ID` right after (`:980`, `:1149`, `:1320`). `session_env` is applied after `build_shell_command` (`:977-978`). | `bash.rs` | VERIFIED |
| The destructive gate assesses with `tool_scratch_dir()`; the schema tells the model to use `$JCODE_SCRATCH_DIR` | `crates/jcode-app-core/src/tool/bash_destructive_gate.rs:18-23`, `:56` | VERIFIED |
| Batch and remote_exec reach `BashTool::execute` with the caller's session id | `crates/jcode-app-core/src/tool/batch.rs:281` (`for_subcall` keeps `session_id`, `crates/jcode-tool-core/src/lib.rs:119`); `remote_exec.rs:396-408` | VERIFIED (via child agent, spot-read) |
| `jcode-command-risk` expands `$JCODE_SCRATCH_DIR` as a known prefix and protects `~/.jcode` exactly, not `~/.jcode/scratch` | `crates/jcode-command-risk/src/paths.rs:20-28`, `:102-106`, `:153-191`; `lib.rs:124-145` | VERIFIED |
| A test asserts `$JCODE_SCRATCH_DIR/../..` is catastrophic with the fixture `/home/u/.jcode/scratch` | `crates/jcode-command-risk/src/paths_tests.rs:255-262` | VERIFIED |
| selfdev UI diff reads the daemon's `JCODE_SCRATCH_DIR` and falls back to `$HOME/.jcode/scratch/selfdev-ui`; its callers have `ctx.session_id` | `crates/jcode-app-core/src/tool/selfdev/ui_diff.rs:35-49`, `:115`, `:123`, `:172` | VERIFIED |
| System prompt tells agents to clean under `JCODE_HOME/scratch`, never sweep the root, and keep evidence with a `KEEP` file | `crates/jcode-base/src/prompt/system_prompt.md:26-29` | VERIFIED |
| Tests pin the scratch env and schema text | `crates/jcode-app-core/src/tool/bash_utf8_truncation_tests.rs:64-81`; `bash_tests.rs:986` | VERIFIED |
| FreeBSD today: `busy_process_dirs` is `cfg(linux)` over `/proc/*/cwd` (`:159-176`) and `cfg(not(linux))` returns an empty list (`:178-181`), so on FreeBSD every entry looks idle. `build-support` `running_executable_ids` has a Linux `/proc/<pid>/exe` body (`:383`), a macOS `proc_listallpids` body (`:400`) and a `not(any(linux, macos))` body that returns `None`, meaning nothing is pruned (`:436-439`); its manifest pulls `libc` on macOS only | `crates/jcode-base/src/scratch_maintenance.rs`; `crates/jcode-build-support/src/prune.rs`, `Cargo.toml:18-19` | VERIFIED |
| Prune: default root only (`:55`), canonicalized (`:60`), daily stamp (`:23-26`, `:83-96`), top-level entries (`:102-134`), recursive mtime walk without following symlinks (`:138-157`), `/proc/*/cwd` busy check on Linux and an empty list elsewhere (`:159-181`), inline tests (`:183-276`) | `crates/jcode-base/src/scratch_maintenance.rs` | VERIFIED |
| Caller: a 6-hour loop on a daemon thread | `crates/jcode-app-core/src/server.rs:2022-2030` | VERIFIED |
| New session ids are `session_<word>_<millis>_<16 hex>`, characters `[A-Za-z0-9_-]`; `is_generated_session_id` also accepts the older `session_<word>_<millis>` | `crates/jcode-core/src/id.rs:263-273`, `:322-341` | VERIFIED |
| `active_session_ids()` lists the session ids that have a marker file in `~/.jcode/active_pids`. It does not check PID liveness (doc comment `:202-203`). In server mode the marker PID is the daemon's. A marker is removed when its session is removed (`unregister_active_pid`, `crates/jcode-app-core/src/server.rs:198`) and, at daemon start, when it names the starting daemon's own PID (`prune_active_pids_owned_by`, `server.rs:2051`, which covers exec reloads). A marker left by a crashed daemon with another PID stays in the list | `crates/jcode-storage/src/active_pids.rs:89`, `:202-216` | VERIFIED |
| `ensure_dir` creates owner-only directories; `write_json` is atomic | `crates/jcode-storage/src/lib.rs:466-472`, `:518` | VERIFIED |
| On macOS `runtime_dir()` falls back to `$TMPDIR` when `JCODE_RUNTIME_DIR` and `XDG_RUNTIME_DIR` are both unset | `crates/jcode-storage/src/lib.rs:110-122` | VERIFIED |
| The audit Mac's shared scratch holds 336 top-level entries, 163 GB, 9 `KEEP` files | `ls`, `du`, `find -maxdepth 2 -name KEEP` on 2026-12-01 | VERIFIED |

Chromium profile locks: on POSIX `SingletonLock` is a symlink to `<hostname>-<pid>`; on Windows a file `lockfile` in the profile is opened with `FILE_FLAG_DELETE_ON_CLOSE` (https://chromium.googlesource.com/chromium/src/+/refs/heads/main/chrome/browser/process_singleton_posix.cc, https://chromium.googlesource.com/chromium/src/+/refs/heads/main/chrome/browser/process_singleton_win.cc; VERIFIED by a child agent). This writer saw `SingletonLock` survive a SIGTERM exit on macOS, so a lock alone proves nothing; its PID must be checked (VERIFIED, see [phase 07](07-managed-browser-endpoint.md) section 3). The lock names the host as the OS reported it at launch, so a macOS hostname change makes a live local lock look foreign; K28 therefore bounds what a foreign-host lock can keep.

Entry conditions:
- D1 needs O1 and O5 (README section 9.6). L08-01 reads `scratch_per_session` from `ProcessSupervisionConfig` (phase 03 L03-16 to L03-18, milestone O5), and L08-06 reads `scratch_retention` and its env alias from the same config.
- D2 needs D1, O2 (ledger read API) and X2 (process snapshot with argv and cwd). Keep rule 8 uses `jcode_process::snapshot::open_paths(pid)`, which phase 01 L01-23 delivers at X2 in the shared descriptor walk `snapshot/fds.rs` (K38).
- D3 needs D2.

## 3. Layout decision

`<scratch root>/s/<key>/`, where:
- `<scratch root>` is `JCODE_SCRATCH_DIR` from the daemon's environment when set and non-empty, else `jcode_dir()/scratch` (today's rule, `bash.rs:621-628`);
- `<key>` is the first 12 lowercase hex digits of SHA-256 of the session id (`sha2` is already a `jcode-base` dependency, `crates/jcode-base/Cargo.toml:61`);
- the directory holds `.jcode-session.json` `{ "session_id", "created_at" }`, written atomically when the directory is created. If it exists and names another session, the key gains `-1`, `-2` and so on.

Why not `~/.jcode/scratch/sessions/<session_id>/`: that path is about 54 bytes longer than today's root. Tools create Unix sockets under `TMPDIR`, and `sun_path` is 104 bytes on macOS and 108 on Linux. Chromium on Linux puts `SingletonSocket` in a temp directory under `TMPDIR` (about 46 bytes of suffix) and aborts with `LOG(FATAL)` when the path is too long (source in section 2). With `/home/<user>/.jcode/scratch/sessions/<id>` the socket path exceeds 108 bytes for typical ids, so every Chromium launched from a tool shell would die on Linux. The chosen layout adds 15 bytes to today's root. Python's `multiprocessing` sockets under `TMPDIR` hit the same limit on macOS (INFERRED).

The directory is keyed by the session id it was created for and never renamed. Resume attaches to the existing id, so it reuses the same directory. `/clear` creates a new id and a new directory; processes that ownership transfers to the new session (D9) keep their paths, and the old directory stays protected by section 4.2 conditions 3 and 4.

Directories are readable by the same user, so a swarm worker can hand an absolute path to its coordinator as before. The only behavior change is that sessions no longer see each other's files at `$JCODE_SCRATCH_DIR/<name>`.

## 4. Proposed modules and owners

```
crates/jcode-base/src/
├── scratch_maintenance.rs             (276 -> about 90) facade: `prune_stale_scratch()`, re-exports
├── scratch_maintenance/layout.rs      new, <= 160: scratch_root, session_scratch_dir, scratch_env, key derivation
├── scratch_maintenance/busy.rs        new, <= 260: BusyIndex from ledger, snapshot, active sessions
├── scratch_maintenance/locks.rs       new, <= 120: Chromium SingletonLock and lockfile checks
├── scratch_maintenance/prune.rs       new, <= 250: candidate walk, keep rules, rename-then-remove, legacy classes
└── scratch_maintenance/*_tests.rs     new, each <= 300 (inline tests `:183-276` move here)
```

`scratch_maintenance.rs` becomes the parent of `scratch_maintenance/`, so `crates/jcode-base/src/lib.rs:215` does not change.

### 4.1 Interfaces

| Interface | Signature |
| --- | --- |
| Root | `pub fn scratch_root() -> Result<PathBuf>` |
| Session directory | `pub fn session_scratch_dir(session_id: &str) -> Result<PathBuf>` creates it 0700 and writes `.jcode-session.json` once |
| Tool env | `pub fn scratch_env(session_id: &str) -> Vec<(&'static str, PathBuf)>`: `JCODE_SCRATCH_DIR` on every OS, plus `TMPDIR` on Unix; returns the shared root when `scratch_per_session = false` |
| Live users | `pub fn scratch_users(path: &Path) -> Vec<ScratchUser>`, `ScratchUser { identity, record_id: Option<String>, reason }` (consumed by phase 12 for D13) |
| Prune core | `pub fn prune_in(root: &Path, now: SystemTime, policy: &PrunePolicy, busy: &BusyIndex) -> ScratchPruneReport` |

`OwnedCommand` (README section 3.3) receives these values from its caller through `.envs(scratch_env(session_id))`. `jcode-process` sits below `jcode-base` and must not know the layout.

### 4.2 Keep rules

A candidate is a directory `s/<key>` or any other top-level entry of the root (a legacy entry). It is kept when any of these holds:
1. It contains a `KEEP` file at its top, as the system prompt promises (`system_prompt.md:29`). This is an explicit request to keep evidence, not a holder, so K28 does not bound it.
2. It is `s/<key>`, its `.jcode-session.json` names a session in `active_session_ids()`, and that session's marker PID is alive by X2 identity.
3. A ledger record in a state other than `Exited`, `Reaped` or `Lost` has its `cwd` or a marker path under it, and the record's root or one of its members is alive by identity.
4. A live process from the X2 snapshot has its cwd, or any argv element containing a path, under it. Paths are compared after canonicalizing the candidate, and argv elements are matched as `=`-suffixes too (`--user-data-dir=<path>`).
5. The walk finds `SingletonLock` whose target is `<this host>-<pid>` with a live PID whose argv carries this profile path.
6. The walk finds a Windows `lockfile` beside `Local State`.
7. Anything beneath it was modified within `scratch_retention`.
8. A live process has an open file under it (`jcode_process::snapshot::open_paths`; on Windows the rename step is this check, because Windows refuses to rename a directory with open handles inside it).

Holders that are not live (K28). These keep an entry only until `scratch_retention` has passed since the entry's last modification, which is exactly rule 7; after that the entry is removed unless rule 8 or another rule above holds:
- a `SingletonLock` whose target names another host (another machine sharing the home directory, or this Mac before a hostname change);
- an `active_session_ids()` marker whose PID is dead (a marker left by a crashed daemon, section 2);
- a non-terminal ledger record whose root and members are all gone.

No lock, marker or record can therefore pin an entry forever. The prune report counts these entries under the reason `holder_not_live` so that an operator can see them.

Removal: rename the candidate to `<root>/.trash/<unix-millis>-<name>`, re-check rules 3 and 4 against the new path, then `remove_dir_all`. A failed rename (Windows open handle) counts as busy. Leftovers in `.trash` from an interrupted pass are removed first on the next pass. `s`, `.trash` and the stamp file are never candidates themselves.

## 5. Tasks and sequencing

| Task | Milestone | Files and line budgets | Work | Acceptance check |
| --- | --- | --- | --- | --- |
| L08-01 | D1 | `scratch_maintenance/layout.rs` <= 160, `layout_tests.rs` <= 200 | Section 3 and 4.1. Key collision suffix. `scratch_per_session` read from `[processes]` through `ProcessSupervisionConfig` (phase 03, milestone O5). | Tests under an isolated `JCODE_HOME`: same id gives the same path; two ids give different paths; a forged `.jcode-session.json` collision yields `-1`; the directory is 0700 on Unix; the path for a 50-byte id under `/home/abcdefghijklmnop` stays at or under 61 bytes. |
| L08-02 | D1 | `bash.rs` (patch to phase 04), `bash_destructive_gate.rs` (131), `bash_utf8_truncation_tests.rs` (81), `bash_tests.rs` call sites `:147`, `:943` | `tool_scratch_dir(session_id: &str)` delegates to `session_scratch_dir`. `configure_tool_env(command, session_id)` applies `scratch_env`, on Windows too. `build_shell_command(cmd, session_id)` and `build_detached_shell_wrapper(cmd, session_id)` pass it from `ctx.session_id` at `:976`, `:1146`, `:1317`. `destructive_command_refusal` gains `session_id` (call `:876`) so the gate assesses the path the child receives. | `bash_utf8_truncation_tests.rs` asserts `TMPDIR` and `JCODE_SCRATCH_DIR` equal `session_scratch_dir("session_test_…")`. A new test runs two bash calls with different session ids and sees different directories. A Windows test (run by phase 00's Windows job) sees `JCODE_SCRATCH_DIR` set. |
| L08-03 | D1 | `selfdev/ui_diff.rs` (290), `bash_destructive_gate.rs:56`, `system_prompt.md:26-27`, `jcode-command-risk/src/paths.rs` (321), `paths_tests.rs` (282) | `scratch_ui_dir(session_id)` uses `session_scratch_dir`. Schema text: "Put large temp files under `$JCODE_SCRATCH_DIR` (this session's own directory), not `/tmp`." Prompt line 26 ends "under `$JCODE_SCRATCH_DIR`, this session's own scratch directory." and line 27 keeps "Never sweep the scratch root". Add `.jcode/scratch` and `.jcode/scratch/s` to `PROTECTED_HOME_SUBPATHS` (`paths.rs:20-28`), matched exactly like `.jcode`. | `bash_tests.rs:986` still passes. New command-risk tests: `rm -rf ~/.jcode/scratch`, `rm -rf ~/.jcode/scratch/s` and `rm -rf $JCODE_SCRATCH_DIR/..` (fixture `/home/u/.jcode/scratch/s/0123456789ab`) are `Catastrophic`; `rm -rf $JCODE_SCRATCH_DIR/build` runs immediately; another session's `~/.jcode/scratch/s/<other>/x` is `Confirm`. |
| L08-04 | D2 | `scratch_maintenance/busy.rs` <= 260, `locks.rs` <= 120, `busy_tests.rs` <= 300, `locks_tests.rs` <= 200 | `BusyIndex::collect()` reads the ledger once (O2), the X2 snapshot once, the open-file paths of same-user processes once, and `active_session_ids()` once per pass. `locks.rs` reads `SingletonLock` with `read_link` and checks the PID with X2 identity and the profile argv, and checks Windows `lockfile`. A foreign-host lock, a dead-PID session marker and a record with no live root or member are classified `holder_not_live` (section 4.2, K28). Delete `busy_process_dirs` (`scratch_maintenance.rs:159-181`). | Tests with fake ledger records and fake snapshot entries for each of rules 2 to 6 and 8; a dead-PID `SingletonLock` does not keep an entry; a live-PID one does; a foreign-host one keeps an entry modified within `scratch_retention`, and the same entry with every mtime older than `scratch_retention` is removed (the hostname-change case, K28); a session marker with a dead PID and a non-terminal record with no live process behave the same way; a real child holding a file open under an entry older than `scratch_retention` keeps it on macOS and Linux; a real `sleep` child with cwd in an entry keeps it on macOS, Linux and Windows CI. |
| L08-05 | D2 | `scratch_maintenance/prune.rs` <= 250, `prune_tests.rs` <= 300, `scratch_maintenance.rs` | Candidate walk over `s/*` and legacy entries; one recursive walk per candidate computes freshness (moved `modified_since`, `:138-157`) and lock files; rules of section 4.2; rename-then-remove; `.trash` recovery; report counts per keep reason. Retention from `processes.scratch_retention`. Root: the default root or a custom `JCODE_SCRATCH_DIR` root, where only `s/*` and `.trash` are ever pruned. | The three existing tests (`:200`, `:236`, `:257`) pass in the moved file. New tests: each keep rule; symlink escape still refused; a rename failure keeps the entry intact; an interrupted pass leaves `.trash` that the next pass clears; a custom root's non-`s` entries are never touched. |
| L08-06 | D3 | `prune.rs`, `layout.rs`, `busy.rs`, their tests; `crates/jcode-base/src/config/env_overrides.rs` (patch to phase 03) | Legacy entries are pruned only under section 4.2, never moved. `scratch_users(path)` returns rules 3 to 6 and 8 matches for phase 12. `JCODE_SCRATCH_RETENTION_DAYS` is honored when `scratch_retention` is not set in config or `JCODE_PROCESSES_SCRATCH_RETENTION`, and `0` keeps disabling the prune. `scratch_per_session = false` restores the shared root for children. | Test: a legacy entry with a live Chromium (fake `SingletonLock` with the test's own PID) older than retention is kept and listed by `scratch_users`; with the PID dead it is removed. Env precedence test. A rollback test with `scratch_per_session = false` sees today's paths. |
| L08-07 | D3 | `scratch_maintenance*` headers, `architecture/process-supervision-ownership.json` records (patch to phase 00), `docs/PROCESS_SUPERVISION.md` scratch section (patch to phase 10) | Render headers; record every new file only in `architecture/process-supervision-ownership.json` with owner `phase08-scratch-isolation`, never in harmonization fragments; existing files keep their current record and owner (K33). Document layout, keep rules, the K28 bound, `TMPDIR` semantics and rollback. | `python3 -m scripts.architecture.check --changed-from <base>` clean on every file in section 10. |
| L08-08 | D2 | `scratch_maintenance/busy.rs` (inside its 260), `crates/jcode-build-support/src/prune.rs` (cfg change plus one FreeBSD body; inline tests move out; the extraction decision for this file is written by phase 00 L00-09, section 10.1 of phase 00, and must exist before this change), `crates/jcode-build-support/src/prune_tests.rs` <= 250, `crates/jcode-build-support/Cargo.toml`, `busy_tests.rs`, `.github/workflows/freebsd-process.yml` (phase 00 file, no edit) | FreeBSD (D15). `BusyIndex::collect()` uses `jcode_process::snapshot` and `snapshot::open_paths` on FreeBSD exactly as on the other OSes, so the `not(linux)` empty list of `scratch_maintenance.rs:178-181` is gone with `busy_process_dirs` (L08-04). In `prune.rs`, change the fallback cfg to `not(any(linux, macos, freebsd))` (Windows keeps `None`) and add a `freebsd` body: `jcode_process::snapshot::enumerate(Detail::Full)`, `path_file_id(exe)` for each, and `None` when any same-uid live process has no `exe`, so an unreadable process prunes nothing. Add `jcode-process` to `[target.'cfg(target_os = "freebsd")'.dependencies]` of the build-support manifest. | In the FreeBSD 15.1 VM: a real `sleep` child with cwd in an entry older than `scratch_retention` keeps it, and one holding a file open under it keeps it; `running_executable_ids()` contains the file id of a copied `sleep` binary while it runs and not after it exits; a test that makes `exe` unreadable (injected snapshot) returns `None`. Existing `prune.rs` tests pass on FreeBSD. |

Sequence: L08-01, then L08-02 and L08-03 (D1). L08-04, then L08-05 (D2). L08-06, then L08-07 (D3). L08-04 can start against O2 and X2 fixtures while D1 is in review. L08-08 follows L08-04 and phase 01's FreeBSD snapshot (L01-23, and L01-27 for the FreeBSD descriptor walk).

## 6. Parallel lanes, dependencies and locks

| Shared file | Integrator | This phase's patch |
| --- | --- | --- |
| `crates/jcode-app-core/src/tool/bash.rs` | phase 04 | L08-02 signatures and call sites; must land in phase 04's extracted spawn module, not grow `bash.rs` (`scripts/code_size_budget.json:19` pins it at 1486) |
| `crates/jcode-base/src/prompt/system_prompt.md` | phase 07 | L08-03 scratch lines, through phase 07's lane |
| `crates/jcode-base/src/config/env_overrides.rs`, `config/default_file.rs` | phase 03 | `scratch_per_session`, `scratch_retention` env names and commented defaults |
| `architecture/*.json` | phase 00 | records |

[Phase 07](07-managed-browser-endpoint.md) consumes `session_scratch_dir` for the managed browser profile (W1 depends on D1). Phase 12 consumes `scratch_users` for D13.

## 7. Configuration, migration, rollback and data scope

- `processes.scratch_per_session`, default `true`, env `JCODE_PROCESSES_SCRATCH_PER_SESSION`. `false` hands the shared root to children, as today. The prune keeps its safe rules either way.
- `processes.scratch_retention`, default `"7d"`, env `JCODE_PROCESSES_SCRATCH_RETENTION`, `"0"` disables pruning. Fallback: `JCODE_SCRATCH_RETENTION_DAYS` (`scratch_maintenance.rs:21`).
- `TMPDIR` semantics: on Unix, tool children get `TMPDIR` equal to their session's `JCODE_SCRATCH_DIR`, exactly as today with a per-session value; disk-backed, not tmpfs, as the existing test name requires. On Windows `TEMP` and `TMP` are left alone, because Windows tools rely on them for installers and `MAX_PATH`-sensitive work and they are already per user. A nested `jcode` run from a macOS tool shell resolves its runtime directory from `TMPDIR` when `JCODE_RUNTIME_DIR` and `XDG_RUNTIME_DIR` are unset (`jcode-storage/src/lib.rs:110-122`). It already differs from the daemon's today (the shared scratch root); after D1 it is the session directory. Socket paths there stay short by section 3. Phase 13 runs `jcode --version` and a private-socket `jcode run` from a tool shell on macOS to prove nothing regressed.
- Migration: none needed. Existing entries become legacy entries in place. Docs that cite old `~/.jcode/scratch/<task>` evidence paths (23 files under `docs/`) are historical and stay valid while those entries exist.
- Rollback: `scratch_per_session = false`, or reverting D1, returns children to the shared root. Per-session directories stay and are pruned by the same rules.
- Data scope: only directories under the scratch root, never a custom root's own entries outside `s/` and `.trash`.

## 8. Failures, races, cancellation and security

| Case | Handling |
| --- | --- |
| Exec reload mid-pass | The stamp is written only after a full pass (`scratch_maintenance.rs:79-96`); `.trash` leftovers are cleared next pass. |
| Two daemons prune at once | The daily stamp limits frequency. A rename loser gets `NotFound` and skips. |
| PID reuse in `SingletonLock` | The PID is checked through X2 identity plus argv containing the profile path; a reused PID without the marker does not count as busy, and its profile follows the mtime rule. |
| Hostname change or a lock from another machine | The lock is `holder_not_live` (K28): it keeps the entry only within `scratch_retention` of its last modification, and a live process with open files under the entry still keeps it (rule 8). |
| Symlinks | Never followed, as today (`:138-157`); a symlink to outside the root is removed as a link only. |
| Ledger unreadable | The pass aborts without deleting anything and logs once. |
| Snapshot unavailable | The pass aborts without deleting anything. |
| Deleting another session's directory by command | Rule in L08-03: the root and `s` are catastrophic, another session's entry needs justification. |
| Secrets in scratch | Directories are 0700; the managed browser profile follows the same rules. |

## 9. Surface contracts and acceptance

| Surface | Acceptance |
| --- | --- |
| macOS | L08-04 real-child cwd test; L08-06 legacy live-lock test; nested `jcode` check in section 7 |
| Linux | Same tests; the `/proc` code path is gone and replaced by X2 |
| FreeBSD | L08-08 in the 15.1 VM: cwd and open-file keep rules with real children; `running_executable_ids` returns file ids instead of `None` |
| Windows | `JCODE_SCRATCH_DIR` set for cmd children; rename-failure test with an open file handle keeps the entry whole |
| Agent | `echo $JCODE_SCRATCH_DIR` in two sessions prints two directories under `s/`; the system prompt and schema text say "this session's own" |
| CLI and UI | Phase 10 shows each record's scratch directory; the prune report is logged with per-rule counts |

## 10. Header policy and extraction ledger

| Existing file | Lines | `//!` | Decision | Owner |
| --- | ---: | --- | --- | --- |
| `crates/jcode-base/src/scratch_maintenance.rs` | 276 | yes (plain) | Becomes a facade of about 90 lines; inline tests move to sibling files; version-1 header with the outbound tree of its four children | phase 08 |
| `crates/jcode-app-core/src/tool/bash.rs` | 1486 | no | Patch through phase 04's extraction only | phase 04 |
| `crates/jcode-build-support/src/prune.rs` | 631 | version-1 header re-rendered | Over 500, so the inline tests (`:441-631`, 191 lines) move to `prune_tests.rs` (new, <= 250) in the L08-08 change, leaving about 440 lines plus the FreeBSD body of about 25, under 500. Extraction decision: phase 00 L00-09 (`architecture/extraction-decisions.json`, `max_lines` 631, `expires` 2027-03-01; values in phase 00 section 10.2), written before the change. | phase 08 |
| `crates/jcode-app-core/src/tool/bash_destructive_gate.rs` | 131 | yes | Signature and text change; header re-rendered | phase 08 |
| `crates/jcode-app-core/src/tool/selfdev/ui_diff.rs` | 290 | yes | One function changes; header re-rendered | phase 08 |
| `crates/jcode-command-risk/src/paths.rs` | 321 | yes | Two protected entries; header re-rendered | phase 08 |
| `crates/jcode-command-risk/src/paths_tests.rs` | 282 | yes | New cases, stays under 500 | phase 08 |
| `crates/jcode-app-core/src/tool/bash_utf8_truncation_tests.rs` | 81 | test | Assertion update | phase 08 |

New files are listed in section 4 with their budgets; each gets a version-1 header and a record in `architecture/process-supervision-ownership.json` with owner `phase08-scratch-isolation` (K33). The existing files above keep their current records and owners.

## 11. Handoffs and completion gates

- D1 is done when L08-01 to L08-03 pass on all three CI operating systems; the FreeBSD VM job of phase 00 L00-11 runs them too. It unblocks phase 07 W1.
- D2 is done when L08-04, L08-05 and L08-08 pass (L08-08 in the FreeBSD VM) and the `/proc`-only check is deleted.
- From phase 01 (K38): `jcode_process::snapshot::open_paths(pid) -> Option<Vec<PathBuf>>`, delivered by L01-23 at X2 in `snapshot/fds.rs`, the one descriptor walk that phase 09's port attribution also uses. It returns the paths of a process's open regular files and directories, and `None` for a process it may not read and on Windows, where the rename step is the check. L08-04 needs it for rule 8.
- D3 is done when L08-06 and L08-07 pass. Phase 12 receives `scratch_users` for D13 legacy discovery.
- Phase 13 traces F18 to the L08-04, L08-05 and L08-06 tests and runs the race stress test of section 1.
