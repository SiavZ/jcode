# 02 Lineage tracking

Execution mode: parallel (T1 after X1; T2, T3 and T4 in three OS lanes after T1 and X2; T5 joins them).
Depends on: X1 (T1); T1 and X2 (T2, T3, T4); T2, T3 and T4 (T5). See [milestone-graph.json](milestone-graph.json).
Produces:
- T1: the `LineageTracker` contract in `crates/jcode-process/src/lineage/` (trait, events, member table, attribution rules, a fake tracker for phases 03 and 04), compiled on all four OSes.
- T2: the macOS tracker: kqueue `EVFILT_PROC` with `NOTE_FORK` and `NOTE_EXIT`, `proc_listchildpids` on each fork, group and orphan sweeps.
- T3: the Linux tracker: `PR_SET_CHILD_SUBREAPER`, pidfd exit watching, the safe reaping rule, and the delegated cgroup v2 leaf as the complete membership source when it exists.
- T3 (FreeBSD part): the FreeBSD tracker `lineage/freebsd_reaper.rs`: `PROC_REAP_ACQUIRE` on the daemon, reaper-subtree attribution from `PROC_REAP_GETPIDS`, `kqueue` `NOTE_EXIT` wakeups, and the same safe reaping rule beside tokio's SIGCHLD reaper.
- T4: the Windows tracker: membership of each record's own named job (K04) from `JobObjectBasicProcessIdList` and job completion-port messages, each member pinned by a handle, including jobs re-adopted after a reload.
- T5: `lineage/scan.rs` (periodic full-snapshot reconciliation and marker search on every OS), the cross-OS escape test suite (FreeBSD included), and the `escape_rate` harness that phase 13 runs.

## 2. Goal, findings covered and limits

README section 9 rulings K02, K04, K05, K06 and K11 bind this file.

Goal: every process descended from an owned root is attributed to that root's record while it is alive, even after it leaves the root's process group, so termination (phase 01 `terminate`), residual adoption (phase 04) and reconciliation (phase 03) reach it.

| Finding | Contract that closes it | Milestone |
| --- | --- | --- |
| F10 Processes that call `setsid` or double-fork (including `chrome_crashpad_handler`) escape every group signal | A `LineageTracker` per daemon reports `Discovered` for every descendant it attributes, by fork events (macOS), reparenting to the subreaper and cgroup membership (Linux), job membership (Windows), and markers and group/session sweeps (all). Members carry an identity, so `terminate` signals them individually after the group. On FreeBSD the reaper subtree is the membership source (D10, D15). T5 proves it with escape tests on each OS. | T5 |

Limits, stated as measured or as designed:
- **macOS residual race (D10).** A process that forks an intermediate which forks again and exits before the tracker thread lists the intermediate's children leaves a grandchild with PPID 1 that no fork event names. The tracker still finds it when the grandchild keeps the record's process group (group sweep), carries `JCODE_PROCESS_OWNER` in a readable environment, or carries an argv or cwd marker. It is missed only when all of these fail: it called `setsid`, its environment is scrubbed or hidden (hardened and SIP binaries hide it, research [04](research/04-external-research.md) Q3), and it has no argv or cwd marker. Local measurement in section 3.3 caught 600 of 600 double-forked grandchildren; the stressed rate is unknown and phase 13 measures it (section 4.7).
- **Linux without a delegated cgroup.** The same unmarked setsid double fork is reparented to the daemon (the subreaper) instead of PID 1, so it is never lost from the daemon's subtree, but the tracker cannot prove which record it came from when its intermediate was never seen. It is reported as `Unattributed`, not signalled and counted (section 4.4). If it is a zombie, the tracker does not reap it either; the next exec reload reaps it, or init does when the daemon exits (K42, section 4.4). With a delegated cgroup leaf (one per record under the daemon scope, K06, phase 01 section 4.6) attribution is complete.
- **FreeBSD.** The daemon becomes a reaper (`PROC_REAP_ACQUIRE`), so every descendant created after that call, however it detaches (`setsid`, double fork), stays on the daemon's reaper list and carries its root's `pi_subtree`. Attribution of such a process is complete. Five limits remain, each a measured entry in phase 13's register: nothing kills the descendants when the daemon dies (F-1); `PROC_REAP_KILL` can miss a fork in progress on 14.4, 14.5 and 15.0 (F-2); a descendant that changed uid or gid cannot be signalled and a process that existed before `PROC_REAP_ACQUIRE` is not owned (F-3); `NOTE_TRACK` can silently drop a subtree, so the reaper table, not kqueue, is the source of truth (F-6); and the reaper must `wait` its orphan zombies (section 4.8).
- **Windows.** A process started through another launcher (WMI, Task Scheduler, a COM local server, a service) is not a job descendant. Breakaway is disallowed (phase 01 section 4.4), so no other path leaves the job. Marker scans (argv only; Windows exposes no other process's environment or cwd) are the only cover for the launcher case.
- **Other users and namespaces.** Only processes of the daemon's own uid are tracked. A process that enters another PID namespace is tracked by its PID in the daemon's namespace.
- The tracker attributes; it never terminates. Termination is phase 01 and policy is phase 03.

## 3. Evidence and entry conditions

### 3.1 Reaping by tokio and std (the hard requirement)

Read at tokio 1.51.6 (`Cargo.lock`) and Rust 1.99.1 std (local toolchain), paths relative to each crate's `src/`.

| Claim | Evidence | Status |
| --- | --- | --- |
| tokio reaps a child only by its own PID: `try_wait` delegates to `std::process::Child::try_wait` | tokio `process/unix/mod.rs:55-58` | VERIFIED |
| On Linux tokio first tries a pidfd reaper and falls back to the SIGCHLD reaper | tokio `process/unix/mod.rs:118-140` | VERIFIED |
| The pidfd reaper uses the pidfd only as a wakeup, then calls `try_wait` on the same child | tokio `process/unix/pidfd_reaper.rs:36-50` (`pidfd_open` with `PIDFD_NONBLOCK`; `ENOSYS` disables pidfds process-wide), `:100-112` | VERIFIED |
| The SIGCHLD reaper polls `try_wait` of its own child on each signal | tokio `process/unix/reap.rs:85-90` | VERIFIED |
| A dropped, unfinished tokio child goes to the orphan queue, which calls `try_wait` per orphan and drops it on error | tokio `process/unix/reap.rs:122-129`, `process/unix/orphan.rs:79-128` | VERIFIED |
| std `wait` is `waitpid(self.pid, .., 0)` and `try_wait` is `waitpid(self.pid, .., WNOHANG)`; `ECHILD` surfaces as an error | std `sys/process/unix/unix.rs:1025-1037`, `:1042-1055` | VERIFIED |
| tokio registers SIGCHLD through `signal-hook-registry`, which chains handlers | tokio `signal/unix.rs:290` | VERIFIED (sub-agent) |
| jcode never waits on "any child": no `waitpid(-1`, `libc::wait(`, `P_ALL`, `SA_NOCLDWAIT` or `SIGCHLD` in `crates/` or `src/` | `git grep -nE 'waitpid\(\s*-1\|libc::wait\(\|P_ALL\|SA_NOCLDWAIT\|SIGCHLD' -- crates src` returns nothing | VERIFIED |
| `inherited_children` waits only on PIDs present at startup, because "reaping them here would steal their exit status" | `crates/jcode-base/src/inherited_children.rs:10-13`, `reap` `:83-90`, `start` `:92` (called through the public `start` `:187`) | VERIFIED |
| FreeBSD: tokio has no pidfd path. `pidfd_reaper` is `cfg(all(target_os = "linux", feature = "rt"))`, so a FreeBSD child uses the SIGCHLD reaper and `try_wait` by its own PID | tokio `process/unix/mod.rs:30`, `:108`, `:118-140`, `reap.rs:85-90` | VERIFIED |
| FreeBSD: after `PROC_REAP_ACQUIRE` an orphaned zombie becomes a child of the daemon and raises SIGCHLD there. tokio's orphan queue holds only its own children, so nobody waits an adopted zombie unless the tracker does | tokio `process/unix/orphan.rs:79-128`; https://man.freebsd.org/cgi/man.cgi?query=procctl&sektion=2; research [06](research/06-freebsd.md) sections B.1 and C.5 | VERIFIED |
| FreeBSD: std `try_wait` is a per-PID `waitpid`, so a per-PID `waitid(P_PID, pid, WEXITED \| WNOHANG)` by the tracker cannot take another child's status. `waitid(P_ALL)` and `waitpid(-1)` could, and are never used | std `sys/process/unix/unix.rs:1025-1055` (as above); research 06 section C.5 | VERIFIED |

Consequence: a stolen status needs a second waiter on a PID that a tokio or std `Child` still owns. Every waiter in the process waits by PID. The tracker therefore waits only on PIDs that no `Child` can own (section 4.4).

### 3.2 Operating-system facts

| Claim | Evidence | Status |
| --- | --- | --- |
| Orphans reparent to the nearest living subreaper ancestor; the attribute is not inherited by children and survives `execve` | https://man7.org/linux/man-pages/man2/PR_SET_CHILD_SUBREAPER.2const.html; research [04b](research/04b-prior-art-and-os-verification.md) section 2 | VERIFIED |
| `waitid` on a pidfd works only for the caller's children; a pidfd polls readable on exit for any process | https://man7.org/linux/man-pages/man2/pidfd_open.2.html; research 04b section 2 | VERIFIED |
| `/proc/<pid>/task/<tid>/children` may skip children unless the tasks are stopped | https://docs.kernel.org/filesystems/proc.html; research 04b section 4 | VERIFIED |
| `jcode-core` already reads that file with a `/proc` scan fallback | `crates/jcode-core/src/stdin_detect.rs:197-241` | VERIFIED |
| A fork stays in its parent's cgroup, so `setsid` and double forks stay in the leaf | https://docs.kernel.org/admin-guide/cgroup-v2.html | VERIFIED |
| macOS: `NOTE_FORK` and `NOTE_EXIT` are delivered for a watched leader; `NOTE_TRACK` fails with `ENOTSUP` | [README](README.md) section 1 (root agent, Darwin 25.6); research 04 Q3 (SDK `sys/event.h:356`) | VERIFIED |
| macOS: `proc_listchildpids` returns a PID count, not bytes | local probe: two `sleep` children returned `2` and both PIDs | VERIFIED |
| macOS: `KERN_PROCARGS2` hides the environment of SIP and hardened binaries; argv stays visible | research 04 Q3 (local) | VERIFIED |
| `libc` 0.2.191 has `EVFILT_PROC` (`unix/bsd/apple/mod.rs:3432`), `EVFILT_USER` (`:3437`), `NOTE_EXIT` (`:3484`), `NOTE_FORK`, `proc_listchildpids`, `proc_listpids`, `P_PIDFD` (`unix/linux_like/mod.rs:1292`), `PR_SET_CHILD_SUBREAPER`, `SYS_pidfd_open`, `getsid` (`unix/mod.rs:2289`); it lacks `PROC_PGRP_ONLY` (2) and `PROC_PPID_ONLY` (6), which phase 01 defines | `libc-0.2.191/src` | VERIFIED |
| `windows-sys` 0.59 has `JobObjectAssociateCompletionPortInformation = 7` and `JOBOBJECT_ASSOCIATE_COMPLETION_PORT` (`Win32/System/JobObjects/mod.rs:78,147`), `CreateIoCompletionPort` and `GetQueuedCompletionStatus` (`Win32/System/IO/mod.rs:5,9`). `JOB_OBJECT_MSG_NEW_PROCESS = 6`, `EXIT_PROCESS = 7`, `ABNORMAL_EXIT_PROCESS = 8` sit behind the `Win32_System_SystemServices` feature, so the crate defines the three constants locally | `windows-sys-0.59.0/src/Windows/Win32/System/SystemServices/mod.rs:1274-1284` | VERIFIED |
| Job completion-port messages are not guaranteed to be delivered | https://learn.microsoft.com/en-us/windows/win32/api/winnt/ns-winnt-jobobject_associate_completion_port | VERIFIED (sub-agent) |
| `JobObjectBasicProcessIdList` of a job includes processes in its nested child jobs | not stated on the pages read | INFERRED, tested by L02-11 |
| FreeBSD: `PROC_REAP_ACQUIRE` needs no privilege and applies to the caller; children that exist before the call are not re-attached, only later forks. A fork gives the child the parent's reaper (the parent itself when it is one) and the parent's reaper subtree; the reaper status survives `exec` and is not inherited by a child | https://man.freebsd.org/cgi/man.cgi?query=procctl&sektion=2; research [06](research/06-freebsd.md) section B.1 (`kern_procctl.c`, `kern_fork.c`) | VERIFIED |
| FreeBSD: orphans go to the reaper, not to init. When the reaper exits, its list moves to its own reaper, usually init, and nothing kills the descendants | research 06 section B.1 (`kern_exit.c`) | VERIFIED |
| FreeBSD: `PROC_REAP_GETPIDS` fills `{pi_pid, pi_subtree, pi_flags}` entries, flags `VALID` 1, `CHILD` 2, `REAPER` 4, `ZOMBIE` 8, `STOPPED` 0x10, `EXITING` 0x20; the buffer is zero-filled and only `VALID` entries count. `pi_subtree` is the pid of the reaper's direct child whose subtree holds the process. The man page warns that an entry that is not a child can name a reused pid | same man page; research 06 section B.1 | VERIFIED |
| FreeBSD: `PROC_REAP_KILL` with `REAPER_KILL_SUBTREE` and `rk_subtree` signals every process whose subtree id equals it, regardless of group, session or parent, skips the reaper itself, returns the signalled count in `rk_killed` and the first `EPERM` pid in `rk_fpid`, and counts zombies as killed. On 14.4, 14.5 and 15.0 it does not sync with in-flight forks; 15.1 does | research 06 section B.1 | VERIFIED (15.1 and 14.4 by grep for `pg_killsx`; 14.5 INFERRED from stable/14) |
| FreeBSD: kqueue `EVFILT_PROC` with `NOTE_EXIT` works for a visible pid; `NOTE_TRACK` exists, but a child knote that cannot be allocated gets `NOTE_TRACKERR` and its subtree is lost | research 06 section B.3 | VERIFIED |
| FreeBSD: `libc` 0.2.191 has `procctl`, `PROC_REAP_*`, `kevent`, `EVFILT_PROC`, `NOTE_EXIT`, `waitid`; the reaper structs and `REAPER_*` flags are in phase 01 `freebsd_abi.rs` | phase 01 section 3.1a | VERIFIED |

### 3.3 macOS measurement

Method: a Python kqueue tracker (`select.kqueue`, `KQ_FILTER_PROC`, `NOTE_FORK | NOTE_EXIT`, `proc_listchildpids` through `ctypes` on each `NOTE_FORK`, then registration of every new child) watched a leader that forked an intermediate, which forked a sleeping grandchild and exited at once. After the leader exited, grandchildren with PPID 1 were found with `ps` and compared with the set the tracker had registered. Every grandchild was killed with SIGKILL by PID after the comparison.

| Shape | Caught |
| --- | --- |
| Python `os.fork`, `setsid`, `os.fork`, intermediate `_exit` | 40 of 40 |
| C `fork`, `setsid`, `fork`, intermediate `_exit` | 200 of 200 |
| C `fork`, `fork` (no `setsid`), intermediate `_exit` | 200 of 200 |

Host: macOS 26.6.2 (Darwin 25.6), 18 cores, load average 4.8 to 8.7, 2026-12-01. Status: VERIFIED for this host and load. It proves the window is narrow when the tracker thread is scheduled promptly; it does not bound the rate under CPU starvation, which is the case phase 13 must measure. The probe did not list a new child's own children at registration, which the real tracker does (section 4.3), so the probe is a lower bound for the design.

### 3.4 Contracts other phases rely on

| Consumer | Requirement | Covered by |
| --- | --- | --- |
| Phase 03 O3 | `LineageEvent` to update `members`; at most 1024 members per record, then `members_truncated: true` | 4.2 (`Truncated` event, cap 1024) |
| Phase 03 O4 reconciliation of a record with `root: None` | find processes carrying `JCODE_PROCESS_OWNER=<record_id>` | `scan::find_by_marker` (T5) |
| Phase 03 `register` with an already-running identity (K11) | track a root that jcode did not spawn (crashpad handler, `inherited_children` PID) | `track` accepts it like any root; section 4.4 reaping rule condition 3 |
| Phase 03 legacy discovery (5.4) | a full snapshot with argv and cwd | phase 01 `snapshot::enumerate(Detail::Full)`, which `scan` also uses |
| Phase 04 B2 | live, identity-matching descendants of a root; pending fork events drained within `RESIDUAL_SETTLE` (150 ms) | `members`, `settle` |
| Phase 04 L04-22, phase 06 L06-05 | setsid and double-fork escapes tracked on Linux and macOS | T5 escape suite |
| Phase 06 crashpad (section 3.4 there) | crashpad starts through a dead intermediate (the double-fork shape) | the tracker attributes it by `NOTE_FORK` when it sees the intermediate; phase 06 correlation stays the fallback |
| Phase 13 Q1 | escape rate under stress | `tests/escape_rate.rs` (section 4.7) |
| Phase 13 FreeBSD register (F-1, F-2, F-3, F-6) | measured numbers for the reaper limits | L02-19, L02-20, `escape_rate` on FreeBSD |

### 3.5 Entry conditions

- X1 merged (T1): `ProcessIdentity`, `ContainmentRecord`, `MarkerSet`, `snapshot` signatures, `reap_claims`.
- X2 merged (T2 to T4): real snapshots, `PidFd`, `ProcessHandle`, `windows_job::Job::members`, `linux_cgroup::{CgroupRoot, Leaf::procs}`, the fixture binary with the modes listed in phase 01 L01-15.

## 4. Proposed modules and owners

### 4.1 File tree and line budgets

Owner `phase02-process-lineage` (phase 00 section 3, K33) in `architecture/process-supervision-ownership.json`.

```
crates/jcode-process/
├── src/lineage/
│   ├── mod.rs                 ≤ 240  LineageTracker trait, TrackRoot, LineageEvent, DiscoverySource, start(Mode)
│   ├── table.rs               ≤ 320  member table: record -> members, pid index, identity checks, 1024 cap, bounded event channel
│   ├── attribution.rs         ≤ 220  pure rules: cgroup, job, pgid, sid, ppid chain, owner env, argv and cwd markers
│   ├── fake.rs                ≤ 160  FakeLineage (phase 01's feature "test-support", K02)
│   ├── macos_kqueue.rs        ≤ 460  kqueue thread (T2)
│   ├── linux_subreaper.rs     ≤ 460  subreaper, pidfd epoll thread, safe reaping (T3)
│   ├── windows_job.rs         ≤ 380  job membership thread (T4)
│   ├── freebsd_reaper.rs      ≤ 460  cfg(freebsd): reaper acquire, GETPIDS table, kqueue thread, safe reaping (T3)
│   ├── scan.rs                ≤ 360  periodic full scan, find_by_marker (T5)
│   └── lineage_tests.rs       ≤ 400  unit tests on fake snapshots
├── tests/
│   ├── lineage_macos.rs       ≤ 350  cfg(target_os = "macos")
│   ├── linux_subreaper.rs     ≤ 450  cfg(target_os = "linux"); own test binary, because the subreaper flag is process-wide
│   ├── lineage_windows.rs     ≤ 300  cfg(windows)
│   ├── freebsd_reaper.rs      ≤ 450  cfg(target_os = "freebsd"); own test binary, because the reaper status is process-wide
│   ├── escapes.rs             ≤ 450  cross-OS escape suite (T5)
│   └── escape_rate.rs         ≤ 260  #[ignore] harness for phase 13
└── Cargo.toml                 +3     [[test]] entries (the test-support feature is phase 01's, L01-01)
```

These match README section 3.2 `lineage/` plus `table.rs`, `attribution.rs` and `fake.rs`, which README K02 adds so that no file exceeds 500 lines. Test files stay at or under 500 lines as well (K34).

### 4.2 Interfaces

| Item | Signature (abbreviated) | Contract |
| --- | --- | --- |
| `TrackRoot` | `{ record_id: RecordId, root: ProcessIdentity, containment: ContainmentRecord, markers: MarkerSet, job: Option<Arc<Job>> (Windows), leaf: Option<Leaf> (Linux) }` | Built by the phase 03 supervisor from the committed record, or from a record that `register` took with an already-running identity (K11), whose `containment` is `ContainmentRecord::observed` and whose `job` and `leaf` are `None`. `job` is the record's own named job (K04), from `OwnedCommand`, `Job::from_duplicated` after a Windows reload, or `Job::open_named` after a restart. |
| `LineageTracker` | `trait: Send + Sync { fn track(&self, TrackRoot) -> io::Result<()>; fn untrack(&self, &RecordId); fn members(&self, &RecordId) -> Vec<ProcessIdentity>; fn settle(&self, &RecordId, Duration) -> bool; fn events(&self) -> Receiver<LineageEvent>; fn stats(&self) -> LineageStats; }` | `track` lists the root's existing descendants before it returns (the root ran before `commit` on Unix). `members` returns only live, identity-matching processes, root excluded. `settle` runs an immediate sweep of the record and returns `true` when it finished before the timeout. `events` can be taken once. |
| `LineageEvent` | `Discovered { record_id, process: ProcessIdentity, parent: Option<u32>, via: DiscoverySource }`, `Exited { record_id, process, status: Option<i32> }`, `Truncated { record_id }`, `Unattributed { process, reason }`, `Resync` | `Exited.status` is `Some` on Linux when this tracker reaped the process, and on Windows when the tracker pinned the process with a handle before it exited. It is never the exit code of a re-adopted record's root on Windows, which comes only from the task status file or is unknown (K05). `Resync` follows a full channel: the consumer re-reads `members` for every record. |
| `DiscoverySource` | `ForkEvent`, `ChildList`, `Group`, `Session`, `Cgroup`, `Reaper`, `Job`, `Reparented`, `Marker(MarkerHit)`, `Scan` | Recorded in the ledger member entry for audit. |
| `LineageStats` | `{ tracked_records, members, events_dropped, unattributed_alive, unattributed_zombies, reaped, sweep_ms_p99, scan_ms_last }` | Read by the phase 13 escape-rate harness (section 4.7) and, through phase 10's `process_list` reply, shown by `jcode processes list --scope all` (phase 10 L10-01, L10-06, L10-11). The 256-zombie warning is also logged. |
| `start` | `fn start(mode: Mode) -> io::Result<Arc<dyn LineageTracker>>`; `enum Mode { Daemon { instance: String }, Client }` | `Daemon` on Linux sets the subreaper and installs the cgroup root (section 4.4); on FreeBSD it acquires the reaper (section 4.8). `Client` never sets the subreaper and never reaps. Called once by the phase 03 supervisor host. |
| `scan` | `fn scan_once(&Table) -> ScanReport`; `fn find_by_marker(&MarkerSet) -> io::Result<Vec<ProcessInfo>>` | Section 4.6. |
| `FakeLineage` | `push(LineageEvent)`, `set_members(&RecordId, Vec<ProcessIdentity>)` | For phase 03 and 04 tests; behind feature `test-support`. |

Attribution (`attribution.rs`), first match wins:
1. Linux: the process is in the record's cgroup leaf (`Cgroup`). FreeBSD: its `pi_subtree` from `PROC_REAP_GETPIDS` equals the record root's pid (`Reaper`).
2. Windows: the process is in the record's job (`Job`).
3. Its pgid equals the record's pgid and the group is still owned (phase 01 section 4.7 step 2) (`Group`).
4. Unix: its sid equals the record's sid (`Session`).
5. Its parent is a tracked member or root of the record, seen alive with matching identity (`ForkEvent`, `ChildList` or `Reparented`).
6. Its environment holds `JCODE_PROCESS_OWNER=<record_id>`, or its argv or cwd matches the record's `MarkerSet` (`Marker`).
A process matching rules for two records goes to the record with the newest root start time that is not later than the process's own start time (the innermost owner).

### 4.3 macOS tracker (T2)

- One thread `jcode-lineage-kq` with one kqueue. Commands (`track`, `untrack`, `settle`) arrive on a channel and wake the thread through an `EVFILT_USER` event.
- `track(root)`: `EV_ADD | EV_CLEAR` with `EVFILT_PROC` and `NOTE_FORK | NOTE_EXIT` on the root, then a recursive `proc_listchildpids` walk from the root, registering each child the same way. A registration that fails with `ESRCH` means the process exited; it is skipped after its identity is checked.
- `NOTE_FORK` on P: `proc_listchildpids(P)`; each child not yet known is identified, registered, and immediately walked with `proc_listchildpids` itself. The immediate walk closes the window in which a new child forks before its own registration while it is still alive.
- `NOTE_FORK` on P that yields no new child (the child already exited), and `NOTE_EXIT` of any member: a **sweep** of the record: `proc_listpids(PROC_PGRP_ONLY, pgid)`, then `proc_listpids(PROC_PPID_ONLY, 1)` filtered to the daemon's uid and to start times not earlier than the record root's, each candidate checked with rules 3, 4 and 6 (environment via `snapshot::environ`, argv, cwd). Candidates no rule attributes, started within one second of the event, are emitted as `Unattributed { reason: OrphanNearFork }`, counted, and never signalled.
- `NOTE_EXIT` on a member: `Exited` with `status: None` (macOS cannot wait on non-children). kqueue drops the registration when the process exits.
- A periodic sweep every 500 ms walks `proc_listchildpids` of every member of records whose last sweep found a change in the previous 10 s, so a lost kevent is recovered.
- Residual: an intermediate that forks and exits between the `NOTE_FORK` on its parent and the tracker's `proc_listchildpids` of that parent is never seen; its child is attributed only by rules 3, 4 or 6.

### 4.4 Linux tracker (T3)

**Subreaper.** `start(Mode::Daemon)` calls `prctl(PR_SET_CHILD_SUBREAPER, 1)` once. The attribute survives the exec reload (man page above), so after a reload the new image is still the subreaper. Orphans of any descendant now reparent to the daemon instead of PID 1 or `systemd --user`.

**Cgroup root (K06).** `start(Mode::Daemon)` calls `CgroupRoot::detect()`, then `CgroupRoot::bootstrap_user_scope(instance)` when detection fails and `XDG_RUNTIME_DIR` is set, then `CgroupRoot::install`. Failure is logged once and tracking continues without cgroups. From then on `OwnedCommand` places each record's root in its own leaf `r-<record_id>` under the one delegated daemon scope (phase 01 section 4.6), and rule 1 attributes everything in that leaf. There is no per-session leaf, so ownership transfer and retention move no process.

**Exit watching.** One thread `jcode-lineage-pidfd` holds an epoll set of pidfds, one per tracked root and member up to 2048 (section 8 item 5), each opened through phase 01 `PidFd::open`, which verifies the start time after opening. A readable pidfd means the process exited.

**Discovery.**
- On each member exit: read `direct_children(self)` (`jcode_core::stdin_detect`, made `pub` by phase 01 L01-06). Processes that just reparented to the daemon appear here. Each one that is not claimed (below) is attributed with rules 1 to 6; with rule 5 its last known parent comes from the member table.
- A sweep every 500 ms for records with live members: `cgroup.procs` of the leaf when present, otherwise `direct_children` of every member, `/proc` group and session matches for the record's pgid and sid, then rule 6 for new processes whose parent is the daemon or PID 1.
- `settle` runs the same sweep at once.
- **Handoff sweep.** Descendants of user-handoff launches belong to no record, so the record sweeps above never see them. Every 500 ms, while `reap_claims::handoff_sessions()` is non-empty, the same sweep lists the daemon's direct children in state `Z` (zombie) from `direct_children(self)` and reaps each one that is unclaimed and whose sid is in that set, with `pidfd_open` then `waitid(P_PIDFD, ...)`. `handoff_sessions()` keeps the sid of a `HandoffRoot` after `reap_detached` releases its claim, for the daemon's lifetime (phase 01 section 4.2, `reap_claims`). The list is bounded by the number of handoff launches since the daemon started, and each entry is one integer.

**The safe reaping rule.** The tracker reaps process P with `waitid(P_PIDFD, pidfd, WEXITED | WNOHANG)` only when all of these hold:
1. P's parent is the daemon (P was reparented to the subreaper).
2. `reap_claims::claimant(P)` is `None`. Every `OwnedCommand` root is claimed before `commit` and released only after its own `Child` has been reaped; every `spawn_detached` child is claimed as `HandoffRoot`; the `inherited_children` startup snapshot is claimed as `InheritedSnapshot` (phase 01 section 4.2, phase 06 L06-04). So no PID that a `Child`, `reap_detached` or `inherited_children` waits on is ever waited here.
3. P was attributed to a tracked record (rules 1 to 6) while it was alive, or P is the root of a record that `register` took with an already-running identity (K11) and P is unclaimed, or P's sid is in `reap_claims::handoff_sessions()`, a sid of a `HandoffRoot` that is claimed now or was claimed earlier in this daemon's life (descendants of user-handoff launches, which used to reparent to PID 1 and must not pile up as zombies of the daemon; the usual launcher exits before its app does).
4. P's pidfd was opened while P was alive and identity-checked, so the wait cannot reach a reused PID. For a handoff descendant that the tracker never saw alive, the pidfd is opened on the zombie itself: an unreaped child's PID cannot be reused, so `pidfd_open` on a zombie whose parent is the daemon still names that process, and its start time is checked after opening.

What the rule excludes, and why each exclusion is safe:
- **Raw children.** A direct child that the daemon spawned with a plain `Command` (the allowlisted `bounded-one-shot` and `jcode-runtime` classes) has the daemon as parent from birth, keeps the daemon's pgid and sid unless it changed them, sits in the `daemon/` cgroup leaf, and carries no owner marker, so rules 1 to 6 never attribute it. Its own `Child` reaps it as today.
- **Re-adopted roots after a reload.** They are in the `inherited_children` snapshot (claimed), so that module stays their only reaper.
- **Roots registered with an already-running identity (K11).** `register` claims nothing (phase 01 section 4.2 `reap_claims` row). An `inherited_children` PID keeps its `InheritedSnapshot` claim, so the tracker never waits on it. An unclaimed one, such as a crashpad handler reparented to the daemon, has no other waiter, so condition 3 lets the tracker reap it and report its status once.
- **Never** `waitpid(-1)`, `waitid(P_ALL)`, `waitid(P_PGID)`, `SIG_IGN` for SIGCHLD or `SA_NOCLDWAIT`. The tracker installs no SIGCHLD handler; exits arrive through pidfds.
- **`ECHILD`** from the `waitid` means P has a live real parent again (it was not ours): close the pidfd and keep tracking by identity.
- **Handoff descendants after an exec reload.** Claims are in memory, so a reloaded image starts with an empty `handoff_sessions()`. Descendants of a pre-reload handoff that exit later become unattributed zombies (next bullet). A descendant that called `setsid` itself (a terminal's shell) has a new sid and is also unattributed.
- **Unattributed zombies** (reparented, never seen alive, unclaimed, sid not a handoff sid) are not reaped by the tracker, because such a zombie cannot be told apart from a raw `Command` child that has not yet been waited by its own `Child` (reaping it would steal that exit status). `LineageStats.unattributed_zombies` counts them; the next exec reload's `inherited_children` snapshot reaps them because the new image holds no `Child` for any PID, and init reaps any that remain when the daemon exits (K42). **Bound:** an unattributed zombie lives until the next exec reload or the daemon's exit, whichever comes first, and holds one PID slot meanwhile. The tracker does not cap the count; above 256 it logs one warning naming their pgids, so an operator can reload. L02-08 tests the bound. This is the price of never guessing.

**Reaping order.** The tracker reads `Exited.status` from the same `waitid` that reaps, so the status reaches the supervisor exactly once.

### 4.5 Windows tracker (T4)

- One thread `jcode-lineage-job` and one I/O completion port. Each record has its own named job and there is no per-session job (K04), so membership is per record. `track(root)` associates the record's job with the port (`JobObjectAssociateCompletionPortInformation`, key = a table index) and reads `JobObjectBasicProcessIdList` at once.
- A record re-adopted after a Windows reload arrives with its job from `Job::from_duplicated`; after a daemon restart a detached or retained record's job has no name (K04: a job name disappears when its last handle closes), so `Job::open_named` fails and the record is tracked by its ledger identities, markers and the sweep, not by a job. A job that `Job::from_duplicated` or `Job::open_named` returns may still be associated with the predecessor's completion port. Microsoft documents that one completion port can be associated with a job and that `CompletionPort = NULL` removes the current association (Windows 8 and newer, https://learn.microsoft.com/en-us/windows/win32/api/winnt/ns-winnt-jobobject_associate_completion_port). `track` therefore first calls `SetInformationJobObject(JobObjectAssociateCompletionPortInformation)` with a NULL `CompletionPort` to clear the old association, then associates this tracker's port with the record's key; the existing members are reported through `NEW_PROCESS` messages or, if either call fails, by the 500 ms PID-list sweep alone, which already covers lost messages. The first call's result is tolerated (a job with no association may refuse it).
- `JOB_OBJECT_MSG_NEW_PROCESS` (6): open a `ProcessHandle` for the PID (identity-checked), emit `Discovered { via: Job }`. `JOB_OBJECT_MSG_EXIT_PROCESS` (7) and `ABNORMAL_EXIT_PROCESS` (8): emit `Exited` with the exit code from `GetExitCodeProcess` on the pinned handle. A job keeps no exit codes (K05), so a member pinned only after it exited, or the root of a re-adopted record, gets `status: None`.
- Messages are not guaranteed, so a sweep every 500 ms re-reads the PID list of each tracked job (buffer grown until the list fits) and checks each pinned handle with `WaitForSingleObject(h, 0)`.
- Each member is pinned by its handle while tracked, so its PID cannot be reused under the tracker. Handles close on `Exited` or `untrack`.
- Processes started outside the job by another launcher are found only by argv markers in `scan` (section 2 limits).

### 4.6 Scan (T5)

- `scan_once` runs every `processes.scan_interval` (README 3.4, default 30 s) on every OS, the same tick phase 03 uses for periodic reconciliation, and on `Resync`.
- It takes `snapshot::enumerate(Detail::Basic)` of the daemon's uid, applies rules 3 to 5 against the member table, and reads `Detail::Full` (argv, cwd and, where visible, environment) only for candidates: processes whose parent is PID 1 or the daemon and whose start time is not earlier than the oldest tracked root. This bounds the cost to the orphans that could belong to a record.
- `find_by_marker(&MarkerSet)` reads `Detail::Full` of every same-uid process and returns those whose owner env, argv or cwd match. Phase 03 reconciliation calls it with `MarkerSet::owner(record_id)` for a record with `root: None`; it is not on a hot path.
- The scan never signals and never reaps.

### 4.7 Escape-rate harness for phase 13

`tests/escape_rate.rs`, `#[ignore]`, run as `cargo test -p jcode-process --test escape_rate -- --ignored --nocapture`.
- Environment: `JCODE_ESCAPE_RATE_N` (default 10000), `JCODE_ESCAPE_RATE_STRESS` (`none` or `cpu`; `cpu` starts the fixture `cpu-stress` with twice `available_parallelism()` threads for the run and kills it after).
- Each trial tracks a fixture root running `double-fork --setsid --scrub-env` (no marker, the worst case), waits for the root to exit, then compares the grandchildren with PPID 1 (macOS) or parent equal to the test process (Linux, subreaper set) against `members` of the record. On FreeBSD the trial compares the grandchildren that `PROC_REAP_GETPIDS` lists as `CHILD` of the test process (the reaper) with `members`. Every grandchild is killed by its identity at the end of its trial; the harness asserts no fixture process survives.
- Output: `target/escape-rate.json` with `{ os, os_version, cores, load_1m_start, load_1m_end, stress, n, caught, missed, unattributed_reported, signals_to_unattributed, cgroup_leaf: bool, reaper_subtree: bool }` (`reaper_subtree` is `true` on FreeBSD when the trial's reaper was acquired; the two K42 counts are read by phase 13 L13-21, K47; `signals_to_unattributed` must be 0), plus a second pass with `--argv-marker` to confirm marker attribution is 100 %.
- Proposed bar for phase 13 to confirm or change: 0 misses unstressed, at most 0.1 % stressed on macOS; 0 misses with a cgroup leaf on Linux; Linux without a leaf reports its rate as `Unattributed` and has no bar. FreeBSD: 0 misses, because the reaper list is complete for descendants created after `PROC_REAP_ACQUIRE`; a miss there is a bug.

### 4.8 FreeBSD tracker (T3, D15)

- **Reaper.** `start(Mode::Daemon)` calls `procctl(P_PID, 0, PROC_REAP_ACQUIRE, NULL)` once, then `PROC_REAP_STATUS` and checks `REAPER_STATUS_OWNED`. `EBUSY` (already a reaper, as after an exec reload) is success. Any other failure is logged once and tracking continues without a reaper, by group, session, marker and scan. `Mode::Client` never acquires. Only descendants created after the call are owned (F-3). The reaper status survives `exec`, so an exec reload keeps ownership with no work (K16 handoff unchanged), and it is not inherited by a child (jcode needs no child reaper).
- **Subtree id.** A record's root is a direct child of the daemon, so its pid is the subtree id. `track(root)` reads `PROC_REAP_GETPIDS` and attributes every entry flagged `VALID` whose `pi_subtree` equals the root pid (`Reaper`). Zombies are skipped except for the reaping rule below. The buffer is sized from `rs_descendants` of `PROC_REAP_STATUS` plus 64 and grown once when the kernel fills it.
- **Sweeps.** The tracker thread `jcode-lineage-reaper` runs one `kqueue`. It registers `EVFILT_PROC` with `NOTE_EXIT` on each root and member, so an exit wakes the thread within milliseconds, and it refreshes the `GETPIDS` table on every wake. `NOTE_TRACK` is not used (F-6). The thread's `kevent` timeout is 500 ms, which is the periodic sweep that recovers a lost event. A registration that fails with `ESRCH` means the process is gone and is skipped after its identity is checked.
- **Daemon death.** The kernel keeps the descendants under init (F-1). After the next start they are found by the ledger, then by marker rule 6 and by `scan.rs`, and they do not carry the new daemon's `pi_subtree`.
- **Safe reaping rule.** The tracker reaps process P with `waitid(P_PID, P, WEXITED | WNOHANG)` only when all of these hold:
  1. `GETPIDS` lists P as `VALID`, `CHILD` and `ZOMBIE`. A non-child entry can name a reused pid (section 3.2), so it is never waited.
  2. `reap_claims::claimant(P)` is `None`. This is the same claim rule as on Linux: `OwnedCommand` roots, `HandoffRoot` children and the `inherited_children` snapshot stay with their own waiters. tokio on FreeBSD waits only its own children by PID (section 3.1), so the claim is what keeps the tracker off them.
  3. P was attributed to a tracked record (`pi_subtree` rule or rules 3 to 6) while alive, or P is the root of a record that `register` took with an already-running identity (K11) and is unclaimed, or P's sid equals the pid of a claimed `HandoffRoot`.
  4. P's `ki_start` identity was read from the same `GETPIDS` pass and re-checked (`identity::matches`) just before the wait.
  `ECHILD` means someone else reaped it: drop the entry. Never `waitpid(-1)`, `waitid(P_ALL)`, `waitid(P_PGID)`, `SIG_IGN` for SIGCHLD or `SA_NOCLDWAIT`. An orphan zombie that matches none of the conditions (a descendant of a raw `Command` child, never seen alive) is counted in `unattributed_zombies`, not reaped, and left to the next exec reload's `inherited_children` snapshot, as on Linux.
- **Reaping trigger.** With the `tokio` feature the daemon forwards a `signal(SignalKind::child())` stream into the tracker's command channel, which wakes the thread; the thread's own 500 ms `kevent` timeout is the fallback, and a pass runs at least once a second. Without the feature only the timeout runs. tokio registers SIGCHLD through `signal-hook-registry`, which chains handlers, so the stream does not disturb tokio's own reaper (section 3.1).
- **Unattributed.** A `GETPIDS` entry whose `pi_subtree` matches no record, that is not a raw child of the daemon, is reported `Unattributed { reason: NoRecord }`, counted, and never signalled. A descendant that `PROC_REAP_KILL` reports in `rk_fpid` (changed uid or gid) is reported the same way with reason `Denied`.
- **Termination.** `terminate` (phase 01 section 4.7) calls `signal::kill_subtree(root.pid, ..)`. This crate only attributes and reaps.

## 5. Tasks and sequencing

| Task | Milestone | Files (budget) | Work | Acceptance |
| --- | --- | --- | --- | --- |
| L02-01 | T1 | `lineage/mod.rs` (240), `lineage/table.rs` (320), `Cargo.toml` (+2) | Trait, events, `TrackRoot`, `Mode`, member table with identity checks, 1024 cap and a bounded channel (4096 events, then `Resync`). OS backends return `Unsupported` until T2 to T4. | All OSes: `lineage_tests::cap_emits_truncated_once`, `lineage_tests::full_channel_emits_resync`, `lineage_tests::members_excludes_root_and_dead`. |
| L02-02 | T1 | `lineage/attribution.rs` (220), `lineage_tests.rs` (400) | Rules 1 to 6 and the innermost-owner tie-break on `ProcessInfo` values. | All OSes: `lineage_tests::group_rule_requires_owned_group`, `lineage_tests::ppid_chain_attributes_grandchild`, `lineage_tests::innermost_record_wins`, `lineage_tests::marker_rule_uses_owner_env_and_argv`. |
| L02-03 | T1 | `lineage/fake.rs` (160) | `FakeLineage` for phases 03 and 04, behind phase 01's `test-support` feature (K02). | All OSes: `lineage_tests::fake_delivers_pushed_events`; phase 03 O3 tests compile against it. |
| L02-04 | T1 | patch through root: `architecture/process-supervision-ownership.json` records, rendered headers | Owner records for every file of 4.1. | `python3 -m scripts.architecture.check` with one `--only` per file of 4.1 exits 0 on Linux CI. |
| L02-05 | T2 | `lineage/macos_kqueue.rs` (460), `tests/lineage_macos.rs` (350), `scripts/ci_test_cohorts.json` (entry for `lineage_macos`) | Section 4.3. | macOS: `lineage_macos::tree_of_three_levels_discovered`, `lineage_macos::child_forked_before_track_is_listed`, `lineage_macos::double_fork_tracked_unstressed` (100 trials of `double-fork --setsid --scrub-env`, at least 99 caught; misses printed), `lineage_macos::exit_events_reported`. |
| L02-06 | T2 | same files | Sweeps and the deterministic residual: the test lets the fixture's intermediate exit before `track` is called. | macOS: `lineage_macos::late_track_finds_grandchild_in_group` (no `setsid`: found by `Group`), `lineage_macos::late_track_finds_marked_grandchild` (`--setsid --argv-marker`: found by `Marker`), `lineage_macos::late_track_misses_only_unmarked_setsid_grandchild` (`--setsid --scrub-env`: not a member, reported `Unattributed`), which pins the residual to exactly the documented case. |
| L02-07 | T3 | `lineage/linux_subreaper.rs` (460), `tests/linux_subreaper.rs` (450), `scripts/ci_test_cohorts.json` (entry for `linux_subreaper`) | Subreaper, pidfd epoll, discovery, cgroup root install. | Linux: `linux_subreaper::reparented_grandchild_attributed_and_reaped` (setsid double fork with owner env), `linux_subreaper::setsid_escape_found_by_marker`, `linux_subreaper::subreaper_survives_exec` (the fixture mode `subreaper --exec-self`, listed in phase 01 L01-15, sets it, execs itself and prints `PR_GET_CHILD_SUBREAPER`, which the test asserts is `1`). |
| L02-08 | T3 | same files | The safe reaping rule. | Linux, 500 iterations each, while an escaping grandchild of a tracked record exits in the same millisecond: `linux_subreaper::never_steals_tokio_child_status` (a raw `tokio::process::Command` child exits 7; `wait().await` returns 7), `linux_subreaper::never_steals_std_child_status` (std child exits 9 and is waited 2 s later; `wait()` returns 9), `linux_subreaper::owned_root_status_reaches_owned_child` (exit 11 through `OwnedChild::wait`), `linux_subreaper::inherited_snapshot_not_reaped`, `linux_subreaper::unattributed_zombie_left_alone` (a `double-fork --setsid --scrub-env` grandchild exits with no cgroup leaf: `stats().unattributed_zombies == 1`, and its PID is still in state `Z` after three sweeps, 1.5 s, with no signal sent), `linux_subreaper::unattributed_zombie_reaped_after_exec` (the same zombie; the harness then re-execs itself, as phase 06 L06-04 does, and calls `inherited_children::start()`: the PID is gone within 1 s and the new image's `unattributed_zombies` is 0, which proves the K42 bound), `linux_subreaper::handoff_descendants_reaped` (the `spawn_detached` root exits and is reaped by `reap_detached` first, then its setsid-session descendant exits later; within 1.5 s (three sweeps) no zombie remains, and `handoff_sessions()` still lists the sid), `linux_subreaper::registered_running_root_reaped_once_when_unclaimed` and `linux_subreaper::registered_running_root_left_to_inherited_claim` (K11). |
| L02-09 | T3 | same files, `scripts/ci_test_cohorts.json` (one entry, through root) | Cgroup path (K06). Add a cohort entry with `step: cgroup-delegated` for the cgroup test. | In the phase 00 L00-10 `cgroup-delegated` step (`JCODE_REQUIRE_CGROUP_DELEGATION=1`, where the test fails instead of skipping without delegation): `linux_subreaper::unmarked_double_fork_attributed_by_cgroup` (`--setsid --scrub-env`, always found, from the record's own leaf). Default step: `linux_subreaper::unmarked_double_fork_reported_unattributed_without_cgroup`. |
| L02-10 | T4 | `lineage/windows_job.rs` (380), `tests/lineage_windows.rs` (300), `scripts/ci_test_cohorts.json` (entry for `lineage_windows`) | Section 4.5. | Windows: `lineage_windows::grandchild_discovered_within_one_second`, `lineage_windows::exit_reported_with_code`, `lineage_windows::lost_message_recovered_by_sweep` (the test disassociates the port before the fork). |
| L02-11 | T4 | same files | Nested jobs. | Windows: `lineage_windows::nested_job_members_listed` (fixture `nested-job`; records whether the parent job's PID list includes the nested job's process, and asserts discovery either way, through the list or through `NEW_PROCESS`), `lineage_windows::breakaway_attempt_stays_member`. |
| L02-12 | T5 | `lineage/scan.rs` (360) | Section 4.6. | All OSes: `escapes::find_by_marker_finds_orphan_by_owner_env` (Linux, macOS), `escapes::find_by_marker_finds_orphan_by_argv` (all), `lineage_tests::scan_reads_full_detail_only_for_candidates` (fake snapshot of 2000 processes, at most the candidate count of full reads). |
| L02-13 | T5 | `tests/escapes.rs` (450) | Cross-OS escape suite, each case ending with `terminate` over the record plus `members` and asserting no fixture process remains: `setsid-escape`, `double-fork` with and without `setsid`, env scrubbed with argv marker, `fork-storm` during termination; Windows `breakaway` and `nested-job`. | macOS, Linux, Windows CI: `escapes::*` pass; the unmarked setsid double fork is asserted on Linux with a cgroup leaf and on Windows, and measured (printed) on macOS and on Linux without a leaf. |
| L02-14 | T5 | `tests/escape_rate.rs` (260) | Section 4.7. | macOS and Linux CI run it once with `JCODE_ESCAPE_RATE_N=200` as a smoke test: the JSON file exists, `caught + missed == n`, no fixture survives. |
| L02-15 | T5 | `crates/jcode-process/src/lib.rs` (+4) | Re-export `lineage::{LineageTracker, LineageEvent, TrackRoot, start}`. | `cargo doc -p jcode-process --no-deps` on all OSes. |
| L02-16 | T4 | `lineage/windows_job.rs`, `tests/lineage_windows.rs` (within their budgets) | Re-adopted jobs (K04, K05): `track` of a record whose job came through `Job::from_duplicated` (or `Job::open_named` while a handle exists). | Windows: `lineage_windows::readopted_job_members_tracked` (a fixture owner creates a job with a grandchild, associates it with its own port, duplicates the handle into the test process and exits; the test then calls `track`, which clears the old association with a NULL port and associates the tracker's port; it asserts both calls succeed on Windows 10 and later and that the existing grandchild is reported through `NEW_PROCESS` or the sweep within 1 s. A second case, `lineage_windows::second_association_without_clearing_recorded`, associates a second port without clearing, records the result and asserts the grandchild is still discovered by the sweep), `lineage_windows::readopted_root_exit_status_is_none` (K05). |
| L02-17 | T3 | `lineage/freebsd_reaper.rs` (460), `tests/freebsd_reaper.rs` (450), `Cargo.toml` (+1 `[[test]]`), `scripts/ci_test_cohorts.json` (entry for `freebsd_reaper` that lists `freebsd`) | Section 4.8: acquire, subtree attribution, kqueue thread, sweeps, `Unattributed`. Uses phase 01 `freebsd_abi.rs` and `snapshot`. | FreeBSD VM job of phase 00 L00-11 (15.1, user `jcodeci`): `freebsd_reaper::acquire_reports_owned_and_ebusy_is_success`, `freebsd_reaper::tree_of_three_levels_attributed_by_subtree`, `freebsd_reaper::setsid_double_fork_attributed_without_marker` (`double-fork --setsid --scrub-env`, always found), `freebsd_reaper::exit_wakes_within_100ms`, `freebsd_reaper::child_forked_before_acquire_is_not_owned` (F-3), `freebsd_reaper::client_mode_never_acquires`. |
| L02-18 | T3 | same files | The safe reaping rule and trigger of section 4.8. | FreeBSD VM, 500 iterations each, while an escaping grandchild of a tracked record exits in the same millisecond: `freebsd_reaper::never_steals_tokio_child_status` (a raw `tokio::process::Command` child exits 7; `wait().await` returns 7), `freebsd_reaper::never_steals_std_child_status` (exit 9, waited 2 s later), `freebsd_reaper::owned_root_status_reaches_owned_child` (exit 11), `freebsd_reaper::inherited_snapshot_not_reaped`, `freebsd_reaper::unattributed_zombie_left_alone`, `freebsd_reaper::handoff_descendants_reaped`, `freebsd_reaper::adopted_zombie_reaped_within_1s` (no zombie remains after the SIGCHLD stream and the timer), `freebsd_reaper::non_child_entry_is_never_waited` (a fake `GETPIDS` entry without `CHILD`), `freebsd_reaper::registered_running_root_reaped_once_when_unclaimed` and `freebsd_reaper::registered_running_root_left_to_inherited_claim` (K11). |
| L02-19 | T3 | same files | Daemon-side limits as tests, using the fixture mode `reaper [--exec-self]` that phase 01 L01-15 provides. | FreeBSD VM: `freebsd_reaper::reaper_survives_exec` (the fixture runs `reaper --exec-self`: it acquires, execs itself, and `PROC_REAP_STATUS` still reports `REAPER_STATUS_OWNED`), `freebsd_reaper::dead_reaper_leaves_descendants_under_init` (F-1: the fixture `reaper` forks a `double-fork` grandchild and is killed with SIGKILL; its grandchild is alive and its `ppid` is 1; the test then finds it with `scan::find_by_marker`), `freebsd_reaper::killed_changed_uid_descendant_is_unattributed_not_signalled` (a fake `rk_fpid`; the measured F-3 is phase 13's). |
| L02-20 | T5 | `tests/escapes.rs`, `tests/escape_rate.rs` (within their budgets) | Run the cross-OS suite and the harness on FreeBSD: the unmarked setsid double fork is asserted (not only measured) because the reaper list is complete. Measure F-2: a `fork-storm` fixture under `terminate`, counting processes that survive one `kill_subtree` pass. | FreeBSD VM: `escapes::*` pass; `escape_rate` smoke run (`JCODE_ESCAPE_RATE_N=200`) writes its JSON with `reaper_subtree: true` and `missed == 0`; `escapes::fork_storm_single_pass_escapes_measured` prints the survivor count per pass (it must be 0 on 15.1 and is only printed on 14.5, which phase 13 runs in its `freebsd` job, L13-30). |

Order: L02-01 to L02-04 (T1). Then L02-05 and L02-06, L02-07 to L02-09, L02-10, L02-11 and L02-16, and L02-17 to L02-19, in four lanes. Then L02-12 to L02-15 and L02-20 (T5).

## 6. Parallel lanes, dependencies and locks

| Lane | Tasks | Needs | Locks |
| --- | --- | --- | --- |
| A contract | L02-01 to L02-04 | X1 | `lineage/mod.rs`, `table.rs`, `attribution.rs`, `fake.rs` |
| B macOS | L02-05, L02-06 | T1, X2 | `lineage/macos_kqueue.rs`, `tests/lineage_macos.rs` |
| C Linux | L02-07 to L02-09 | T1, X2 | `lineage/linux_subreaper.rs`, `tests/linux_subreaper.rs` |
| D Windows | L02-10, L02-11, L02-16 | T1, X2 | `lineage/windows_job.rs`, `tests/lineage_windows.rs` |
| F FreeBSD | L02-17 to L02-19 | T1, X2, phase 00 L00-11 | `lineage/freebsd_reaper.rs`, `tests/freebsd_reaper.rs` |
| E closure | L02-12 to L02-15, L02-20 | T2, T3, T4 | `scan.rs`, `tests/escapes.rs`, `tests/escape_rate.rs`, `lib.rs` (shared with phase 01 and 03: re-export lines only, announced to both) |

`Cargo.toml` and `Cargo.lock` changes go through phase 01 as integrator. The fixture binary is phase 01's; this phase uses its modes and adds none.

## 7. Configuration, migration, rollback and data scope

- Configuration: none new. The full scan uses `processes.scan_interval`. The 500 ms sweep, 1024 member cap, 4096-event channel and 256-zombie warning are constants named in `table.rs`, and phase 13 measures them.
- `processes.supervision = false` (D14, phase 03) means `start` is not called: no subreaper, no reaper acquire on FreeBSD, no tracking, no reaping. Setting it back on does not start the tracker in the running daemon; it starts at the next daemon start. Nothing else here depends on the tracker: the spawn marker is still injected, containment is still created, and `scan::find_by_marker` (called by phase 03 `live_members` and reconciliation) still runs while off and after a live re-enable. So after re-enable, marked descendants that escaped during the off period are found by the marker search and terminated at the next reconciliation (proved by phase 12 `kill_switch::reenable_finds_marked_escapee_started_while_off`). The limit: an escapee started while off that scrubbed its marker and left the record's containment is not recovered, because only the tracker (subreaper, FreeBSD reaper, fork events) would have caught it. D14 and phase 13's residual-risk register state it.
- Data: the tracker writes nothing to disk. Members reach the ledger through phase 03.
- Migration: none. Rollback: revert T2, T3 or T4 alone; the tracker for that OS returns `Unsupported`, `start` logs it once, and phase 03 falls back to group, job and scan attribution.

## 8. Failures, races, cancellation and security

1. **Stolen exit status.** Excluded by the reaping rule (section 4.4) and proved by L02-08 under concurrent exits.
2. **PID reuse.** Linux pidfds and Windows handles pin each member; macOS checks the start time before every emit and before every signal (phase 01). kqueue idents are PIDs, so an event for a reused PID is dropped when the identity no longer matches.
3. **macOS double-fork race.** Stated in section 2, deterministic in L02-06, measured in section 4.7.
4. **Event loss.** kqueue, epoll and the completion port can all miss or coalesce. Each backend sweeps every 500 ms and the scan runs every `scan_interval`; a full channel produces `Resync`.
5. **Fork storms and descriptors.** The 1024 cap emits `Truncated` once; termination then relies on group, cgroup or job (phase 03 section 1). kqueue registrations and Windows handles use no file descriptors from `RLIMIT_NOFILE`, but Linux pidfds do, and the process raises its soft limit only to 8192 (`src/cli/startup.rs:145`). The Linux tracker therefore holds at most 2048 pidfds. Members beyond that are tracked by identity, their exits are found by the 500 ms sweep, and a pidfd is opened (and identity-checked) only at the moment such a member is reaped.
6. **Tracker thread stall.** A blocked thread delays discovery but never termination: `terminate` still signals group, cgroup or job. `stats().sweep_ms_p99` exposes stalls.
7. **Shutdown.** `untrack` of every record and drop of the tracker close the kqueue, epoll set, pidfds, handles and port. The subreaper flag stays for the process lifetime, which is the intent across reloads.
8. **FreeBSD reaper hazards.** A reaper that never waits piles up zombies, so the tracker's sweep (section 4.8) is required, not optional; L02-18 proves no zombie remains after one second. A wait on a non-child pid could reach a reused pid, so only `CHILD` entries are waited. A pid in `GETPIDS` can be reused between the table read and the wait, so identity is re-checked first. A daemon crash leaves descendants under init (F-1); the next start finds them by ledger, marker and scan. `NOTE_TRACKERR` never matters, because kqueue is a wake-up and the table is the truth (F-6).
9. **Security.** Only same-uid processes are read. Marker values are record ids, not secrets. Environment reads go through phase 01 `snapshot::environ`, which returns `None` where the OS hides it.

## 9. Surface contracts and acceptance

| Surface | Contract | Proof |
| --- | --- | --- |
| macOS | fork-event tracking with sweeps; residual limited to unmarked setsid double forks | L02-05, L02-06, L02-13, L02-14 |
| Linux | subreaper discovery, never-stealing reaper, complete attribution with a cgroup leaf | L02-07 to L02-09, L02-13, L02-14 |
| Windows | per-record job membership (K04), nested jobs, breakaway blocked, re-adopted jobs, no exit code for a re-adopted root (K05) | L02-10, L02-11, L02-13, L02-16 |
| FreeBSD | reaper-subtree membership for every descendant created after `PROC_REAP_ACQUIRE`, never-stealing reaping, limits F-1, F-2, F-3, F-6 measured | L02-17 to L02-20 |
| Phase 03 supervisor | events, members, marker search | L02-01 to L02-03, L02-12 |
| Phase 04 shell | `members` and `settle` for residual adoption | L02-01, L02-05, L02-07 |
| Phase 10 CLI | `LineageStats` in the `process_list` reply and the last line of `jcode processes list --scope all` | phase 10 (L10-01, L10-06, L10-11) |
| Phase 13 | escape-rate JSON | L02-14 |

## 10. Header policy and extraction ledger

Every file in section 4.1 is new, at most 460 lines, and carries the version-1 header with the inbound tree (reusable module). No existing file is edited except `crates/jcode-process/src/lib.rs` (phase 01's, re-export lines) and `crates/jcode-process/Cargo.toml` (phase 01's, through the integrator).

| Existing file | Lines | Decision | Owner after |
| --- | ---: | --- | --- |
| `crates/jcode-process/src/lib.rs` | at most 120 (phase 01 budget) | Add four re-export lines | phase 01 |
| `crates/jcode-process/Cargo.toml` | at most 70 (phase 01 budget) | Add `[[test]]` entries; the `test-support` feature is phase 01's (L01-01, K02) | phase 01 |
| `crates/jcode-base/src/inherited_children.rs` | 196 | Not edited here; phase 06 L06-04 adds the `reap_claims` claim the reaping rule needs | phase 06 |

## 11. Handoffs and completion gates

### 11.1 Completion gates

- **T1:** L02-01 to L02-04 merged; contract tests pass on macOS, Linux, Windows and the FreeBSD VM job. Phase 03 O3 and phase 04 B2 may start.
- **T2, T3, T4:** their tasks (T3 includes L02-17 to L02-19) merged and their tests passing on their OS in CI, FreeBSD in the L00-11 VM job.
- **T5:** L02-12 to L02-15 and L02-20 merged; `escapes::*` pass on macOS, Linux, Windows and FreeBSD CI; the smoke run of `escape_rate` writes its JSON. F10 is closed. Phase 03 O4, phase 04 B6 (L04-22) and phase 06 V1 may start.

### 11.2 README and contract changes requested

README K02 settles C1 and C4 (`table.rs`, `attribution.rs`, `fake.rs`, and the `test-support` feature, which phase 01 creates). README K42 and section 3.2 settle C2 and C3 (five events, six methods, and the Linux `Unattributed` residual).

| ID | Change | Evidence |
| --- | --- | --- |
| C1 | README 3.2 `lineage/`: add `table.rs`, `attribution.rs`, `fake.rs`. | Budgets in section 4.1 |
| C2 | README 3.3: `LineageTracker` has `track`, `untrack`, `members`, `settle`, `events`, `stats`; `LineageEvent` adds `Truncated`, `Unattributed` and `Resync`. | Phase 03 cap of 1024; phase 04 `RESIDUAL_SETTLE`; section 4.4 |
| C3 | README D10 Linux: escapes without a delegated cgroup and without a marker are reported `Unattributed`, not attributed; unattributed zombies wait for the next reload. | Section 4.4 |
| C4 | `jcode-process` gains the feature `test-support`. | `FakeLineage` for phases 03 and 04 |

### 11.3 Handoffs

- **Phase 01:** `freebsd_abi.rs`, `signal::kill_subtree` and `snapshot/freebsd.rs` (its L01-24 to L01-26); `reap_claims` (its L01-14 and L01-22), `CgroupRoot::install` and `active`, `PidFd`, `ProcessHandle`, `snapshot::environ`, `ContainmentRecord::observed` (K11), `Job::from_duplicated` and `Job::open_named` (K04), the `test-support` feature (K02), fixture modes of L01-15.
- **Phase 03:** calls `start(Mode::Daemon { instance })` in the supervisor host, builds `TrackRoot` at `commit`, at `register` with an already-running identity (K11) and at re-adoption, consumes events into `members`, calls `find_by_marker` when reconciling a record with `root: None`, and passes `members` into `TerminationTarget`.
- **Phase 04:** `members` and `settle` in the residual rule (B2); `escapes.rs` cases are the base for L04-22.
- **Phase 06:** L06-04 claims the `inherited_children` snapshot; crashpad attribution uses `Discovered` when present and its own correlation otherwise.
- **Phase 00:** the L00-10 `cgroup-delegated` step also runs the L02-09 cohort entry, and the L00-11 FreeBSD VM job runs the `freebsd_reaper` test binary through a cohort entry that lists `freebsd`.
- **Phase 13:** runs `escape_rate` with N = 10000, stressed and unstressed, on macOS, on Linux with and without a leaf, and on FreeBSD 15.1 and 14.5, and sets the bar. For FreeBSD it also reads the F-1, F-2, F-3 and F-6 measurements of L02-19 and L02-20 for its residual-risk register. `reaper_subtree` is written by L02-14 and is part of the K47 JSON; L13-21 adds only the two K42 counts.
