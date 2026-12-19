# 06 FreeBSD research (D15)

Sources: downloaded FreeBSD sources and man pages read as untrusted data; each claim is tagged V (VERIFIED, read in source or man page) or I (INFERRED). Baseline commit 314c250d67.

## A. Repo baseline: build, ship and process code
### jcode FreeBSD build and process-code digest (baseline 314c250d67)

### 1. CI and release

- **VM action:** both jobs use `vmactions/freebsd-vm@v1` on an `ubuntu-latest` runner, which boots a QEMU guest. FreeBSD release is `"15.1"`, with `usesh: true`, `mem: 6144`, `cpu: 4`. VERIFIED (release.yml:802-810, freebsd-smoke.yml:49-56).
- **Packages:** `pkg install -y rust cmake gmake pkgconf bash git`. The project is described as OpenSSL-free (rustls + aws-lc-rs). VERIFIED (release.yml:812, freebsd-smoke.yml:60).
- **Target:** there is no `--target` flag and no cross-compile. The build is native inside the guest, so the triple is the host `x86_64-unknown-freebsd`. The job is named "Build (x86_64-unknown-freebsd)". VERIFIED (release.yml:776).
- **Release job `build-freebsd`** (release.yml:775-864):
  - It builds only; there are no tests. VERIFIED.
  - Commands: `cargo build --locked --release -p jcode --bin jcode`, then `./target/release/jcode --version`, then `cmp` on Cargo.lock. VERIFIED (release.yml:838-846).
  - It is `continue-on-error: true`, with a 180-minute timeout. It is never awaited by the publish step, and `finalize` passes `--allow-missing freebsd-x86_64`. VERIFIED (release.yml:779-786, 988-989).
  - It tars the binary into `jcode-freebsd-x86_64.tar.gz` and uploads it with `gh release upload --clobber`. VERIFIED (release.yml:850-864).
  - It needs `[create-release, recovery-preflight]`. VERIFIED.
  - Env vars set in the VM: `JCODE_RELEASE_BUILD=1`, `JCODE_CI_BUILD=1`, `CARGO_BUILD_JOBS=3`. The justrust remote builder is not used: "justrust has no FreeBSD client". VERIFIED (release.yml:827-838).
- **`freebsd-smoke.yml`:**
  - Triggers: `workflow_dispatch` (optional `release` input), `push` limited to path `.github/workflows/freebsd-smoke.yml`, and a weekly cron `0 7 * * 1` (Mondays 07:00 UTC). It does not run on ordinary PRs or pushes. VERIFIED (freebsd-smoke.yml:19-30).
  - Build: `cargo build --locked [--release] -p jcode --bin jcode`, then `--version`. VERIFIED.
  - Tests do run in the VM, but only a narrow set:
    - `cargo test --locked -p jcode-base --lib --no-run`
    - `cargo test --locked -p jcode-base --lib -- --nocapture platform`
    - This covers `jcode-base` tests whose names match "platform". Nothing from jcode-app-core, the bash tool, background tasks, or reload is run on FreeBSD. VERIFIED.
  - Timeout is 120 minutes. VERIFIED.
- **Other workflows:** `ci.yml` has 0 freebsd mentions. VERIFIED. Other mentions:
  - RELEASING.md:68, 190, 214: FreeBSD is not in the preview platform set.
  - scripts/verify_public_release.py:16 lists `freebsd-x86_64`.
  - tests/test_public_release_builds.py:31 and tests/test_release_recovery.py check the freebsd job's wiring.
  - changelog/v0.93.0.json:16: "jcode builds on FreeBSD". VERIFIED.

### 2. Process code on FreeBSD

There are no `target_os = "freebsd"` branches in process code. The only FreeBSD cfg is in `jcode-codemode`. VERIFIED by grep.

**FreeBSD-specific mentions**
- crates/jcode-codemode/Cargo.toml:24: `[target.'cfg(not(target_os = "freebsd"))'.dependencies]`, because rquickjs-sys has no FreeBSD bindings.
- crates/jcode-codemode/src/lib.rs:23, 28, 93, 106, 134 and engine.rs:1: codemode is compiled out on FreeBSD, and `AVAILABLE=false`.
- crates/jcode-base/src/platform.rs:208: a comment on casting `rlim_cur` for FreeBSD `i64`. The code is in a `cfg(unix)` block.
- crates/jcode-base/src/auth/cursor.rs:236: other Unix follows the XDG layout.
- sdk/typescript/test/launch.test.ts:13: no FreeBSD npm binary package.

**Generic `cfg(unix)` (compiles and runs on FreeBSD)** (all VERIFIED)
- platform.rs:139, 175, 193 (rlimit), 251 (`is_process_running` via `kill(pid,0)`), 291 (`signal_detached_process_group` via `kill(-pid)`), and further cfg(unix) blocks at 354-500.
  - The zombie check at platform.rs:255 is `cfg(target_os="linux")` only. On FreeBSD a zombie counts as running.
- bash.rs: `cfg(unix)` throughout (12-44, 580-1415).
  - `pre_exec` + `libc::setsid()` at bash.rs:657-660.
  - `cfg(not(unix))` is the Windows fallback.
- background.rs:1598 is `cfg(unix)`. I did not read it, so I don't know what it does.
- server/reload_state.rs: `reload_process_alive` (`kill(pid,0)` with EPERM treated as alive) is `cfg(unix)` at 172-188. Further `cfg(unix)` at 781, 806, 956. server/reload_recovery.rs:84 is `cfg(unix)`.
- session_window.rs:40-60 `close_clients` (SIGUSR1) is `cfg(unix)`.
- src/cli/dispatch.rs: `cfg(unix)` at 172, 224, 1135-1187, 1441, 1489, 1539, with a `not(unix)` branch at 1494. This is the daemon launch.
- jcode-sdk/src/launch.rs: `cfg(unix)` at 8, 20, 412, 517-630. launch.rs:677-691 is macos / windows / `not(any(macos, windows))`, so FreeBSD takes the generic branch there.
- tool/lsp.rs:688 and tool/plugin_mcp_refresh.rs:266 are `cfg(unix)`.
- Browser managed session: `all(unix, not(macos))` at tool/browser.rs:864, 997, 1165, so FreeBSD is treated like Linux. browser.rs:1218 is `cfg(unix)`.

**Linux-only with a stub or no-op fallback (compiles, but degrades silently on FreeBSD)** (all VERIFIED)
- server/reload_state.rs:311-331: `cfg(linux)` uses inotify and `/proc/{pid}` for the reload handoff. The `not(linux)` branch is a fixed 100 ms sleep. Reload still works but is poll-timed.
- claude_live.rs:15, 152-186, 187-230: `linux_process_identity`, pidfd (`SYS_pidfd_open`), and a `/proc` start-time check.
  - On `not(linux)`, `process_identity_matches` returns `false` (line 182-184).
  - So live Claude session handoff never matches on FreeBSD, and it is rejected rather than failing to compile.
- base/browser.rs:1874-1928: browser running detection uses `/proc`. Line 1920 and line 2000 are `not(any(linux, macos, windows))` and return `false`. On FreeBSD a browser always looks "not running", and `launch_browser_detached` returns false, so it never launches a browser.
- core/stdin_detect.rs:9-18: `is_waiting_for_stdin` returns `StdinState::Unknown` on other platforms. The Linux module is at 22 and macOS libproc is at 258.
- build-support/src/prune.rs:383 (Linux `/proc`), 400 (macOS `proc_listallpids`), 436 (`not(any(linux, macos))`). The fallback returns None, meaning "unknown, which executables are running".
- tool/bridge_reload.rs:108-160: `listener_pid` is linux / macos / else. `running_launch` is `/proc`, with a `not(linux)` stub. This is the browser bridge.
- tool/desktop_selfdev.rs:275-411: `linux || macos`, with a `not(any(linux, macos))` branch.
- scratch_maintenance.rs:161 and 178: `cfg(linux)` / `cfg(not(linux))` split. INFERRED: the `not(linux)` side is a fallback. I did not read the bodies.

**macOS-only**
- `proc_pidinfo` at base/browser.rs:569-615, and a `cfg(macos)` block around it. VERIFIED that it is cfg-gated. INFERRED that FreeBSD compiles it out.
- `libproc` in stdin_detect.rs:258 and prune.rs:400.
- Power assertion: platform.rs:3 and 110 have a `not(macos)` stub, which FreeBSD gets.

I found no hard compile blockers. The nearest were `libc::proc_*` and `SYS_pidfd_*`, and all are cfg-gated to macOS or Linux. This rests on the fact that the release VM builds `-p jcode` (the binary) on FreeBSD, and on the commit titled "jcode builds on FreeBSD" in changelog/v0.93.0.json:16. I did not build it myself.

### 3. Cargo.toml dependencies

- **libc:** `0.2` in many crates (Cargo.toml:171, jcode-base:45, jcode-app-core:44, jcode-core:10, jcode-sdk:16, jcode-storage:11, and others). Locked at 0.2.191. VERIFIED.
- **nix:** it is not a direct dependency in any Cargo.toml I grepped. Cargo.lock holds nix 0.29.0 and 0.31.3, so it is transitive. INFERRED. I did not check which crate pulls it in.
- **sysinfo:** not present. VERIFIED by the `sysinfo` grep over `*.rs` and `Cargo.toml` files.
- **cfg-target dependency blocks:**
  - root Cargo.toml:259 `cfg(unix)`: jcode-harness-api-server, which FreeBSD gets.
  - Cargo.toml:262 windows-sys, Cargo.toml:265 macos (global-hotkey, objc2, and others).
  - jcode-codemode: `not(freebsd)`.
  - jcode-companion:25 and jcode-voice:38 are `cfg(linux)` only.
  - jcode-build-support:18 pulls libc on macOS only. Its prune code uses `libc::` elsewhere, but it is in `cfg(macos)` blocks.

### 4. Process start time and identity on non-Linux, non-macOS Unix

- Linux: `/proc/{pid}/stat` field 22 (clock ticks). The code is `linux_process_identity` at claude_live.rs:153-173.
- Everything else: `process_identity_matches` returns `false` unconditionally (claude_live.rs:182-184). VERIFIED. There is no start-time or boot-time lookup on FreeBSD.
- `is_process_running` (platform.rs:251-267) is only `kill(pid,0)` plus an ESRCH check. There is no PID-reuse guard on FreeBSD.
- `reload_process_alive` is also `kill(pid,0)` only, with EPERM treated as alive.

**Not checked:** I did not read the bodies of mcp spawn, lsp spawn, chatgpt-web, or `chromium_executable` (no match for that name). I did not read `scratch_maintenance.rs` or `background.rs:1598`. Nothing was built or run, and the FreeBSD workflow runs were not inspected. Risk: the FreeBSD smoke test only exercises "platform"-named tests in `jcode-base`, so `not(linux)` fallbacks like the stubs above are untested on FreeBSD.

## B. FreeBSD kernel primitives
### d15-1b: FreeBSD process ownership digest (2026-12-01)

Tags: V = VERIFIED (read in source or man page), I = INFERRED. F=/tmp/fbsd, R=/tmp/fbsd-r, L=/tmp/fbsd-libc/libc, W = raw.githubusercontent.com/freebsd/freebsd-src/<branch>/sys/... "main" = the tree in F.

### 1. Reaper (procctl)
- ACQUIRE: no privilege, self only (else EPERM), EBUSY if already a reaper. Existing children are not re-attached; only future forks. V F/procctl.txt:175-190,626-630; W main kern_procctl.c:145-160.
- RELEASE: EINVAL for init or non-reaper; children move to our own reaper. V kern_procctl.c:163-175.
- Fork: child->p_reaper = parent if parent is a reaper, else parent's p_reaper (RFNOWAIT: parent's p_reaper). P_TREE_REAPER and p_pdeathsig live in the p_startzero range, so children inherit neither. V F/kern_fork.c:731-743; F/proc.h:696-730.
- Orphans go to q->p_reaper, not init, unless init is the reaper. Zombie orphans raise SIGCHLD on the reaper, which must wait(2) them or they stay zombies. V F/kern_exit.c:535-575; procctl.txt:181-183.
- Reaper exits or releases: its reaplist moves to its own reaper (usually init). Descendants survive; nothing kills them. V kern_exit.c:155-177,1090.
- Exec: same process, so reaper status survives exec; exec touches only p_pdeathsig (cleared on setuid/gid). V W main kern_exec.c:707-708 (no P_TREE use). Reaper is per-process.
- STATUS (procctl_reaper_status): rs_flags (OWNED 1, REALINIT 2), rs_children, rs_descendants, rs_reaper, rs_pid (-1 if none). V F/procctl.h:85-95; kern_procctl.c:178-206.
- GETPIDS: array of {pi_pid, pi_subtree, pi_flags}; flags VALID 1, CHILD 2, REAPER 4, ZOMBIE 8, STOPPED 0x10, EXITING 0x20. Zero-fill and test VALID. Man warns a non-child entry can name a reused pid. Sub-reaper descendants are not listed. V procctl.h:101-107; procctl.txt:234-290; kern_procctl.c:209-277.
- KILL: signal 1.._SIG_MAXSIG; CHILDREN+SUBTREE together is EINVAL; capability mode gives ECAPMODE. V kern_procctl.c:556-575.
  - CHILDREN: direct children only. No flag: whole reaplist. SUBTREE: p_reapsubtree == rk_subtree, the pid of the reaper's direct child, inherited by every descendant. V kern_procctl.c:415-425; F/kern_fork.c:742-750.
  - The reaper is not on its own reaplist, so it is skipped. Sub-reapers are signalled and walked. V kern_procctl.c:446.
  - Per-target cr_cansignal. rk_killed = signalled count; rk_fpid = first EPERM. Return 0 if anything was signalled, else ESRCH. Quirk: error starts at ESRCH, so a failure before any success may not set rk_fpid. Rely on rk_killed and re-enumeration. V kern_procctl.c:288-312,585-600.
  - Zombies: pksignal returns 0 for a zombie, delivers nothing, yet rk_killed counts it. V W kern_sig.c:2363.
  - Atomicity: loops until a pass finds nothing new, using P2_REAPKILLED against pid reuse. Only releng/15.1 and stable/15 also take pg_killsx to sync with in-flight forks. V: grep -c pg_killsx kern_procctl.c = 5 (stable/15, releng/15.1), 0 (releng/15.0, releng/14.4, stable/14, stable/13). On 14.x/15.0 a fork racing the scan can escape one pass. I: SIGKILL'd processes cannot fork again, so repeat KILL until rk_killed==0.
- (b) SUBTREE and setsid/double-fork: YES, it reaches them. Membership is the p_reaper/reaplist link set at fork, independent of pgrp, session or ppid; orphans stay on the list. V kern_fork.c:731-750; kern_procctl.c:413-425. Not reached: descendants that changed uid (EPERM) and descendants spawned before ACQUIRE.
- PDEATHSIG_CTL/STATUS: self only; fires once for the exiting process's direct children only; cleared on setuid exec; not inherited across fork. V kern_procctl.c:942-960; F/kern_exit.c:573-578,637.
- Releases: procctl 9.3; reaper 10.2; PDEATHSIG 11.2. V procctl.txt:652-659. SUBTREE: I 10.2 (not separately checked).

### 2. Process descriptors
- pdfork/pdgetpid/pdkill 9.0; pdrfork and pdwait 15.1. V pdfork2.txt HISTORY; syscalls.master has them on releng/15.1 and stable/15, not releng/15.0, releng/14.4, stable/14. (F pdkill2/pdwait2/pdgetpid2 are byte copies of pdfork2.)
- Pid is not reused until the descriptor closes, even after reaping. Last close sends SIGKILL unless PD_DAEMON (not allowed in capability mode). PD_CLOEXEC. No SIGCHLD. V pdfork2.txt:23-90; sys_procdesc.c:225-236,390-393.
- Rights: CAP_PDKILL for pdkill. poll gives POLLHUP; EVFILT_PROCDESC supports NOTE_EXIT only. V pdfork2.txt:60-95; kq.txt:395-405. Release of EVFILT_PROCDESC: I 10.x.
- A descriptor covers one process, not descendants; the child still joins the reaper tree.
- Rust: std/tokio Command use fork/posix_spawn, so no descriptor. libc crate binds only pdfork, pdgetpid, pdkill, PD_DAEMON, EVFILT_PROCDESC (no pdwait/pdrfork). V L/src/unix/bsd/freebsdlike/freebsd/mod.rs:4650-4652,3299,2155.

### 3. kqueue EVFILT_PROC
- NOTE_TRACK, NOTE_TRACKERR, NOTE_CHILD, NOTE_FORK, NOTE_EXEC, NOTE_EXIT still exist on FreeBSD. V R/event.h:205-221. NOTE_EXIT_DETACH does not exist (no match). NOTE_REAP is in main; I newer than 14.
- knote_fork runs inside do_fork before the child runs (F/kern_fork.c:832) and the child knote copies fflags, so tracking is recursive. V kern_event.c:565-650.
- Limit: child knotes use M_NOWAIT; failure sets NOTE_TRACKERR and the child is not tracked, so a subtree can be silently lost. V kern_event.c:610-646; kq.txt:379-386.
- Attach needs p_cansee; a dead pid gives ESRCH; exiting/zombie pids work for NOTE_EXIT only. V kern_event.c:445-500. Use kqueue for exit events, not ownership; the reaper owns.

### 4. Enumeration (unprivileged, same uid)
- KERN_PROC_PROC/ALL filter by p_cansee only. Defaults security.bsd.see_other_uids=1, see_jail_proc=1: all processes in the jail are visible. V kern_proc.c:1664,3393; kern_prot.c:1929,2001.
- kinfo_proc V R/user.h:130-200: ki_pid, ki_ppid, ki_sid, ki_uid, ki_ruid, ki_start (struct timeval), ki_stat (SZOMB, kern_proc.c:1156), ki_comm (19 chars), ki_tdev (u64), ki_rssize (pages), ki_runtime (u64 microseconds CPU, kern_proc.c:1168), ki_pctcpu, ki_flag, ki_reaper (kern_proc.c:1240), ki_jid. ki_pgid: I present, not re-grepped.
- KERN_PROC_ARGS: PGET_CANSEE only (any visible process). Returns p_args cache else reads target memory; the cache holds only args below kern.ps_arg_cache_limit (PAGE_SIZE/16), larger ones are read from memory. V kern_proc.c:2139-2200; W kern_exec.c:144. Process can rewrite its title: I.
- KERN_PROC_ENV, CWD, FILEDESC need p_candebug: PRIV_DEBUG_UNPRIV (sysctl security.bsd.unprivileged_proc_debug, per-jail allow.unprivileged_proc_debug; default 1 I), prison and cr_bsd_visible, uid/gid subset, no P_SUGID, no P2_NOTRACE, not mid-exec (EBUSY), init only at securelevel 0. V kern_proc.c:2225-2245; R/kern_descrip.c:5196,5432; kern_prot.c:2408-2477; W kern_priv.c:257, kern_jail.c:2331.
- KERN_PROC_PATHNAME: kern_proc.c:2361; I PGET_CANSEE only (not re-read).
- (a) KERN_PROC_FILEDESC / kinfo_getfile, same-uid unprivileged caller on another process: works if the p_candebug list above passes (same uid, same jail, not setuid-tainted, not trace-disabled); else EPERM/ESRCH. Returns packed kinfo_file records (kf_structsize each). Vnodes: kf_path from vn_fullpath, namecache dependent, may be "-"/empty. V vfs_vnops.c vn_fill_kinfo_vnode. Sockets: KF_TYPE_SOCKET with kf_sock_domain/type/protocol, kf_sa_local (bind addr+port), kf_sa_peer, kf_path = domain name, kf_sock_pcb, TCP send/recv queue. A listening TCP socket has local set, peer empty. V W sys_socket.c:392-452; R/user.h:335-397. sockstat itself uses kern.file (xfile) plus *.pcblist sysctls; libprocstat's sysctl path uses the kinfo_file fields (R/main.c:857,120-161; R/libprocstat.c:1568-1600). Per-pid FILEDESC over your own descendants needs no pcblist.
- Plain sysctl suffices for everything above. libutil kinfo_getfile/kinfo_getproc and libprocstat are wrappers (R/libprocstat.c:880). Rust: libc crate has KERN_PROC_{ALL,PROC,ARGS,ENV,CWD,PATHNAME,FILEDESC} consts, links procstat, but no kinfo_getfile and its kinfo_file hides the union in a 304-byte _priv (kf_sa_local unreachable). No procctl_reaper_* structs, no REAPER_* consts (only PROC_REAP_* and procctl() at :4836); kinfo_proc only in freebsd11-14 modules. V L/.../freebsd/mod.rs:1595-1610,2331-2358,2601-2611,4836,5073. Needed: hand-written #[repr(C)] kinfo_file and procctl_reaper_* from R/user.h and F/procctl.h, or declare libutil's kinfo_getfile and link -lutil.

### 3b. ki_start as identity
- ki_start = p_start (microuptime at fork, microsecond) + getboottime(). V kern_proc.c:1163-1165; kern_fork.c:807. tc_setclock recomputes boottime = new time minus uptime on a clock step (V W kern_tc.c:1285-1335, tc_windup), so after a step ki_start of live processes shifts and (pid, ki_start) equality can false-mismatch. I: ki_start minus kern.boottime read together is step-invariant. Heuristic only, not a handle.

### 5. rctl/racct
- amd64 GENERIC in main, stable/15, stable/14, stable/13 has RACCT, RACCT_DEFAULT_TO_DISABLED, RCTL: compiled in but kern.racct.enable=0 until a loader tunable and reboot; rules are root-only. V W GENERIC:88-94; R/rctl4.txt:21-22. Other archs: I. jcode must not rely on rctl. Govern with ki_runtime, ki_pctcpu, ki_rssize polling plus signals.

### 6. Releases (freebsd.org/security, /releases, fetched 2026-12-01)
- Supported: 15.1 (2026-06-16, EOL 2027-03-31); stable/15 (2029-12-31); 14.5 (2026-09-08, EOL 2027-06-30); 14.4 (2026-03-10, EOL 2026-12-31); stable/14 (2028-11-30). 13.x: not listed (EOL). 15.0: shown as Legacy on /releases but absent from the table; treat as unsupported (I).
- (c) Lacking: pdwait/pdrfork on 14.4, 14.5, 15.0, 13.x; reap-kill fork sync (pg_killsx) on 14.x, 15.0, 13.x. Present on 13.x-15.x: reaper (10.2), PDEATHSIG (11.2), NOTE_TRACK, EVFILT_PROCDESC, KERN_PROC_FILEDESC, GENERIC RACCT. NOTE_REAP: I 15.x only. 14.5 not separately checked beyond stable/14.

### 7. Jails, Capsicum, securelevel
- Out-of-jail processes are invisible; reapers do not cross jails. allow.unprivileged_proc_debug can remove ENV/CWD/FILEDESC. Capability mode: PROC_REAP_KILL gives ECAPMODE (V); kern.proc sysctls are not CAPRD (I). Securelevel only guards init (V kern_prot.c:2452). P_SUGID or trace-disabled children block introspection but not REAP_KILL (needs cr_cansignal).

### FreeBSD limits (guarantees it cannot give)
1. No kill-on-reaper-death; a crashed daemon leaves descendants under init. PDEATHSIG covers direct children only.
2. Reaper and pdeathsig are not inherited; each generation must re-acquire.
3. KILL is not atomic on 14.x/15.0 (fork race); zombies count as killed; return code can hide rk_fpid.
4. Descendants that changed uid/gid (EPERM) are unreachable; pre-ACQUIRE descendants are not owned.
5. Pids are reused; GETPIDS may misidentify non-children; ki_start shifts on clock steps; only a held process descriptor pins identity.
6. The reaper must wait() orphan zombies.
7. NOTE_TRACK can drop a subtree on resource failure.
8. rctl is off by default and root-only.
9. ENV/CWD/FILEDESC fail for tainted, jail-restricted or trace-disabled children; kf_path may be empty.
10. pdwait/pdrfork only on 15.1+; Rust std cannot use process descriptors; libc lacks reaper structs, kinfo_getfile, pdwait.

## C. Rust ecosystem, Chromium and VM CI
### d15-1c digest: FreeBSD support research for jcode-process

Versions at jcode 314c250d67 (Cargo.lock): libc 0.2.191, nix 0.29.0 and 0.31.3, tokio 1.51.6, mio 1.2.5, signal-hook-registry 1.4.8. VERIFIED: process-wrap and sysinfo are NOT in that lockfile (and not in any Cargo.toml), so there is no process-wrap FreeBSD question at that commit. libc 0.2.191 is also the latest stable (crates.io API max_stable_version; main is 1.0.0-alpha.5).

### 1. libc 0.2.191 on FreeBSD
VERIFIED present (src/unix/bsd/freebsdlike/freebsd/mod.rs): `procctl` (l.4931, args idtype_t,id_t,cmd,*mut c_void); PROC_SPROTECT, PROC_REAP_ACQUIRE=2/RELEASE=3/STATUS=4/GETPIDS=5/KILL=6 (l.2678-2683); PROC_PDEATHSIG_CTL=11/STATUS=12 (l.2688); `pdfork` (4745), `pdgetpid`, `pdkill` (4746-47); PD_DAEMON, PD_CLOEXEC (3399); `waitid`, P_PID/P_PGID/P_ALL (3338), WEXITED, WNOWAIT (3332), WNOHANG (bsd/mod.rs:380); kinfo_proc per version module (freebsd12..15/mod.rs) with ki_start, ki_pgid, ki_sid, ki_ppid, ki_stat, ki_runtime, ki_rssize, ki_comm (checked in freebsd15); KERN_PROC_ALL/PID/ARGS/PATHNAME/FILEDESC(33)/ENV(35)/CWD(42); `kinfo_file` (l.1659); `kevent` struct + fn; EVFILT_PROC, EVFILT_PROCDESC (2233), NOTE_EXIT/FORK/TRACK/CHILD/TRACKERR; `sysctl`, `sysctlbyname`, `sysctlnametomib`; kvm_getprocs; KERN_FILE; `xinpgen` struct.
VERIFIED MISSING: struct procctl_reaper_status / pidinfo / pids / kill; REAPER_STATUS_*, REAPER_PIDINFO_*, REAPER_KILL_*; `pdwait`, `pdopenpid`, P_PROCDESC; xfile, xtcpcb, xinpcb, TCPCTL_PCBLIST, UDPCTL_PCBLIST, DTYPE_SOCKET, TCPS_LISTEN, INP_IPV6.
Build on FreeBSD 13/14/15: VERIFIED (build.rs l.191-218): for target_os freebsd the cfg defaults to freebsd12 ABI ("crates.io libc is backward compatible with FreeBSD 12"); only CI or `--cfg libc_unstable_freebsd_version="N"` selects 13/14/15 (15 and anything newer map to freebsd15; `freebsd-version` probe only when libc_ci). So a normal build compiles on 13-15 and uses the freebsd12 layouts.

### 2. nix
VERIFIED (nix 0.31.3 src): no procctl, no PROC_REAP_*, no pdfork (grep empty). sys::event has Kqueue/KEvent with EVFILT_PROC and, on freebsd, EVFILT_PROCDESC, NOTE_TRACK/NOTE_TRACKERR (sys/event.rs l.161-167, 334). sys::wait::waitid exists (wait.rs l.360, libc::waitid), with Id::Pid.

### 3. sysinfo 0.40.5 FreeBSD
VERIFIED (src/unix/bsd/freebsd): enumerates via libkvm, not sysctl (system.rs l.289 `kvm_getprocs`, `kvm_openfiles` l.539 which can fail and then returns nothing, l.549). Per-process data from kinfo_proc: ki_start.tv_sec (whole-second start time), ki_runtime, ki_rssize, ki_ppid, ki_stat. cmd and environ come from kvm_getargv/kvm_getenvv (system.rs l.387, 415), marked not thread-safe. cwd and exe are `None` at creation (process.rs l.276-278), the cwd sysctl code is commented out (l.252); exe uses KERN_PROC_PATHNAME (l.317); open_files uses KERN_PROC_FILEDESC (l.69).

Verdict (INFERRED): hand-roll sysctls (KERN_PROC_PID/ALL, ARGS, PATHNAME, CWD, ENV); sysinfo lacks cwd, pgid/sid, has 1 s start granularity and needs libkvm. ungoogled-chromium 157 and iridium 2026.11 ports also exist (VERIFIED), installing share/<name>/chrome (INFERRED). Layout of freebsd12 kinfo_proc on 13-15: INFERRED compatible, check ki_structsize at runtime.

### 4. Listening-port attribution
VERIFIED: `listeners` 0.6.1 does it with sysctl only, in C compiled via build.rs/cc (src/platform/bsd/native/freebsd.c): sysctl net.inet.tcp.pcblist and net.inet.udp.pcblist (mib CTL_NET,PF_INET,proto,TCPCTL_PCBLIST/UDPCTL_PCBLIST) returns xinpgen-framed xtcpcb/xinpcb records (loop until xig_len==sizeof(xinpgen)); local port from inp_lport, address from inp_laddr/in6p_laddr (v6 sockets are in the same list, flag INP_IPV6), state t_state, socket kva xt_inp.xi_socket.xso_so. Second sysctl kern.file (KERN_FILE) returns xfile[]; entries with xf_type==DTYPE_SOCKET give xf_pid and xf_data (socket kva). Join on kva -> pid (freebsd.rs l.15-18, 46-49). pid->name/path via KERN_PROC_PID and KERN_PROC_PATHNAME. No libprocstat. netstat2 0.11.2 has NO FreeBSD backend (integrations: linux, osx, windows only).
Feasible in pure Rust: yes. Local pieces: `#[repr(C)]` xinpgen (in libc), xtcpcb, xfile, xinpcb, constants TCPS_LISTEN=1, DTYPE_SOCKET=1, INP_IPV6=0x2, TCPCTL_PCBLIST=11, UDPCTL_PCBLIST=6 (constants INFERRED from memory of netinet headers; confirm against /usr/include before coding).

### 5. tokio::process, reaping, reaper mapping
VERIFIED (tokio 1.51.6 src/process/unix): pidfd path is `cfg(target_os="linux")` only (mod.rs l.30, 108); on FreeBSD tokio uses the SIGCHLD driver: Reaper wraps std::process::Child and calls `try_wait()` (reap.rs l.89, 123); orphan.rs queue drains only its own queued children via `try_wait` after a SIGCHLD watch event, lazily registered (orphan.rs l.88-110) and drops entries on Err (l.118-124). std try_wait is waitpid(pid, WNOHANG) per pid, so tokio never calls waitpid(-1) and never touches adopted pids. mio 1.2.5 only names EVFILT_PROC/EVFILT_PROCDESC in event Debug (selector/kqueue.rs l.503-507); no process source.
Consequence (VERIFIED by above): after PROC_REAP_ACQUIRE adopted zombies are never waited by tokio; they pile up until jcode does it.
Safe reaping recipe (design, INFERRED but based on VERIFIED kernel semantics, kern_procctl.c l.240-275, procctl.2):
1. Startup: `procctl(P_PID, 0 /*self*/, PROC_REAP_ACQUIRE, NULL)`. It needs no privilege; verify with PROC_REAP_STATUS (REAPER_STATUS_OWNED).
2. Keep a Mutex<HashSet<pid>> "claimed" (the reap_claims.rs equivalent): insert the pid right after spawn, before the child can be awaited; remove it when tokio's `wait()` returns or the Child is dropped and drained. Never reap a claimed pid.
3. Sweep trigger: a tokio `signal(SignalKind::child())` stream plus a 1-2 s interval fallback (tokio only listens to SIGCHLD lazily and only for its queue).
4. Sweep: `procctl(P_PID, getpid(), PROC_REAP_GETPIDS, &procctl_reaper_pids{rp_count:N, rp_pids:buf})`; kernel fills at most rp_count entries, so size from PROC_REAP_STATUS rs_descendants plus slack and retry if truncated. Pick entries with flags VALID|CHILD|ZOMBIE (CHILD matters: only direct children are waitable; deeper zombies become CHILD after their parent exits). Skip pids in `claimed`.
5. For each, `waitid(P_PID, pid, &mut si, WEXITED|WNOHANG)` (or libc::waitpid(pid,&mut st,WNOHANG)); both are per-pid, so they cannot steal another child's status. ECHILD = someone already reaped (harmless).
Never use waitpid(-1)/waitid(P_ALL): it would steal tokio's statuses and make Child::wait return ECHILD.
Mapping to Linux plan: PR_SET_CHILD_SUBREAPER (flag, not inherited) maps to PROC_REAP_ACQUIRE on self. Linux needs a per-direct-child claim rule; FreeBSD provides it natively: pi_subtree is the direct reaper-child whose subtree contains the process (procctl.2 and kp.c l.257), and orphans keep that subtree id when reparented (kern_exit.c l.167, INFERRED to apply to normal exits as well). PROC_REAP_KILL with REAPER_KILL_SUBTREE and rk_subtree=<direct child pid> kills exactly one launched tree. PROC_PDEATHSIG_CTL is available if a child should die with the daemon. process-wrap: not in the lockfile; cannot answer, INFERRED that its unix paths use setsid/killpg and need no FreeBSD change.

### 6. Headless Chromium
VERIFIED (freebsd-ports main): www/chromium 158.0.8127.36, ONLY_FOR_ARCHS amd64 aarch64; installs the real binary to /usr/local/share/chromium/chrome and a wrapper script /usr/local/bin/chrome (Makefile l.420-428; files/chrome.in), plus optional bin/chromedriver (DRIVER default on). Pitfall VERIFIED: the wrapper exits 1 unless sysctl kern.ipc.shm_allow_removed=1; set it or exec share/chromium/chrome directly. No binary named `chromium`.
Crashpad: VERIFIED disabled on BSD: patch-components_crash_core_app_BUILD.gn drops crashpad.cc and crashpad_linux.cc under is_bsd; pkg-plist has no chrome_crashpad_handler (only bin/chrome, chromedriver). So no crashpad process.
Sandbox/zygote: the port carries a sandbox_freebsd.cc patch (OpenBSD-style unveil/pledge stub) and zygote patches. INFERRED: no Linux setuid/namespace sandbox, so a real sandbox is absent; pass --no-sandbox only if launch fails, test it. procfs: not required (port patches process_metrics_freebsd.cc using sysctl), INFERRED.
NOT VERIFIED (needs a real FreeBSD host): that `--headless=new --remote-debugging-port=0 --user-data-dir=...` works on 158; check the DevToolsActivePort file.

### 7. vmactions/freebsd-vm
VERIFIED (README): runs on runs-on: ubuntu-latest; releases 13.2-13.5, 14.0-14.5, 15.0, 15.1 (+zfs variants), x86_64/aarch64/riscv64; default 6144 MB RAM, all host cores; prepare/run steps always via sh; workspace synced by rsync by default (copyback optional; sshfs/nfs optional); `cache-after-prepare: true` caches a VM image after the prepare step (pkg install, rustup). Real FreeBSD kernel, so kqueue and procctl work (INFERRED); procfs is not mounted by default (INFERRED, not needed); steps run as root unless you `su`/`sudo -u` to a test user (INFERRED). aarch64 on ubuntu-24.04-arm is noted slower.

### Local definitions jcode-process needs on FreeBSD
repr(C) structs: procctl_reaper_status {rs_flags u32, rs_children u32, rs_descendants u32, rs_reaper pid_t, rs_pid pid_t, rs_pad0 [u32;15]}; procctl_reaper_pidinfo {pi_pid, pi_subtree pid_t, pi_flags u32, pi_pad0 [u32;15]}; procctl_reaper_pids {rp_count u32, rp_pad0 [u32;15], rp_pids *mut pidinfo}; procctl_reaper_kill {rk_sig i32, rk_flags u32, rk_subtree pid_t, rk_killed u32, rk_fpid pid_t, rk_pad0 [u32;15]} (all from sys/sys/procctl.h main).
consts: REAPER_STATUS_OWNED=1, REAPER_STATUS_REALINIT=2; REAPER_PIDINFO_VALID=1, CHILD=2, REAPER=4, ZOMBIE=8, STOPPED=0x10, EXITING=0x20; REAPER_KILL_CHILDREN=1, REAPER_KILL_SUBTREE=2.
Only if used: extern pdwait(i32,*mut i32,i32,*mut c_void,*mut siginfo_t) (exists in FreeBSD main unistd.h; first release carrying it not checked), pdopenpid, P_PROCDESC.
For listener attribution: structs xtcpcb, xinpcb, xfile; consts TCPCTL_PCBLIST, UDPCTL_PCBLIST, DTYPE_SOCKET, TCPS_LISTEN, INP_IPV6 (copy from netinet/tcp_var.h, in_pcb.h, sys/file.h of the target release).
Everything else (procctl, PROC_REAP_ACQUIRE/GETPIDS/KILL/STATUS, kinfo_proc, KERN_PROC_*, kinfo_file, kevent, EVFILT_PROC, waitid, WNOWAIT, pdfork) is already in libc 0.2.191.

Playwright: no official FreeBSD support (INFERRED); CDP clients work with an explicit executable path (INFERRED). Listener caveat (INFERRED): xtcpcb/xfile sizes are kernel-versioned, read per-record length fields and retry sysctl on ENOMEM.
Step 6: insert the claim before the child can exit, else the sweep may reap a tokio child first.
