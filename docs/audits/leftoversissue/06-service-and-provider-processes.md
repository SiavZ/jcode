# Phase 06: Service and provider processes

Execution mode: parallel.
Depends on: O3 and X2 for every milestone. V1 also needs T5, and V3 also needs X3 (README section 9.6). L06-14 needs task L01-20 of X3, which adds the `jcode-sdk` dependency on `jcode-process` (K07).
Produces:
- V1: MCP servers owned (`Session` or `Server { scope: "mcp-pool" }`), pooled servers stopped after idle at refcount 0, exec and crash cleanup through the ledger on every OS (macOS, Linux, Windows and FreeBSD, D15).
- V2: the Claude Code provider CLI owned by its session in its own process group or job, with the termination plan applied to the whole tree.
- V3: the browser bridge session daemon, chatgpt-web Chrome (with crashpad attribution), LSP servers, observer hooks and the F27 sites owned; every remaining production spawn site either migrated or in the raw-spawn allowlist with a class and reason, with the FreeBSD paths of section 3.7.

## 1. Goal, findings covered and limits

Every process started by an MCP client, a provider runtime, the browser bridge, the chatgpt-web provider, the LSP tool, an observer hook or one of the F27 sites gets exactly one owner (D1), a ledger record, containment and a termination plan. Every other production spawn site from [research 03 section 2](research/03-spawn-inventory-browser-mcp.md) is classified in section 4.3: it is migrated by this phase, migrated by another named phase, or carried in the raw-spawn allowlist with a class and a reason.

| Finding | Closing contract | Milestone |
| --- | --- | --- |
| F20 | MCP stdio servers spawn through `OwnedCommand` (owner `Session` for owned servers, `Server { scope: "mcp-pool" }` for pooled ones). Pool leases replace the broken refcount. A pooled server's idle-stop timer starts at spawn (K27) and restarts whenever its lease count drops to zero, so it stops `processes.mcp_idle_timeout` (K30) after its last lease is released, or after spawn when no session ever leases it. Records carry `on_daemon_exec: Terminate` (K08), so after an exec the successor's `consume_handoff` terminates them with `DaemonExec` on every OS (K17 rule 2); `inherited_children::start()` handles only record-less children. Crash cleanup is ledger reconciliation. Grandchildren are covered by the group or job plus lineage members (T5). | V1 |
| F21 | The `claude` CLI spawns through `OwnedCommand` with owner `Session { session_id }` (the jcode session bound through `Provider::bind_session`), role `ProviderCli`, `NewSession` (Unix) or `Job` (Windows). `ChildHandle::shutdown` closes stdin and then runs the `TerminationPlan` on the group. Its MCP servers and Bash children are group members. | V2 |
| F22 | The bridge `session start` daemon spawns through `OwnedCommand` with owner `Session`, `DropAction::Detach` and `on_daemon_exec: Preserve`. Session end terminates it through `terminate_owner`. Stale pid and socket files are swept at daemon start and when a session ends. | V3 |
| F23 | chatgpt-web Chrome is found through `chromium_executable(ChromeOnly)`, which keeps today's candidate set (K26), and spawns through `OwnedCommand` with owner `Server { scope: "chatgpt-web" }`, a profile marker and `on_daemon_exec: Terminate` (K08). Launch reaps stale holders of the private profile while `profile.lock` is held (K24). Crashpad handlers are attributed by start-window correlation in `browser_process.rs` (K25, section 4.2), because the profile marker does not reach them. | V3 |
| F24 | The LSP server spawns through `OwnedCommand` with owner `Session`, role `LanguageServer` and group or job containment. `Client::shutdown` keeps the LSP `shutdown`/`exit` exchange and ends with `TerminateTree`. | V3 |
| F26 | Observer hooks spawn through `OwnedCommand`, role `Hook`, `DropAction::Detach`. Owner is the event's session, except `session_end` and session-less events, which use `Server { scope: "hooks" }`. | V3 |
| F27 | Voice and TUI dictation, the mobile runner, the selfdev build queue, debug testers, `selfdev ui_diff`, the SDK `jcode serve` launch and `src/cli/debug.rs` are migrated (section 5). The terminal-launch hook is a confirmed user handoff and is allowlisted. | V3 |

Limits:
- The external bridge CLI and the `claude` CLI are third-party binaries. jcode contains them; it does not change how they treat their own children. A child that calls `setsid` or double-forks is caught only by lineage tracking (D10, phase 02); the macOS double-fork window stays a measured residual risk (D10, phase 13).
- FreeBSD (D15): the Chromium port has no crashpad (section 3.7), so no attribution is needed there. A bridge or Chrome child that setsids is owned by the daemon's reaper subtree, so it is reachable; one that changed uid is not (F-3), and a crashed daemon leaves its MCP, Chrome and bridge children under init until the next start finds them (F-1). Phase 13 measures both.
- Crashpad attribution on macOS is a correlation, not a proof (section 3.4). Its false-positive guard and its miss rate are measured in phase 13.
- The SDK (`crates/jcode-sdk`) runs inside third-party host processes. It has no direct dependency on `jcode-core` or `jcode-storage` (`crates/jcode-sdk/Cargo.toml:8-26`), but it reaches both through `jcode-todo-policy` (`cargo tree -p jcode-sdk -e normal`, VERIFIED), so the `jcode-process` dependency adds no new layer. By K07 the SDK depends on `jcode-process` (phase 01 L01-20 adds the line), and L06-14 calls `jcode_process::detached`, `terminate` and `identity` instead of keeping copies. The daemon the SDK launches is unowned (D1 class `sdk-host`); the SDK's other spawn sites keep allowlist entries of class `sdk-host` (section 4.3).

## 2. Contracts this phase relies on

From the [README](README.md) sections 2, 3 and 9: `OwnedCommand`, `OwnedChild`, `DropAction::{TerminateTree, AdoptResidual, Detach}`, `ContainmentSpec` with its group mode `NewSession` or `NewGroup` (the Windows job is applied automatically, K02), `TerminationPlan`, `ProcessRecord` v1, `ProcessOwner::{Session, Server}`, `ProcessRole::{McpServer, ProviderCli, Browser, LanguageServer, Hook, Service, Other}`, `jcode_process::detached` (K02) and the `ProcessSupervisor` API of section 9.2 (`register`, including `RegisterRoot::Running` for an already-running identity (K11), `terminate_owner`, `terminate_record`, `owned` and `all`). `transfer_owner` is called only by phase 05's continuity code (K15), and `consume_handoff` and `reconcile_startup` only by phase 05's startup.

The contract changes this phase requested (section 11.2, C1 to C9) are settled by the README rulings:
- K08: `ProcessRecord.on_daemon_exec` (`Preserve` or `Terminate`) and `daemon_instance` with its `instance_token`.
- K17 rule 6: a `Server`-owned record of a dead instance that was not handed off is terminated (`DaemonStop`).
- K23: the six allowlist classes; every allowlist entry names exactly one.
- K30: `processes.mcp_idle_timeout = "10m"`.
- K25: crashpad correlation, implemented once in this phase's `browser_process.rs` and reused by phase 07.
- K24: D13 discovery of bridge session daemons and chatgpt-web profile holders, and the launch-time reap.
- K10 and K11: `ReapReason::{PoolIdle, DaemonExec}` (one enum in `jcode-background-types`), and `register` for an already-running identity.
- Section 9.6: V1 depends on T5, and V3 on X3.

Also binding here: K07 (the SDK depends on `jcode-process`), K26 (chatgpt-web discovery uses `ChromeOnly`) and K27 (the pooled MCP idle timer starts at spawn).

## 3. Evidence and entry conditions

Re-verified on 2026-12-01 against `314c250d67`. VERIFIED means the phase writer read the code. INFERRED means reasoned, or read only by a child agent and not re-read.

### 3.1 MCP (F20)

| Claim | Evidence | Status |
| --- | --- | --- |
| Stdio spawn: `env_clear`, `JCODE_MCP_CHILD=1`, piped stdio, `kill_on_drop`, `process_group(0)` on Unix only | `crates/jcode-base/src/mcp/client.rs:366-387` | VERIFIED |
| `shutdown()` writes a non-standard `{"method":"shutdown"}` line, sleeps 100 ms, then SIGKILLs the group. No SIGTERM, no stdin close. | `crates/jcode-base/src/mcp/client.rs:735-751`, `:815-825` | VERIFIED |
| `Drop for McpClient` SIGKILLs the group with no grace. Windows gets `start_kill` of the direct child only. | `crates/jcode-base/src/mcp/client.rs:804-813`, `:823-824` | VERIFIED |
| The MCP spec says a client closes stdin, waits, sends SIGTERM, then SIGKILL | https://modelcontextprotocol.io/specification/2025-06-18/basic/lifecycle (Shutdown, stdio) | VERIFIED (fetched) |
| Pool scope: `shared` servers go to the pool unless they are channel servers; client-supplied session servers are forced `shared = false`; plugin servers must be owned | `crates/jcode-base/src/mcp/pool.rs:159`, `:508-516`, static `:56-58`; `crates/jcode-base/src/mcp/manager.rs:209`, `:241-243`, `:349-352` | VERIFIED |
| `acquire_handles` increments every live pool handle, but the manager keeps only its shared subset | `pool.rs:259-281`; `manager.rs:265-272` | VERIFIED |
| `connect_inner` inserts a pool handle without incrementing; `disconnect` releases it, so counts drift both ways | `manager.rs:368-381`, `:507-518` | VERIFIED |
| At refcount 0 nothing happens; counts are read only by `ref_counts()` | `pool.rs:285-300`, `:370` | VERIFIED |
| The daemon pool is `Server.mcp_pool`, created lazily; the static `SHARED_POOL` has no production caller | `crates/jcode-app-core/src/server.rs:618`, `:710`; `crates/jcode-app-core/src/server/util.rs:62-67`; `pool.rs:568-584` | VERIFIED (static caller absence: INFERRED, child grep) |
| `McpManager` has no `Drop`. It is created per session in `register_mcp_tools_for_dir` and held by tools, `PluginMcpRefresh` and the background connect task (which holds a strong registry clone while connecting). | `crates/jcode-app-core/src/tool/mod.rs:1405-1420`, `:1541-1544`; `manager.rs:55-77` | VERIFIED |
| `remove_session_entry` does not touch MCP. Whether the last `Arc<RwLock<McpManager>>` is dropped on session close depends on every holder letting go. | `server.rs:191-203` | VERIFIED for the code; INFERRED that the manager drops |
| SIGTERM and idle daemon exits call `std::process::exit`, so no `Drop` runs for the pool or any manager | `server.rs:910-922`, `:1482-1490`; `crates/jcode-app-core/src/server/lifecycle.rs:17-27` | VERIFIED |
| `inherited_children::start()` is `Once`-guarded and first runs from `src/main.rs:145`, so the call at `server.rs:1986` is a no-op in the daemon | `crates/jcode-base/src/inherited_children.rs:187-196`; `src/main.rs:143-145`; `server.rs:1984-1986` | VERIFIED |
| Linux reads `/proc/<pid>/environ` for the marker; macOS `has_mcp_marker` returns `false` (the stub) | `inherited_children.rs:62-69` (comment `:62-63`, function `:64-69`), `:71-80` | VERIFIED |
| Inherited stdio pipes are close-on-exec, so after an exec the new image can never talk to an inherited MCP server | `inherited_children.rs:5-6` (module comment) | VERIFIED (comment); INFERRED for every pipe type |
| No MCP PID is recorded in memory or on disk | `client.rs:815-818` is the only `child.id()` use | VERIFIED |

### 3.2 Provider CLIs (F21)

| Claim | Evidence | Status |
| --- | --- | --- |
| `claude` spawn: piped stdio, `kill_on_drop`, no group, no `setsid`, no `pre_exec` | `crates/jcode-provider-claude-code-runtime/src/process.rs:278-286`, spawn `:314` | VERIFIED |
| The jcode session id is known at spawn time only through `launch.jcode_session`, a `SessionSlot` (`Arc<Mutex<Option<String>>>`) filled by `Provider::bind_session`. It is `None` until a session is bound, and a forked provider starts unbound. `launch.spec.session.session_id()` (logged at `:303-312`) is the Claude Code session UUID passed as `--session-id` or `--resume`, not the jcode session id. | `process.rs:93-101`, `:303-312`; `lib.rs:603-605`, `:811-814`; `settings.rs:86-100`; `background.rs:16` | VERIFIED |
| `ChildHandle::shutdown`: close stdin, 500 ms, SIGTERM to the PID only, 2 s, `start_kill`, 5 s | `process.rs:235-267` | VERIFIED |
| One child per forked provider (`SessionState.child`), and `fork_inner` gives each session fresh state | `crates/jcode-provider-claude-code-runtime/src/lib.rs:192-194`, `:218`, `:589-610` | VERIFIED |
| `ClaudeCodeProvider::shutdown` has no production caller | `lib.rs:407-412`; callers only in `tests/fake_cli.rs` | INFERRED (child grep) |
| Probe and one-shot spawns are bounded: probe 25 s; one-shot 10 min with `--tools ""`, `--strict-mcp-config` and hooks disabled, so it starts no children | `lib.rs:54-58`, `:85-158`, `:837-852`; `crates/jcode-provider-claude-code-runtime/src/settings.rs:251-273` | VERIFIED |
| No other `jcode-provider-*` crate spawns a process in production code | `grep -rln 'Command::new\|process::Command' crates/jcode-provider-*/src` hits only the claude-code runtime and `jcode-provider-openai-runtime/src/openai_tests/payloads.rs` (test) | VERIFIED |
| Cursor, Gemini, Copilot, Grok Build, Antigravity, OpenAI, OpenRouter and Anthropic runtimes talk HTTP only (for example `jcode-provider-grok-build-runtime/src/lib.rs:1-7`, "No `grok` subprocess is ever launched") | child read | INFERRED |
| OBSERVED (research 03 section 4): 16 `claude` CLIs and their MCP children sit in the daemon's process group | research 03 | OBSERVED, not re-observed |

### 3.3 Browser bridge session daemon (F22)

| Claim | Evidence | Status |
| --- | --- | --- |
| Pid and socket files live in `$XDG_RUNTIME_DIR` or `/tmp`, named `browser-session-<name>.{pid,sock}`; the bridge CLI writes the pid file | `crates/jcode-base/src/browser_session.rs:13-26` | VERIFIED (file paths); INFERRED (writer) |
| Spawn: std `Command`, stdin null, stdout piped then dropped, stderr null, no `setsid`, no group, no `kill_on_drop`; the `Child` is dropped unreaped after startup | `browser_session.rs:222-297` (spawn `:249-253`, drop `:259-262`) | VERIFIED |
| The only stop is `reset_browser_session_for`: SIGTERM to the stored PID with no identity check, then file removal | `browser_session.rs:148-164` | VERIFIED |
| The bash tool starts a bridge session on every non-Windows OS, including macOS, whenever a bridge command runs | `crates/jcode-app-core/src/tool/bash.rs:898-908` | VERIFIED (corrects research 03 section 3.2, which said macOS does not use sessions; that holds only for `run_bridge_cli`) |
| The daemon name derives from the jcode session id | `browser_session.rs:301-342` | INFERRED (child read) |
| The daemon keeps running after its jcode session ends | external binary | INFERRED |

### 3.4 chatgpt-web Chrome (F23)

| Claim | Evidence | Status |
| --- | --- | --- |
| Profile `~/.jcode/chatgpt-web/profile`; flags include `--user-data-dir`, `--remote-debugging-pipe`, `--headless=new` | `crates/jcode-base/src/provider/chatgpt_web_instance.rs:63-67`, `:204-227` | VERIFIED |
| Spawn: tokio `Command`, null stdio, `kill_on_drop`, `pre_exec` dup2 of the DevTools pipe onto fds 3 and 4, no group | `chatgpt_web_instance.rs:484-502` | VERIFIED |
| Process-wide `INSTANCE`; 10-minute idle reaper; `shutdown()` is `Browser.close`, 5 s, then kill | `chatgpt_web_instance.rs:660-701`, `:546-558`, `:1139-1143` | VERIFIED |
| No PID file and no startup reap | absence in `chatgpt_web_instance.rs` | VERIFIED |
| Non-Unix builds refuse to launch | `chatgpt_web_instance.rs:539-544` | VERIFIED |
| OBSERVED 2026-12-01 13:23:05: chatgpt-web Brave 16326 (ppid 48734, the daemon; pgid 48734) carries `--user-data-dir=/Users/siavash/.jcode/chatgpt-web/profile`, and so do its helpers 16342, 16343 and 16355. Its `chrome_crashpad_handler` 16328 started in the same second with ppid 1 and pgid 16327 (a dead intermediate, the double-fork shape). Its argv carries `--database=/Users/siavash/Library/Application Support/BraveSoftware/Brave-Browser/Crashpad`, Brave's default location, and **no profile marker**. | read-only `ps -axww -o pid,ppid,pgid,lstart,command` | OBSERVED |
| OBSERVED again 2026-12-01 14:23:05: a new chatgpt-web Brave 14941 (ppid and pgid 48734) has crashpad 14943 with ppid 1 and pgid 14942, the same shape. Crashpad 16328 was gone once browser 16326 had ended, so a handler can exit with its browser; whether it does after a SIGKILL of the browser is not known. | read-only `ps -axww -o pid,ppid,pgid,lstart,command` and `ps -p 16326,16328` | OBSERVED |
| Correction to research 03 section 3.4: crashpad 54909 (16 h old) is not a chatgpt-web leftover. It started in the same second (2026-11-30 21:03:08) as the user's own Brave 54891, which is still running. | read-only `ps -o pid,ppid,pgid,lstart` | OBSERVED |
| `--disable-breakpad` and `--disable-crash-reporter` stop crashpad from starting on macOS | no primary source found (web search, 2026-12-01) | UNVERIFIED, measured by L06-09 |

Consequence: the profile argv marker that D10 relies on attributes the browser and its helpers but not crashpad. Crashpad is attributed by correlation in `browser_process.rs` (K25, section 4.2), and phase 07 reuses the same function for the managed browser.

### 3.5 LSP, hooks and the F27 sites

| Claim | Evidence | Status |
| --- | --- | --- |
| LSP is per call. Spawn with `kill_on_drop`, no group; `shutdown` sends `shutdown` (2 s) and `exit` (1 s), waits 1 s, then kills the PID | `crates/jcode-app-core/src/tool/lsp.rs:332-357`, `:479-492`, `:989`, `:1025` | VERIFIED |
| Observer hooks: `spawn_detached_without_console_window` (setsid) plus `reap_detached`, no timeout, PID not kept | `crates/jcode-base/src/hooks.rs:376-407` | VERIFIED |
| Observer hooks are documented as "detached, fire-and-forget" | `crates/jcode-config-types/src/lib.rs:868-871` | VERIFIED |
| A `session_end` observer event exists, so a hook owned by the ending session would be killed at birth | `hooks.rs:162`; `crates/jcode-config-types/src/lib.rs:950`; dispatch from the agent at `crates/jcode-app-core/src/agent.rs:1303-1310` | VERIFIED |
| Gate, transform and feedback hooks already run under a group guard with a deadline | `crates/jcode-base/src/hooks/process.rs:21-32`, `:47-96` | INFERRED (child read) |
| Voice dictation: `sh -lc`, no `kill_on_drop`, no group; the timeout drops the future and leaves the child running | `crates/jcode-voice/src/dictation.rs:32-50`, `:672-686` | VERIFIED |
| TUI dictation: `setsid`. A user stop is SIGINT to the group with no escalation. A timeout sends SIGINT to the group, waits 3 s, then `start_kill` on the leader PID only, so group members and grandchildren survive. | `crates/jcode-tui/src/tui/app/dictation.rs:26-31`, `:254-293`, `:506-513` | VERIFIED |
| Mobile runner: `kill_on_drop`, deadline, `kill()` of the PID on error, no group | `crates/jcode-base/src/mobile_runner_process.rs:57-110` | VERIFIED |
| Selfdev build queue: `kill_on_drop`, no group, so cargo and rustc grandchildren survive | `crates/jcode-app-core/src/tool/selfdev/build_queue.rs:88-106` | VERIFIED |
| Debug testers: no `kill_on_drop`, no group; PID in the testers JSON; stop is `kill -TERM <pid>` with no identity check | `crates/jcode-app-core/src/server/debug_testers.rs:113-189`, `:300-305` | VERIFIED |
| `selfdev ui_diff` runs `python3` with `.output()` and no deadline | `crates/jcode-app-core/src/tool/selfdev/ui_diff.rs:126-141` | VERIFIED |
| Terminal-launch hook: waits 2 s, then a thread reaps it; the comment says long-running hooks own their terminal | `crates/jcode-base/src/terminal_launch.rs:131-152` | VERIFIED |
| SDK `spawn_detached` starts `jcode serve` and the API bridge; Windows gets a new process group, Unix gets nothing | `crates/jcode-sdk/src/launch.rs:420-447`, `:474-493` | VERIFIED |
| SDK `LaunchedInstance` stops its bridge and daemon on `Drop` | `crates/jcode-sdk/src/launch.rs:139-172` | VERIFIED |
| `src/cli/debug.rs` spawns `jcode serve` with no `setsid` and drops the handle | `src/cli/debug.rs:256-265` | VERIFIED |
| `spawn_server_notify` (the normal daemon launch) uses `setsid` | `crates/jcode-app-core/src/server/socket.rs:345-432` | INFERRED (child read) |

### 3.6 User-handoff and exempt sites (D1)

Each was read to confirm whether the process is handed to the user.

| Site | What it starts | Hand-off? | Status |
| --- | --- | --- | --- |
| `crates/jcode-app-core/src/session_launch.rs:488,539,671,799` (TerminalCommand) and `:701-740`, `:829-865` (Windows) via `crates/jcode-base/src/terminal_launch.rs:59-72` | a terminal window running `jcode --resume` | yes, a window the user works in | INFERRED (child read) |
| `session_launch.rs:400,447` | user focus hook, `wmctrl`/`xdotool` | yes, acts on the user's windows | INFERRED (child read) |
| `terminal_launch.rs:131-152` | user-configured spawn hook | yes, by its own comment | VERIFIED |
| `crates/jcode-desktop-open/src/lib.rs:80-101`, `:236-257` | `open`, `xdg-open`, `gio`, `explorer.exe` | yes | INFERRED (child read) |
| `crates/jcode-tui/src/tui/app/commands_desktop.rs:80-106` | Jcode Desktop | yes | INFERRED (child read) |
| `crates/jcode-base/src/browser.rs:1940-1997` | the user's own browser | yes | INFERRED (child read) |
| `crates/jcode-companion/src/jarvis_launch.rs:55-97` | Jarvis terminal under `systemd-run --scope` | yes | INFERRED (child read) |
| `crates/jcode-app-core/src/ambient/runner_cycle.rs:70-82` | `kitty -e jcode ambient run-visible` | yes, a visible window; the jcode session inside owns its own processes | INFERRED (child read) |
| `src/cli/commands/menubar.rs:191-209` | `jcode menubar` (setsid, pid file) | yes, a menu-bar app the user quits from its menu | VERIFIED |
| `src/cli/companion_autostart.rs:54-77` | `jcode companion` (own group) | **no**: a per-user jcode service guarded by its own socket, which other jcode processes call | VERIFIED |
| `src/cli/cloud_session_ops.rs:328-336`, `:415-432` | `sh` supervisor running `jcode … run` on the cloud host, setsid, `trap '' HUP` | **no**: a headless jcode turn on another machine, bounded by that turn | VERIFIED |
| `src/cli/cloud_mux.rs:5-12`, `:49-69` | `ssh -N -f` ControlMaster | **no**: infrastructure that exits `ControlPersist` seconds after its last session | VERIFIED |
| `crates/jcode-setup-hints/src/windows_setup.rs:284-290`, `:342-360` | Windows hotkey listener; `server keepalive` held by a stdin pipe | **no**: per-user jcode services | INFERRED (child read) |
| `crates/jcode-app-core/src/server/socket.rs:345-432` | the shared daemon | **no**: the supervisor root itself | INFERRED (child read) |

Five sites the brief listed as D1 user handoffs are not user handoffs: companion autostart, the cloud supervisor, the ControlMaster, the Windows listener and keepalive, and the daemon launch. None of them should be owned by a session. They carry allowlist classes other than `user-handoff` (K23).

Entry conditions: O3 (ledger, supervisor, `terminate_owner`) and X2 (containment, identity-checked signals, `TerminationPlan`, markers, snapshot, `detached`) are merged. V1 additionally needs T5 for setsid grandchildren. L06-14 additionally needs L01-20 (X3), which adds `jcode-process` to `crates/jcode-sdk/Cargo.toml` (phase 01 section 7.4, K07).

### 3.7 FreeBSD paths (D15)

FreeBSD has no `target_os = "freebsd"` code in any of these sites at the baseline (research 06 section A.2). The rows say what each site does there today and what the plan adds.

| Claim | Evidence | Status |
| --- | --- | --- |
| MCP stdio spawn sets `process_group(0)` under `cfg(unix)`, so FreeBSD gets the same new group. The server is the daemon's direct child, so its pid is its reaper subtree id (phase 02) | `crates/jcode-base/src/mcp/client.rs:375-380` | VERIFIED |
| `inherited_children` has a body only for Linux and macOS. `start()` is `ONCE.call_once(|| {})` on every other OS, so on FreeBSD an exec reload neither kills unrecorded MCP children nor reaps the zombies of exited ones | `crates/jcode-base/src/inherited_children.rs:20`, `:187-196` | VERIFIED |
| `bridge_reload.rs`: `listener_pid` has Linux (`SO_PEERCRED`) and macOS (`LOCAL_PEERPID`) bodies and `None` elsewhere; `running_launch` reads `/proc/<pid>/cmdline` on Linux and returns `None` elsewhere. On FreeBSD the stale API bridge is therefore never found, so a reload cannot replace it | `crates/jcode-app-core/src/tool/bridge_reload.rs:108-160` (`listener_pid` `:109`, `running_launch` `:150` and `:157`), callers `:298`, `:318` | VERIFIED |
| `browser.rs`: `is_browser_running` has Linux (`/proc/<pid>/comm`), macOS (`pgrep`) and Windows bodies and `false` elsewhere, and `launch_browser_detached` returns `false` elsewhere, so on FreeBSD the bridge sees no browser and never launches one | `crates/jcode-base/src/browser.rs:1869-1926`, `:1936-2003` | VERIFIED |
| chatgpt-web: `PATH_CANDIDATES` already holds `chrome`, so the FreeBSD port's `/usr/local/bin/chrome` is found on `PATH`; `APP_CANDIDATES` is empty off macOS. `launch` is `cfg(unix)` and dup2s the DevTools pipe onto fds 3 and 4 in a `pre_exec`, which FreeBSD runs unchanged | `crates/jcode-base/src/provider/chatgpt_web_instance.rs:71-104`, `:439-502` | VERIFIED |
| The FreeBSD `www/chromium` port installs the binary at `/usr/local/share/chromium/chrome` and a wrapper script `/usr/local/bin/chrome` that exits 1 unless `sysctl kern.ipc.shm_allow_removed=1`. There is no `chromium` binary. Crashpad is disabled on BSD and there is no `chrome_crashpad_handler`. The port has no Linux sandbox, so `--no-sandbox` may be needed | research 06 section C.6 (freebsd-ports) | VERIFIED (wrapper, sysctl, no crashpad), INFERRED (`--no-sandbox`, and that `--headless=new` with the pipe works on 15.1; L06-20 measures both) |
| LSP, the claude CLI, hooks, dictation, build, ui_diff and the SDK launch spawn through `std` or `tokio` `Command` with `setsid` or `process_group` under `cfg(unix)` or `cfg(not(windows))`; none has a FreeBSD branch or needs one | sections 3.1 to 3.6 rows; `crates/jcode-app-core/src/tool/lsp.rs:332-357`; `crates/jcode-base/src/hooks.rs:376-407` | VERIFIED |

## 4. Proposed modules and owners

### 4.1 File tree and line budgets

Every new file stays at or under 500 lines and carries the version-1 header. Budgets are upper bounds.

```
crates/jcode-base/src/
├── mcp/
│   ├── client.rs                     <=470 (from 1019) McpClient, connect, remote backend
│   ├── client/handle.rs              <=300 new: McpHandle, channel routing (moved from client.rs:43-317)
│   ├── client/stdio_child.rs         <=200 new: OwnedCommand spawn, MCP stdio shutdown sequence
│   ├── client_tests.rs               <=200 new: moved from client.rs:832-1019
│   ├── pool.rs                       <=360 (from 769) SharedMcpPool state and public API
│   ├── pool/connect.rs               <=280 new: begin/finish/ensure/wait connect, backoff, LeaderGuard
│   ├── pool/leases.rs                <=220 new: per-session leases, release_session, rename_session, idle stop
│   ├── pool_tests.rs                 <=260 new: moved from pool.rs:586-769 plus lease and idle tests
│   ├── manager.rs                    <=460 (from 1480) construction, config, reload, Drop
│   ├── manager/connections.rs        <=280 new: connect_inner, connect_owned, disconnect(_all), close
│   ├── manager/tool_calls.rs         <=230 new: listing and call_tool (moved from manager.rs:553-762)
│   ├── manager_tests.rs              <=360 new: moved from manager.rs:919-1262
│   └── manager_provenance_tests.rs   <=230 new: moved from manager.rs:1263-1480
├── inherited_children.rs             <=260 (from 196) ledger-driven exec cleanup on every OS (FreeBSD included, L06-18)
├── browser_freebsd.rs                <=100 new: `#[cfg(target_os = "freebsd")]` browser detection through the process snapshot (L06-19)
├── browser_session.rs                <=420 (from 346) owned spawn, identity-checked reset, stale sweep
├── browser_process.rs                <=240 new: crashpad correlation and Chrome hardening args (shared with phase 07)
├── browser_process_tests.rs          <=260 new
├── provider/chatgpt_web_instance.rs  <=480 (from 1403) public API, statics, idle reaper, page helpers
├── provider/chatgpt_web_instance/cdp.rs            <=150 new: Cdp (moved from :234-366)
├── provider/chatgpt_web_instance/process.rs        <=330 new: ProfileLock, Instance launch and shutdown, stale reap
├── provider/chatgpt_web_instance/session_export.rs <=280 new: moved from :796-1062
├── provider/chatgpt_web_instance_tests.rs          <=270 new: moved from :1149-1403
├── hooks.rs                          <=400 (from 614)
├── hooks/observer.rs                 <=120 new: dispatch_observer through OwnedCommand
├── hooks/gate.rs                     <=150 new: moved from hooks.rs:418-548
├── hooks/feedback.rs                 <=80  new: moved from hooks.rs:549-606
├── mobile_runner_process.rs          <=140 (from 111)
crates/jcode-provider-claude-code-runtime/src/
├── process.rs                        <=430 (from 561)
└── child_handle.rs                   <=220 new: ChildHandle and its termination (moved from process.rs:112-269)
crates/jcode-app-core/src/
├── tool/bridge_reload_freebsd.rs     <=120 new: `#[cfg(target_os = "freebsd")]` listener_pid and running_launch (L06-19)
├── tool/lsp.rs                       <=460 (from 1027)
├── tool/lsp/client.rs                <=200 new: Client spawn, request, shutdown (moved from :323-494)
├── tool/lsp_tests.rs                 <=420 new: moved from :495-907
├── tool/selfdev/build_queue.rs       <=440 (from 1070)
├── tool/selfdev/build_process.rs     <=120 new: owned build child (moved from :88-171)
├── tool/selfdev/build_actions.rs     <=420 new: do_build, do_build_reload (moved from :458-865)
├── tool/selfdev/test_actions.rs      <=160 new: do_test (moved from :866-1006)
├── tool/selfdev/ui_diff.rs           <=300 (from 290)
└── server/debug_testers.rs           <=360 (from 335)
crates/jcode-voice/src/
├── dictation.rs                      <=440 (from 690)
├── dictation/command.rs              <=120 new: owned run_command
└── dictation/focus.rs                <=220 new: niri focus resolution (moved from :278-480)
crates/jcode-tui/src/tui/app/
├── dictation.rs                      <=430 (from 549)
├── dictation/process.rs              <=130 new: shell_command, wait_for_dictation_exit, group termination
└── dictation_tests.rs                <=80  new: moved from :518-549
crates/jcode-sdk/src/
├── launch.rs                         <=500 (from 1048)
├── launch_process.rs                 <=200 new: daemon launch and stop helpers that call jcode_process::detached, terminate and identity (K07)
├── launch_home.rs                    <=100 new: moved from :641-724
└── launch_unit_tests.rs              <=330 new: moved from :725-1048
src/cli/debug.rs                      <=300 (from 294)
```

### 4.2 Interfaces

| Interface | Owner file | Contract |
| --- | --- | --- |
| `stdio_child::spawn(config, env, owner: ProcessOwner, dir) -> Result<StdioChild>` | `mcp/client/stdio_child.rs` | `OwnedCommand` with role `McpServer`, label = server name, group mode `NewGroup` (the Windows job is applied automatically, K02), env marker `JCODE_MCP_CHILD=1`, `on_daemon_exec: Terminate` (K08), `DropAction::TerminateTree`. |
| `StdioChild::shutdown(&mut self)` | same | MCP spec order: drop stdin, wait 1 s, then `TerminationPlan` (group TERM, `termination_grace_ms`, group KILL, then lineage members). The non-standard `shutdown` line is removed. |
| `SharedMcpPool::lease(&self, session_id, name) -> Option<McpHandle>` | `mcp/pool/leases.rs` | Counts one lease per (session, server). It replaces `acquire_handles`; `connect_inner` and `connect_all` both lease. |
| `SharedMcpPool::release(&self, session_id, name)` and `release_session(&self, session_id)` | same | Removes leases. Every pooled server gets a stop timer of `processes.mcp_idle_timeout` when it is spawned (K27), and again whenever its lease count drops to zero; a new lease cancels it; expiry calls `disconnect_server`, which closes the record through `terminate_record` with `ReapReason::PoolIdle` (K10). |
| `SharedMcpPool::rename_session(&self, old, new)` | same | Moves leases on resume (D9). |
| `McpManager::close(&self)` | `mcp/manager/connections.rs` | Releases the session's pool leases and shuts down owned clients. `impl Drop for McpManager` is the fallback: the pool's state sits behind tokio mutexes, which `Drop` cannot await, so it spawns `release_session` on the current runtime handle and logs when no runtime is available. |
| `browser_process::chrome_hardening_args() -> &[&str]` | `browser_process.rs` | `--disable-breakpad`, `--disable-crash-reporter`. Shared with phase 07. |
| `browser_process::attribute_crashpad(root: &ProcessRecord, snapshot) -> Vec<ProcessInfo>` | same | The one crashpad attribution in the plan (K25); the chatgpt-web launch and phase 07's managed browser both call it. Returns `chrome_crashpad_handler` processes that pass every check: same uid; executable inside the root executable's app bundle or install directory; start time in `[root.start, root.start + 5 s]`; ppid 1; group leader dead; no other browser main process of the same bundle (one not owned by this record) started in that window. The caller registers each match through `ProcessSupervisor::register` with `RegisterRoot::Running(identity)` (K11), as a record with the root's owner, role `Browser`, label `crashpad` and the root's `on_daemon_exec`. |
| `browser_session::sweep_stale_session_files()` | `browser_session.rs` | Removes `browser-session-*.{pid,sock}` pairs whose PID is dead or fails its identity check. A live PID that is not in the ledger is left to phase 03's legacy pass (its section 5.4, K24) and is never signalled here. |
| `chatgpt_web_instance::process::reap_stale_profile_holders(profile)` | `provider/chatgpt_web_instance/process.rs` | Runs only while `profile.lock` is held (K24). Terminates processes whose argv contains the canonical profile path and that belong to no live record. |
| `chatgpt_web_instance::find_chrome()` | `provider/chatgpt_web_instance.rs` | Keeps `JCODE_CHATGPT_WEB_CHROME` and the `provider.chatgpt_web_browser` config override (`chatgpt_web_instance.rs:71-88`), then calls `browser_detect::chromium_executable(ChromiumChoice::ChromeOnly)` from phase 07 L07-01 (K26). `ChromeOnly` keeps today's candidates and order: the PATH names `google-chrome`, `google-chrome-stable`, `chromium`, `chromium-browser`, `chrome` (`:90-96`), the macOS Chrome and Chromium apps (`:98-102`), then the newest Playwright Chromium (`:131-153`). |
| `inherited_children::start()` | `inherited_children.rs` | Claims each startup PID with `reap_claims::claim(pid, Claim::InheritedSnapshot)` (phase 01 section 4.2). A child that is the root of a ledger record (`root_pid` in `ProcessSupervisor::all()`) is left to `consume_handoff`, which terminates `on_daemon_exec: Terminate` records with `DaemonExec` and re-adopts `Preserve` ones (K17 rule 2, phase 03 section 5.5). A record-less child gets the env-marker fallback on Linux (`/proc/<pid>/environ`) and on macOS (`jcode_process::snapshot::environ`, `KERN_PROCARGS2`), identity-checked. Reaping is unchanged. |

### 4.3 Classification of every production spawn site (research 03 section 2)

Owner kinds: `S` = `Session { session_id }`, `Srv(x)` = `Server { scope: "x" }`. Containment: `NS` = `NewSession`, `NG` = `NewGroup`, `Job` on Windows unless stated. DropAction: `TT` = `TerminateTree`, `Det` = `Detach`. "Exec" is the `on_daemon_exec` value (K08). Allowlist classes (K23): `user-handoff`, `jcode-runtime`, `self-bounded`, `bounded-one-shot`, `exec-in-place`, `sdk-host`. Every allowlist entry names exactly one of them.

**Migrated by this phase**

| Site (baseline) | Owner | Role | Containment | DropAction | Exec | Task |
| --- | --- | --- | --- | --- | --- | --- |
| `jcode-base/src/mcp/client.rs:366-387`, pooled | `Srv(mcp-pool)`, label = server | McpServer | NG / Job | TT | Terminate | L06-01, L06-02 |
| same, owned (`shared:false`, channel, session, plugin) | `S`, or `Srv(mcp-unbound)` when the manager has no session id | McpServer | NG / Job | TT | Terminate | L06-01, L06-03 |
| `jcode-provider-claude-code-runtime/src/process.rs:278-314` | `S` from `launch.jcode_session`, or `Srv(claude-code-unbound)` while no session is bound | ProviderCli | NS / Job | TT | Terminate | L06-06 |
| `jcode-base/src/browser_session.rs:222-297` | `S` | Service | NG | Det | Preserve | L06-07 |
| `jcode-base/src/provider/chatgpt_web_instance.rs:484-502` | `Srv(chatgpt-web)` | Browser | NG (Unix only) | TT | Terminate | L06-08, L06-09 |
| crashpad of that Chrome (discovered) | `Srv(chatgpt-web)`, label `crashpad` | Browser | none (escaped) | n/a | Terminate | L06-09 |
| `jcode-app-core/src/tool/lsp.rs:332-357` | `S` | LanguageServer | NG / Job | TT | Terminate | L06-10 |
| `jcode-base/src/hooks.rs:376-407` | `S`; `Srv(hooks)` for `session_end` and session-less events | Hook | NS / Job | Det | Preserve | L06-11 |
| `jcode-voice/src/dictation.rs:32-50` | `S` when known, else `Srv(voice)` | Other | NG / Job | TT | Terminate | L06-12 |
| `jcode-tui/src/tui/app/dictation.rs:92`, `:254-293`, `:494-516` | client process, call-scoped | Other | NS / Job | TT | n/a | L06-12 |
| `jcode-base/src/mobile_runner_process.rs:66` | `Srv(mobile-runner)` | Other | NG / Job | TT | Terminate | L06-13 |
| `jcode-app-core/src/tool/selfdev/build_queue.rs:93-106` | `S` | Other | NG / Job | TT | Terminate | L06-13 |
| `jcode-app-core/src/server/debug_testers.rs:113,177` | `Srv(debug-testers)` | Other | NG / Job | Det | Preserve | L06-13 |
| `jcode-app-core/src/tool/selfdev/ui_diff.rs:126,220` | `S` | Other | NG / Job | TT | Terminate | L06-13 |
| `jcode-sdk/src/launch.rs:474-493` | none: an unowned daemon launch (D1 class `sdk-host`), spawned through `jcode_process::detached::spawn_detached_without_console_window` (K07), so the site needs no raw-spawn entry | n/a | `setsid` on Unix; `CREATE_NEW_PROCESS_GROUP` and `CREATE_NO_WINDOW` on Windows, as today | n/a | n/a | L06-14 |
| `src/cli/debug.rs:256-265` | none: the daemon (D1 class `jcode-runtime`), launched through `spawn_server_notify` on Unix and the phase 05 K20 launch on Windows, so the site needs no raw-spawn entry | n/a | `setsid` on Unix; `CREATE_NEW_PROCESS_GROUP` and `CREATE_NO_WINDOW` on Windows | n/a | n/a | L06-14 |

**Migrated by another phase**

| Site | Phase |
| --- | --- |
| `tool/bash.rs` (all rows of research 03 section 2.1), `background.rs` kill paths | [04](04-shell-execution-ownership.md) |
| `server/client_actions.rs:201-228` with `server/input_shell_output.rs:3-13`, and TUI `input/shell_commands.rs:49-62` (`!cmd`, F25) | [04](04-shell-execution-ownership.md) |
| `tool/remote_exec.rs:135-142` | [04](04-shell-execution-ownership.md) |
| `src/cli/commands.rs:2545-2613` server kill path (F38) | [05](05-session-and-server-lifecycle.md) |
| `platform.rs:290,409,446,466,499` helpers; `hooks/process.rs` group guard, which also runs the plugin hook commands built at `hooks/plugin_hooks.rs:367-390`; `voice/command_capture.rs:209-242`; `cloud_git.rs`, `cloud_environment.rs`, `ssh_transport.rs` exemplars (F28) | [01](01-process-primitives-crate.md) |

**Allowlisted (no ownership change)**

| Site | Class | Reason |
| --- | --- | --- |
| `session_launch.rs` terminal launches, focus hook, Windows terminals; `terminal_launch.rs:59-72`; `jcode-terminal-launch` (builders only, spawner injected) | user-handoff | a window the user works in |
| `terminal_launch.rs:131-152` spawn hook | user-handoff | user-configured hook that may own its terminal (comment `:143-145`) |
| `jcode-desktop-open/src/lib.rs:80-101,236-257`; `companion_client.rs:282` (`open::that_detached`); other `open::that` and `open::that_detached` calls: `mcp/oauth.rs:1352`, TUI `helpers.rs:217`, `src/cli/account.rs:58`, `src/cli/commands.rs:1080`, `src/cli/login.rs:1459`; `jcode-base/src/browser.rs:2233` (`open` of the built Safari bridge app) | user-handoff | opens a file, URL or app in the user's session |
| `commands_desktop.rs:80-106`; `jarvis_launch.rs:55-97`; `ambient/runner_cycle.rs:70-82`; `windows_setup.rs:321-322`; `jcode-setup-hints` terminal closures (`lib.rs:1098`, `cli_launch_hints.rs`, `macos_hotkeys.rs`, `linux_niri.rs`, `keymap/terminal.rs`) | user-handoff | a visible app or terminal window |
| `jcode-base/src/browser.rs:1940-1997` | user-handoff | the user's own browser |
| `src/cli/commands/menubar.rs:191-209` | user-handoff | menu-bar app the user quits |
| `server/socket.rs:345-432`; `src/cli/dispatch.rs:1469-1498` (the Windows branch moves to `jcode_process::detached` under K20, phase 05) | jcode-runtime | the daemon, which is the supervisor root |
| `src/cli/companion_autostart.rs:54-77`; `windows_setup.rs:284-290,342-360`; `jcode-base/src/browser.rs:1441` (`ensure_relay_host_running`: the Safari relay host, started detached once per user and found by its port, `:1421-1430`); `tool/bridge_reload.rs:200-217` (API bridge); `jcode-build-support/src/lib.rs:585-655` (temp `serve` bound by `JCODE_SERVER_OWNER_PID` and 300 s idle) | jcode-runtime | jcode's own per-user services with their own stop path |
| `src/cli/cloud_session_ops.rs:415-432` | self-bounded | headless turn runner on the cloud host. It exits with its turn; the turn's processes are owned by that host's session (D2). |
| `src/cli/cloud_mux.rs:121-145` | self-bounded | ControlMaster exits `ControlPersist` seconds after its last session |
| `jcode-base/src/power_inhibit.rs:201-262` | self-bounded | `caffeinate -t 150` / `sleep 150` TTL, plus kill on stop and on Drop |
| `jcode-tui/src/tui/app/commands_cloud.rs:319,400` | self-bounded | user-run `jcode cloud` subcommands (move, return, prepare, replace, reload, where and others) that must finish their migration (INFERRED); they cannot be cancelled today (`:220-221`) |
| `server/reload.rs:272`, `runtime_upgrade.rs:286,353`, `src/cli/{hot_exec,tui_launch,startup,hibernate_wait,ssh,cloud_move}.rs` exec sites | exec-in-place | `replace_process`: no new process |
| `tool/browser.rs:1141-1185` bridge CLI per action; `tool/desktop_selfdev.rs:450-475`; `network_retry.rs:574-611`; `runtime_upgrade.rs:101-110`; `session_launch.rs:578,679,687,807,815` (`where`); `ssh_remote.rs:129,144,161,244`; `notifications.rs`, `session_window.rs`, `session_rebuild.rs`, `update.rs` one-shots; `tool/computer/*`; `tool/selfdev/{logs,status,setup}.rs`; `ambient/schedule.rs:123`; `agent/utils.rs:30`; `overnight.rs:707`; `update_dev_guard.rs:88`; `auth/claude.rs:952,1040`; `auth/copilot.rs:575`; `auth/google/setup.rs:104,118`; `prompt.rs:840,859,873,982`; `github.rs:40`; `gateway/config.rs:44,74`; `plugin.rs:576-592`; `chatgpt_web_instance.rs:465` (`--version`) and `:952-959` (bridge, 45 s); claude-code `lib.rs:90` (probe, 25 s) and `:837` (one-shot, no tools); `src/cli/login.rs:956`; `provider_activity_oauth.rs:768`; `voice/speech.rs:139,321`, `speech/http.rs:384`; `lid_override.rs:352,372`; companion `voice.rs:601`; TUI `auth_remote/command.rs`, `mobile_inventory.rs:119-131`, `justrust_status.rs:268-293`, `herdr.rs:341`, `terminal_events.rs:307`, clipboard, sounds, `video_export.rs`, `$EDITOR`; `jcode-setup-hints` probes; `linux_prerelease.rs:46`; git in `source_state.rs`, `paths.rs`, `build.rs:292`; `markdown_latex_image.rs:801-827`; `mermaid_runtime.rs:163`; `terminal-image/display.rs:15,466`; `src/cli/{cloud_env,cloud_move,cloud_move/transport,cloud_diagnostics}.rs`. Not in research 03 section 2: `tool/bridge_reload.rs:250` (`--help` probe, 10 s); `jcode-base/src/browser.rs:509` (bounded listener probe), `:1480` (bridge host probe, timeout plus `kill_on_drop`), `:1896,1909` (`pgrep`, `tasklist`), `:2156,2170,2207` (Safari bridge build with `xcrun`, `xcodebuild`); `browser_detect.rs:519,534,551`; `browser_native_host.rs:135`; `browser_safari.rs:57` (`osascript`, at most 30 s); `browser_update.rs:234` (`pkill -f` of old bridge hosts); `jcode-setup-hints/src/macos_launcher.rs:288,298` (`lsregister`); TUI `commit_log.rs:50`, `helpers/git_watch.rs:117,183`, `helpers_environment.rs:14,206,228,242,286`, `input.rs:169,179`, `info_widget_timeline.rs:140`, `window_visibility.rs:196`; `src/cli/cloud_ephemeral.rs:97,289,317`, `cloud_managed.rs:65`, `cloud_move/repo_restore.rs:63`, `cloud_runtime.rs:142,166,183,188,215`, `selfdev.rs:50` | bounded-one-shot | Awaited by the caller with a deadline, `kill_on_drop`, or a group kill, and expected to start no long-lived descendants. Each entry records its bound. |
| `jcode-sdk/src/launch.rs:223,268` (API bridge owned by `LaunchedInstance`); `jcode-sdk/src/ssh.rs:234,636-646`; `jcode-sdk/src/auth.rs:477-527,646`; `jcode-sdk/src/worktrees.rs:26` (`git`, awaited) | sdk-host | runs in a third-party host process; owned and stopped by SDK `Drop` |

No row of research 03 section 2 is left unclassified. A repo search at the baseline (`Command::new`, `tokio::process::Command`, `std::process::Command`, `posix_spawn`, `CreateProcess`, `ShellExecute`, `open::that`, outside test code) found the further sites marked "Not in research 03 section 2" above and the Safari relay host; they are classified here. `TerminalCommand::new` matches in TUI `auth.rs`, `tui_state.rs`, `update_rehearsal.rs` and `jcode-companion/src/server.rs` are builders that spawn through `terminal_launch` (user-handoff). Section 2.7 (test-only) needs no entry, because the phase 00 checker exempts `#[cfg(test)]`, `*_tests.rs` and `tests/`.

## 5. Tasks and sequencing

Each task ends with its acceptance check. Tests use fake children, an isolated `JCODE_HOME` and `JCODE_TEST_SESSION=1`, and run on macOS, Linux and Windows unless a row says otherwise.

| Task | Milestone | Files (budget) | Work | Acceptance |
| --- | --- | --- | --- | --- |
| L06-01 | V1 | `mcp/client.rs` (<=470), `mcp/client/handle.rs` (<=300), `mcp/client/stdio_child.rs` (<=200), `mcp/client_tests.rs` (<=200) | Extract `McpHandle` and the tests. Move the stdio spawn into `stdio_child::spawn` with the `ProcessOwner` parameter, role, containment, marker, `on_daemon_exec: Terminate` and `TerminateTree`. Replace `kill_process_group` and `Drop` with `OwnedChild`. Implement the spec shutdown order. | `cargo test -p jcode-base mcp::client` passes, plus new tests. (a) A fake server that ignores stdin EOF gets SIGTERM, then SIGKILL after the grace; on Windows its job is closed. (b) An `npx`-style wrapper whose node grandchild stays in the group: both are gone within `grace + 1 s` of `shutdown` and of `Drop`. (c) The ledger holds one `McpServer` record per spawn, marked `Exited` after shutdown. |
| L06-02 | V1 | `mcp/pool.rs` (<=360), `mcp/pool/connect.rs` (<=280), `mcp/pool/leases.rs` (<=220), `mcp/pool_tests.rs` (<=260) | Extract the connect machinery. Replace `ref_counts` with per-session leases, and add `release_session`, `rename_session` and the idle stop timer, armed at spawn (K27) and re-armed when the lease count drops to zero. Pooled spawns pass `Srv(mcp-pool)`. | New tests: (a) two sessions lease, one releases, the server stays; the second releases, and the server stops after `mcp_idle_timeout` (test value 200 ms) with reason `PoolIdle`. (b) A lease taken before expiry cancels the stop. (c) `rename_session` keeps the count. (d) A connect through `connect_inner` counts exactly one lease (regression for `manager.rs:368-381`). (e) With `supervision = false`, idle stop only writes `would_terminate` audit lines (D14, K48). (f) A pooled server that no session ever leases stops `mcp_idle_timeout` after its spawn, with reason `PoolIdle` (K27). |
| L06-03 | V1 | `mcp/manager.rs` (<=460), `mcp/manager/connections.rs` (<=280), `mcp/manager/tool_calls.rs` (<=230), `mcp/manager_tests.rs` (<=360), `mcp/manager_provenance_tests.rs` (<=230), `jcode-app-core/src/tool/mod.rs` (2-line change: pass the session id to `McpManager::for_dir`) | Extract as in section 4.1. Owned clients pass `S(session_id)`. Add `close()` and `Drop` (release fallback). Use `lease` in `connect_all` and `connect_inner`. Hand phase 05 the calls to make from `session_ended` (`close`) and from resume (`rename_session`). | Tests: (a) dropping the last `Arc<RwLock<McpManager>>` releases its leases; (b) `close()` on a manager with one owned and one pooled server terminates the owned process and releases the lease; (c) `ProcessSupervisor::owned(S(id))` lists the owned MCP record; (d) `terminate_owner(S(id))` with the manager still alive stops the owned server, and the manager reports it closed and reconnects on the next call. |
| L06-04 | V1 | `inherited_children.rs` (<=260) | Exec cleanup as in section 4.2: claim the startup snapshot, leave recorded children to `consume_handoff`, replace the macOS stub at `:62-69`, and keep the Linux env check, both for record-less children only. Needs `jcode_process::snapshot::environ` on macOS (phase 01 handoff). | Tests in a re-exec harness (the test binary re-execs itself after spawning a fake MCP child), on Linux and macOS: (a) a recorded `Terminate` child is not signalled by `inherited_children::start()`; the successor's `consume_handoff` terminates it and its record closes as `Reaped` with reason `DaemonExec`; (b) an unrecorded child carrying `JCODE_MCP_CHILD` is killed on both OSes; (c) a recorded `Preserve` child (fake bridge daemon) survives the exec; (d) a PID whose identity no longer matches is not signalled; (e) `grep -n 'libc::kill' crates/jcode-base/src/inherited_children.rs` is empty (the raw group SIGKILL of `:101-106` is now `signal::kill_group`, phase 01 section 3.4). |
| L06-05 | V1 | `mcp/pool_tests.rs`, `mcp/client_tests.rs` (inside the budgets above) | Crash and grandchild coverage for MCP. | (a) Supervisor-level crash test: write records under a dead `daemon_instance`, call `reconcile_startup` (K17). The fake pooled server (`Server` owner) is terminated at once with reason `DaemonStop` (rule 6). The fake owned server (`Session` owner, no tombstone) enters `OrphanPending` and is terminated with reason `OrphanGraceExpired` when `orphan_grace` (test value 200 ms) passes (rule 5); with an owner tombstone present it is terminated at once with reason `SessionEnded` (rule 4). (b) A fake server that starts a `setsid` grandchild and a double-forked grandchild: both are terminated by `terminate_owner` on Linux (subreaper) and Windows (job). On macOS the setsid grandchild is terminated (kqueue lineage, T5), and the double-fork escape is recorded as a measured residual for phase 13. |
| L06-06 | V2 | `jcode-provider-claude-code-runtime/src/process.rs` (<=430), `child_handle.rs` (<=220), `tests/fake_cli.rs` (existing, new cases) | Spawn through `OwnedCommand` with `S` taken from `launch.jcode_session` (the jcode session, not the Claude session UUID in `launch.spec.session`; `Srv(claude-code-unbound)` while the slot is empty), role `ProviderCli`, `NS` on Unix and `Job` on Windows, and `on_daemon_exec: Terminate`. `ChildHandle::shutdown`: drop stdin, wait 500 ms, then `TerminationPlan` on the group or job. Drop gives `TerminateTree`. | `cargo test -p jcode-provider-claude-code-runtime` passes, plus new fake-CLI cases: (a) the fake CLI starts a stdio child (MCP-like) and a background `sleep`; after `shutdown`, all three are gone; (b) the same after the provider is dropped without `shutdown`; (c) `terminate_owner(S(id))` stops them while the provider is alive, and the next turn respawns a child; (d) the CLI's pgid differs from the test process's pgid. |
| L06-07 | V3 | `browser_session.rs` (<=420), `browser_session_tests.rs` (existing, new cases) | Spawn through `OwnedCommand` with `S(session_id)`, role `Service`, `NG`, an argv marker (`session start <name>`), `Det` and `Preserve`. `reset_browser_session_for` uses `terminate_record` (identity-checked) and falls back to file removal only. Add `sweep_stale_session_files()`; the startup sweep is wired by phase 05 S3 next to `reconcile_startup`, and the session-end sweep runs after `terminate_owner` in phase 05 S1. | Tests on Linux and macOS with a fake bridge binary that writes the pid file and listens on the socket: (a) `terminate_owner(S(id))` stops it and the next `ensure_browser_session_for` starts a fresh one; (b) a stale pid file with a dead PID is removed by the sweep; (c) a pid file whose PID is alive but unrecorded is left to phase 03's legacy pass and not signalled; (d) a PID reused by an unrelated process is not signalled by `reset_browser_session_for`. |
| L06-08 | V3 | `chatgpt_web_instance.rs` (<=480), `chatgpt_web_instance/{cdp.rs,process.rs,session_export.rs}`, `chatgpt_web_instance_tests.rs` | Extract. Discovery is `find_chrome`, which calls `chromium_executable(ChromiumChoice::ChromeOnly)` after phase 07 L07-01 (K26). Launch through `OwnedCommand` with `Srv(chatgpt-web)`, role `Browser`, `NG`, the profile marker, `TT` and `Terminate` (K08); append `chrome_hardening_args()`. Call `reap_stale_profile_holders` after `ProfileLock::acquire` and before spawning (K24). The idle reaper and `shutdown()` keep `Browser.close`, then `terminate_record`. | Unix tests with a fake Chrome (a script honouring the fd 3/4 pipe protocol that spawns two helper children with the profile argv): (a) `shutdown()` leaves no process carrying the profile marker; (b) a fake Chrome left from a killed test process is reaped by the next launch while the lock is held; (c) a holder whose lock is held by another live process is not touched; (d) the ledger has one `Browser` record per launch; (e) with a fake Edge and a fake Chrome on `PATH`, `find_chrome` returns the Chrome binary, as at the baseline. |
| L06-09 | V3 | `browser_process.rs` (<=240), `browser_process_tests.rs` (<=260) | Crashpad correlation (section 4.2, K25) and the hardening args. The chatgpt-web launch calls `attribute_crashpad` 2 s and 5 s after spawn and registers each match through `register` with its already-running identity (K11). Phase 07 calls the same function for the managed browser. | (a) Unit tests over synthetic `ProcessInfo` sets: the match rule accepts the OBSERVED 16326/16328 shape and rejects a crashpad whose bundle also launched an unowned main process in the window (the 54891/54909 shape). (b) An opt-in real-browser test on macOS and Linux (`JCODE_TEST_REAL_CHROME=1`, private profile, CI on the phase 00 runners) launches the installed Chrome headless, stops it through `terminate_owner`, and asserts no `chrome_crashpad_handler` started in the window survives. It also records whether the hardening flags suppress crashpad (the UNVERIFIED claim). |
| L06-10 | V3 | `tool/lsp.rs` (<=460), `tool/lsp/client.rs` (<=200), `tool/lsp_tests.rs` (<=420) | Extract. Spawn through `OwnedCommand` with `S(ctx.session_id)`, role `LanguageServer`, `NG`/`Job`, `TT` and `Terminate`. `shutdown` keeps the LSP exchange, then terminates the tree. | Using the existing fixture `tool/lsp_fixture.py` extended with a `--spawn-grandchild` flag: after a tool call returns, and after the call future is dropped mid-request, neither the server nor its grandchild is alive. |
| L06-11 | V3 | `hooks.rs` (<=400), `hooks/observer.rs` (<=120), `hooks/gate.rs` (<=150), `hooks/feedback.rs` (<=80), `jcode-config-types/src/lib.rs` (doc comment at `:868-871` only) | Extract. `dispatch_observer` spawns through `OwnedCommand` with the owner rule from section 4.3, `NS`/`Job`, `Det` and `Preserve`; the supervisor reaps on exit. Update the doc comment: observers stop when their session ends, and `session_end` hooks run under the daemon scope. | Tests in `hooks_tests.rs`: (a) an observer hook that runs `sleep 600` is terminated by `terminate_owner(S(id))`; (b) a `session_end` hook survives the session's teardown and is owned by `Srv(hooks)`; (c) a hook that backgrounds a grandchild (`sleep 600 &`) is terminated with it; (d) dispatch still returns without waiting; (e) `build_hook_process` (`hooks.rs:356-368` at the baseline) calls `jcode_process::detached::hide_console_window` and `grep -n 'CREATE_NO_WINDOW' crates/jcode-base/src/hooks.rs` is empty (phase 01 section 3.4). |
| L06-12 | V3 | `jcode-voice/src/dictation.rs` (<=440), `dictation/command.rs` (<=120), `dictation/focus.rs` (<=220); `jcode-tui/src/tui/app/dictation.rs` (<=430), `dictation/process.rs` (<=130), `dictation_tests.rs` (<=80) | Voice: `OwnedCommand` with `TT`; on timeout run `TerminationPlan` before returning the error. TUI: keep SIGINT as the stop request, then escalate with `TerminationPlan` (grace `termination_grace_ms`) on stop, timeout and drop. Uses jcode-process `containment` and `terminate` directly (call-scoped, no record), so the TUI site keeps an allowlist entry of class `bounded-one-shot`. | (a) `run_command("sleep 600", 1)` returns a timeout error and no `sleep` survives; (b) a TUI dictation command that traps SIGINT is gone `grace + 1 s` after stop; (c) the existing `dictation_tests.rs` (voice) and the moved TUI tests pass. |
| L06-13 | V3 | `mobile_runner_process.rs` (<=140), `selfdev/build_queue.rs` (<=440), `selfdev/build_process.rs` (<=120), `selfdev/build_actions.rs` (<=420), `selfdev/test_actions.rs` (<=160), `selfdev/ui_diff.rs` (<=300), `server/debug_testers.rs` (<=360) | Mobile runner: `Srv(mobile-runner)`, `NG`, `TT`; termination on error, timeout and drop. Build queue: extract; `S`, `NG`/`Job`, `TT`; `do_cancel_build` uses `terminate_record`. ui_diff: `S`, `TT`, 120 s deadline. Debug testers: `Srv(debug-testers)`, `Det`, `Preserve`; store `record_id` in the testers JSON; `stop` calls `terminate_record`. | (a) `mobile_runner_process_tests.rs` gains a fake `jcode run` that starts a grandchild; a timeout leaves neither. (b) A cancelled fake build whose program starts a grandchild (`sh -c 'sleep 600 & wait'`) leaves nothing. (c) ui_diff with a script that hangs returns an error at the deadline, with no survivor. (d) Tester `stop` on a recycled PID sends nothing (identity mismatch), and on a live tester stops its group. |
| L06-14 | V3 | `jcode-sdk/src/launch.rs` (<=500), `launch_process.rs` (<=200), `launch_home.rs` (<=100), `launch_unit_tests.rs` (<=330); `src/cli/debug.rs` (<=300) | Starts after L01-20 (X3) has added `jcode-process` to `crates/jcode-sdk/Cargo.toml` (K07). SDK: extract, and replace the local copies with calls into the crate: `spawn_detached` (`launch.rs:474-493`) becomes `jcode_process::detached::spawn_detached_without_console_window`, which gives `setsid` on Unix and keeps `CREATE_NEW_PROCESS_GROUP` and `CREATE_NO_WINDOW` on Windows; `stop_daemon_pid`, `signal_process_group`, `process_exists` and `terminate_child` (`:561-639`) become `jcode_process::terminate` and `identity::is_running` (phase 01 section 3.4 row for `launch.rs`). debug.rs: on Unix call the same `spawn_server_notify` the dispatcher uses (`src/cli/dispatch.rs:1491`); on Windows use the same `jcode_process::detached` launch that phase 05 gives the dispatcher (K20). | (a) SDK test: a fake `jcode serve` launched by `ensure_runtime` has `getsid(pid) == pid` and survives SIGINT to the launching process group; (b) `cargo test -p jcode-sdk` passes on macOS, Linux and Windows, including the moved tests; (c) `jcode debug start` against a private socket leaves a daemon whose sid differs from the shell's; (d) `grep -nE 'fn (spawn_detached\|stop_daemon_pid\|signal_process_group\|process_exists\|terminate_child)' crates/jcode-sdk/src` finds no definition, and the phase 00 raw-spawn checker reports no entry for `launch.rs:474-493` or `src/cli/debug.rs`. |
| L06-15 | V3 | `scripts/raw_spawn_allowlist.json` (patch to phase 00, about 140 entries) | One entry per allowlisted site in section 4.3 in the phase 00 schema `{path, symbol, kind, count, class, owner, reason}`. `class` is exactly one K23 class (`user-handoff`, `jcode-runtime`, `self-bounded`, `bounded-one-shot`, `exec-in-place`, `sdk-host`); `reason` states the bound for `self-bounded` and `bounded-one-shot` entries. The terminal-launch hook, menubar and the other user-handoff sites carry the confirmation from section 3.6. | `python3 scripts/check_raw_spawns.py --report --json` lists zero unclassified spawn sites under `crates/` and `src/` outside test code; every entry's `path:symbol` resolves; every entry owned by `phase06-service-processes` has a single `class` from the K23 list, never `pending` (an entry with no class, a class outside K23 plus `pending`, or a `pending` entry without `migrate_by` fails `scripts/test_check_raw_spawns.py`). |
| L06-16 | V3 | `architecture/process-supervision-ownership.json` and `architecture/extraction-decisions.json` (patches to phase 00) | Ownership records and extraction decisions for every file in section 10; headers rendered with `scripts/architecture/render_headers.py`. New records go only into `architecture/process-supervision-ownership.json` with owner `phase06-service-processes`; a file that already has a record keeps its owner (K33). | `python3 -m scripts.architecture.check --changed-from <phase-06-base>` passes on the touched scope; every new file is at or under its budget (`wc -l`). |
| L06-17 | V3 | `tests/e2e/service_process_ownership.rs` (new, <=400) and one `mod` line in `tests/e2e/main.rs`; it lives in the root package because only that package's integration tests get `CARGO_BIN_EXE_jcode` (`tests/e2e/binary_integration.rs:117`) | End-to-end runtime check: a selfdev build on a private socket and `JCODE_HOME` with `JCODE_TEST_SESSION=1`, fake MCP (pooled and owned), a fake `claude`, a fake bridge and an observer hook. Close the session, then stop the daemon. | After session close only the pooled MCP server remains, and it stops after the idle timeout; after `jcode server stop` no process carrying the test's owner marker remains. Runs on macOS, Linux and Windows (Windows skips bridge and chatgpt-web); the FreeBSD VM run is L06-21. |
| L06-18 | V1 | `inherited_children.rs` (within 260) | FreeBSD exec cleanup (D15). The `imp` module and the `start()` dispatch gain `target_os = "freebsd"`. `children_of(pid)` lists the processes whose `ki_ppid` equals the daemon pid from `jcode_process::snapshot` (phase 01, `KERN_PROC_ALL`); `has_mcp_marker(pid)` reads `KERN_PROC_ENV` through `snapshot::environ` and looks for `JCODE_MCP_CHILD=`. A child whose environment cannot be read (other uid, setuid-tainted) is not killed. The rest of `start()` is the section 4.2 contract (claim the snapshot, leave recorded children to `consume_handoff`, record-less children only). Zombie reaping is the claim-aware FreeBSD sweep of phase 02, not `waitpid` here. With `supervision = false` the FreeBSD marker kill is off, because FreeBSD had no such kill before the plan (section 7). | The L06-04 re-exec harness on FreeBSD 15.1: (a) to (d) of L06-04 pass; (e) an exited unrecorded child that is not claimed is reaped by the sweep and leaves no zombie within 3 s of the exec; (f) a child with `JCODE_MCP_CHILD` set whose environment is unreadable (a setuid helper) is left running and the test log shows one `Degraded` line. |
| L06-19 | V3 | `tool/bridge_reload_freebsd.rs` (new, <=120), `tool/bridge_reload.rs` (507, +6 cfg lines), `browser_freebsd.rs` (new, <=100), `browser.rs` (2271, +8 cfg lines) | FreeBSD bridge and browser detection (D15). `listener_pid(socket)` finds the same-uid process whose open file table holds an `AF_UNIX` socket with `kf_sa_local` equal to the socket path, through `snapshot::fds` (`KERN_PROC_FILEDESC`, phase 01), and returns `None` when no process matches or the table is unreadable. `running_launch(pid)` builds the NUL-separated cmdline from `KERN_PROC_ARGS` and the exe from `KERN_PROC_PATHNAME` and calls the existing `parse_cmdline`. `is_browser_running(kind)` matches `kind.process_names()` against `ki_comm` of live non-zombie processes of the current uid; `launch_browser_detached` reuses the Linux `kind.linux_commands()` loop on FreeBSD. The user-handoff allowlist class of `browser.rs:1940-1997` is unchanged. | Unit tests with fake `ProcessInfo` and fake file tables, run on all OSes; `cargo test -p jcode-app-core bridge_reload_freebsd` and `cargo test -p jcode-base browser_freebsd` in the FreeBSD 15.1 VM: a real `UnixListener` in a child process is found by `listener_pid` and the pid equals the child's; a stale bridge is replaced by the reload test of `bridge_reload.rs:469-503` (re-run on FreeBSD); a `sleep` renamed through `exec -a firefox` is seen as the running browser, a zombie is not; with a fake `firefox` script on `PATH`, `launch_browser_detached` returns true. |
| L06-20 | V3 | `provider/chatgpt_web_instance/process.rs` (within 330), `provider/chatgpt_web_instance_tests.rs` (within 270) | FreeBSD chatgpt-web Chrome (D15). Discovery is unchanged: the `chrome` candidate resolves `/usr/local/bin/chrome`. Before spawning on FreeBSD, `launch` reads `kern.ipc.shm_allow_removed` with `sysctlbyname`; when it is 0 it returns the error "Chrome on FreeBSD needs `sysctl kern.ipc.shm_allow_removed=1` (its wrapper script exits 1 without it). Run it as root and add the line to /etc/sysctl.conf." and spawns nothing. The launch registers one `Browser` record and calls no `attribute_crashpad` (there is no crashpad on BSD). `chrome_hardening_args()` stay (harmless). If the VM measurement shows the headless launch fails without `--no-sandbox` and succeeds with it, the FreeBSD branch of the launch args appends `--no-sandbox` and logs one warning "Chrome on FreeBSD runs without a sandbox"; otherwise nothing is added. The measurement result is written to phase 13's F-9 row. | FreeBSD 15.1 VM: (a) with the sysctl at 0 (set in the test, restored after), `launch` returns the error above and spawns nothing; (b) with a stub `chrome` script on `PATH` that honours the fd 3/4 pipe and spawns two profile-marked helpers, L06-08 (a) to (d) pass; (c) if `pkg install -y chromium` succeeds in the job, a real headless launch answers `Browser.getVersion` on the pipe and `shutdown()` leaves no process carrying the profile path (the job records whether `--no-sandbox` was needed; if the package does not install, the stub run is the gate and the real-browser run is a documented manual step in phase 14's runbook). |
| L06-21 | V1, V2, V3 | `mcp/pool_tests.rs`, `mcp/client_tests.rs`, `jcode-provider-claude-code-runtime/tests/fake_cli.rs`, `browser_session_tests.rs`, `tool/lsp_tests.rs`, `hooks` tests, `tests/e2e/service_process_ownership.rs` (all within their budgets) | FreeBSD runs of the service suites (D15): no new production code, because every spawn site of section 3.7 is shared `cfg(unix)` code. The suites compile and run in the FreeBSD VM job of phase 00. The one assertion that differs: a setsid'd grandchild of a fake MCP server, of the fake `claude` and of a fake LSP is found through the reaper subtree and ends with its record. | In the FreeBSD 15.1 VM: L06-01 (c), L06-02, L06-05 (a) and (b), L06-06 (a) to (d), L06-07, L06-10 and L06-11 acceptance tests and L06-17 pass; the L06-17 session close and daemon stop leave no fake child in `ps`. |

Sequencing: L06-01, then L06-02 and L06-03 (they touch disjoint files but L06-03 calls `lease`), then L06-04 and L06-05. L06-06 is independent. L06-07 to L06-14 are independent of each other; L06-09 follows L06-08. L06-15 to L06-17 come last. L06-18 follows L06-04; L06-19 and L06-20 are independent of each other (L06-20 follows L06-08); L06-21 runs last, after the FreeBSD job of phase 00 exists.

## 6. Parallel lanes, dependencies and locks

| Lane | Tasks | File locks |
| --- | --- | --- |
| MCP | L06-01 to L06-05 | `crates/jcode-base/src/mcp/**`, `inherited_children.rs`; 2 lines of `jcode-app-core/src/tool/mod.rs` |
| Provider | L06-06 | `crates/jcode-provider-claude-code-runtime/src/{process.rs,child_handle.rs}`, `tests/fake_cli.rs` |
| Browser | L06-07 to L06-09 | `browser_session.rs`, `browser_process.rs`, `provider/chatgpt_web_instance*` |
| Tools and hooks | L06-10, L06-11, L06-13 | `tool/lsp*`, `hooks*`, `tool/selfdev/{build_*,test_actions,ui_diff}.rs`, `server/debug_testers.rs`, `mobile_runner_process.rs` |
| Clients | L06-12, L06-14 | `jcode-voice/src/dictation*`, `jcode-tui/src/tui/app/dictation*`, `jcode-sdk/src/launch*`, `src/cli/debug.rs` |
| Governance | L06-15 to L06-17 | patches to phase 00 files; the new integration test |

Cross-phase dependencies:
- Phase 01: `OwnedCommand`, `TerminationPlan`, `snapshot::environ` on macOS (K02), markers, `detached`, and the `jcode-sdk` dependency on `jcode-process` (L01-20, K07).
- Phase 02: T5 lineage for setsid grandchildren (V1).
- Phase 03: `on_daemon_exec` (K08), `ReapReason::{PoolIdle, DaemonExec}` (K10), the `Server` reconcile rule (K17 rule 6), `register` for an already-running process (K11) and the `mcp_idle_timeout` key (K30).
- Phase 05: calls `McpManager::close`, `SharedMcpPool::rename_session` and `browser_session::sweep_stale_session_files` from `session_ended`, resume and startup.
- Phase 07 reuses `browser_process.rs` (K25) and provides `chromium_executable` with the `ChromeOnly` filter (K26, L07-01).
- Phase 03's legacy pass (its section 5.4) discovers the K24 sources (bridge session daemons, chatgpt-web profile holders); phase 12 proves it on upgraded installs.

`server.rs`, `bash.rs` and `background.rs` are not edited by this phase.

## 7. Configuration, migration, rollback and data scope

- New key `processes.mcp_idle_timeout` (K30), default `"10m"`, env `JCODE_PROCESSES_MCP_IDLE_TIMEOUT`. The timer starts at spawn and restarts when the lease count drops to zero (K27). `"0s"` stops a pooled server as soon as its last lease is released, and right after spawn when nothing leases it. Validation is a duration of at most `"24h"`. Phase 03 adds it to `ProcessSupervisionConfig` and the template; phase 13 measures the default.
- No other key. Hooks keep their documented fire-and-forget behaviour, bounded by owner lifetime.
- Migration: the first exec from a pre-plan binary finds unrecorded MCP children. The env marker kills them on Linux as today and now on macOS and FreeBSD too. Unrecorded bridge daemons and chatgpt-web holders go to phase 03's legacy pass (D13, K24); chatgpt-web holders of the private profile are also reaped at launch while the lock is held (K24).
- Rollback (D14): with `supervision = false`, `OwnedCommand` still writes records and applies containment, but the pool idle stop, session-end termination and exec-time ledger termination only write `would_terminate` audit lines (D14, K48). The Linux env-marker kill stays on, as before the plan; the FreeBSD one is off, because FreeBSD had none.
- Data: ledger records only (`$JCODE_HOME/processes`). The testers JSON gains `record_id`. MCP env, the claude session env and chatgpt-web cookies are never written into records; `command_summary` is redacted per phase 03.

## 8. Failures, races, cancellation and security

- **Lease races.** Idle expiry and a new lease race on the pool's lease mutex. Expiry re-checks the count under the lock and stops only at zero. A connect in flight holds a provisional lease.
- **Concurrent daemons (F39).** Records carry `daemon_instance` with its `instance_token` (K08), and reconciliation skips records of a live foreign instance (K17 rule 0). `reap_stale_profile_holders` acts only while holding `profile.lock`, so two daemons never reap each other's Chrome.
- **PID reuse.** Every stop from stored state (bridge pid file, testers JSON, ledger) is identity-checked (README 3.3). `reset_browser_session_for` no longer signals a raw PID.
- **Exec.** Pipe-controlled roles (`McpServer`, `ProviderCli`, `LanguageServer`, chatgpt-web `Browser`, build, ui_diff, voice) are `Terminate`, because the new image cannot reach them. Socket- and file-controlled ones (bridge daemon, observer hooks, debug testers) are `Preserve` and re-adopted (D5).
- **Turn cancel (D5).** Cancelling a turn drops the LSP, ui_diff and build futures, and `TerminateTree` runs. MCP servers and the claude CLI belong to the session, not the turn, and stay up.
- **Crashpad false positive.** The correlation rejects any window in which an unowned main process of the same bundle started, so the user's browser keeps its crash handler. Phase 13 measures both error rates.
- **FreeBSD.** The chatgpt-web launch refuses with an actionable error when `kern.ipc.shm_allow_removed` is 0, so a user never sees a silent wrapper exit. A bridge or Chrome helper that setsids stays in the daemon's reaper subtree and ends with its record; one that changed uid is `Unattributed` and not signalled (F-3). `listener_pid` and the environment read need the same uid and jail, so a failure returns `None` and the stale bridge is left to phase 03's legacy pass.
- **Session-end hook.** `session_end` observers use the daemon scope, so the teardown never kills the hook it just fired.
- **Security.** MCP keeps `env_clear` and its filtered env (`client.rs:355-363`). Records hold no env values. The crashpad rule only ever matches same-uid processes. Hardening flags reduce what a private browser writes outside its profile.

## 9. Surface contracts and acceptance

- **macOS:** L06-04 (marker and ledger after exec), L06-05 (kqueue lineage), L06-07 (bash-started bridge sessions), L06-09 (crashpad).
- **Linux:** same, with the subreaper.
- **FreeBSD (D15):** L06-18 (marker and zombies after exec), L06-19 (bridge and browser detection), L06-20 (chatgpt-web Chrome) and L06-21 (all service suites), in the FreeBSD VM; the reaper subtree replaces the subreaper.
- **Windows:** jobs for MCP, the claude CLI, LSP, hooks and builds (L06-01, L06-06, L06-10, L06-11, L06-13); the bridge and chatgpt-web are not built there.
- **TUI and CLI:** the `/processes` and `jcode processes` lists (phase 10) show roles and labels from this phase: `McpServer <name>`, `ProviderCli claude`, `Browser chatgpt-web` and `crashpad`, `LanguageServer <plugin>`, `Hook <event>`, and `Service browser-session`. The `/mcp` status shows pooled servers stopped by idle as "stopped (idle)", and they reconnect on the next call.
- **SDK:** L06-14.
- **Harness:** L06-17 is the runtime check.

## 10. Header policy and extraction ledger

Every new or changed file gets the version-1 header rendered by `scripts/architecture/render_headers.py`. New records go only into `architecture/process-supervision-ownership.json`, with owner `phase06-service-processes` (K33, L06-16). A file that already has a record keeps its owner: `mcp/client.rs` and `hooks.rs` stay `phase04-extensions`, and `tool/mod.rs` stays `phase00-crate-jcode-app-core` (phase 00 section 3).

| File | Lines | `//!` today | Decision |
| --- | ---: | --- | --- |
| `crates/jcode-base/src/mcp/client.rs` | 1019 | yes | Extract `handle.rs`, `stdio_child.rs` and `client_tests.rs`; result <=470 |
| `crates/jcode-base/src/mcp/pool.rs` | 769 | yes | Extract `connect.rs`, `leases.rs` and `pool_tests.rs`; result <=360 |
| `crates/jcode-base/src/mcp/manager.rs` | 1480 | yes | Extract `connections.rs`, `tool_calls.rs` and two test files; result <=460 |
| `crates/jcode-base/src/inherited_children.rs` | 196 | yes | Edit in place |
| `crates/jcode-base/src/browser_session.rs` | 346 | yes | Edit in place, <=420 |
| `crates/jcode-base/src/browser.rs` | 2271 | no | Exemption: the browser bridge and relay module is one cohesion; the change is one cfg dispatch to `browser_freebsd.rs` (L06-19). Re-review trigger: the next change to `is_browser_running` or `launch_browser_detached` |
| `crates/jcode-app-core/src/tool/bridge_reload.rs` | 507 | no | Exemption: 7 lines over; the change is one cfg dispatch to `bridge_reload_freebsd.rs` (L06-19). Re-review trigger: the next change to `listener_pid` or `running_launch` |
| `crates/jcode-base/src/provider/chatgpt_web_instance.rs` | 1403 | yes | Extract `cdp.rs`, `process.rs`, `session_export.rs` and tests; result <=480 |
| `crates/jcode-base/src/hooks.rs` | 614 | yes | Extract `observer.rs`, `gate.rs` and `feedback.rs`; result <=400 |
| `crates/jcode-base/src/mobile_runner_process.rs` | 111 | yes | Edit in place |
| `crates/jcode-provider-claude-code-runtime/src/process.rs` | 561 | yes | Extract `child_handle.rs`; result <=430 |
| `crates/jcode-app-core/src/tool/lsp.rs` | 1027 | yes | Extract `lsp/client.rs` and `lsp_tests.rs`; result <=460 |
| `crates/jcode-app-core/src/tool/selfdev/build_queue.rs` | 1070 | no | Extract `build_process.rs`, `build_actions.rs` and `test_actions.rs`; result <=440; add header |
| `crates/jcode-app-core/src/tool/selfdev/ui_diff.rs` | 290 | yes | Edit in place |
| `crates/jcode-app-core/src/server/debug_testers.rs` | 335 | no | Edit in place; add header |
| `crates/jcode-app-core/src/tool/mod.rs` | 1771 | yes | 2-line change; phase 00 records its extraction decision before L06-03 lands |
| `crates/jcode-voice/src/dictation.rs` | 690 | no | Extract `dictation/command.rs` and `dictation/focus.rs`; result <=440; add header |
| `crates/jcode-tui/src/tui/app/dictation.rs` | 549 | no | Extract `dictation/process.rs` and `dictation_tests.rs`; result <=430; add header |
| `crates/jcode-sdk/src/launch.rs` | 1048 | yes | Extract `launch_process.rs`, `launch_home.rs` and `launch_unit_tests.rs`; result <=500 |
| `src/cli/debug.rs` | 294 | no | Edit in place; add header |
| `crates/jcode-config-types/src/lib.rs` | 1686 | no | Doc comment only (L06-11); phase 00 records its decision |

## 11. Handoffs and completion gates

### 11.1 Completion gates

- **V1:** L06-01 to L06-05 and L06-18 merged and green on macOS, Linux, Windows and FreeBSD CI. F20 is closed by the L06-02, L06-04 and L06-05 acceptance tests.
- **V2:** L06-06 merged and green. F21 is closed by L06-06 (a) to (d).
- **V3:** L06-07 to L06-17, L06-19 and L06-20 merged and green, and L06-21 green in the FreeBSD VM. F22 is closed by L06-07, F23 by L06-08 and L06-09, F24 by L06-10, F26 by L06-11, and F27 by L06-12 to L06-14 plus the L06-15 entry for the terminal-launch hook.

Phase 13 traces each finding to these tests.

### 11.2 README and contract changes requested

C1 to C9 are settled by the README section 9 rulings and graph edges named in the last column, and the phase text above follows them.

| ID | Change | Evidence | Status |
| --- | --- | --- | --- |
| C1 | `ProcessRecord` v1 gains `on_daemon_exec: Preserve or Terminate` (default `Preserve`). D5 reads: an exec preserves `Preserve` records; `Terminate` records are terminated by the new image, because their control pipe is close-on-exec. | `inherited_children.rs:5-6`; piped stdio at `client.rs:374-377`, `process.rs:281-285`, `lsp.rs:351-353`; DevTools pipe at `chatgpt_web_instance.rs:471-499` | Settled by K08 |
| C2 | D7 gains a rule: a `Server`-owned record whose `daemon_instance` is dead is terminated. A pooled server or chatgpt-web cannot be re-adopted by a new daemon. | same as C1; D7 rules 1 to 4 cover only `Retained` and `Session` | Settled by K17 rule 6 |
| C3 | D1 exception classes, each named per allowlist entry: `user-handoff` (as today), `jcode-runtime` (the daemon, companion, API bridge, Windows listener and keepalive, temp build server), `self-bounded` (process-enforced bound: ControlPersist, the cloud turn supervisor, the power-inhibit TTL), `bounded-one-shot` (awaited with a deadline or kill), `exec-in-place` and `sdk-host`. | section 3.6; `cloud_mux.rs:5-12`; `cloud_session_ops.rs:328-336`; `companion_autostart.rs:54-77` | Settled by K23 and D1 |
| C4 | Section 3.4 gains `processes.mcp_idle_timeout = "10m"`. | `pool.rs:285-300` (no stop at zero) | Settled by K30 and README section 3.4; K27 adds the timer start at spawn |
| C5 | D10 and D11: on macOS the browser profile argv marker does not reach `chrome_crashpad_handler`, which double-forks to ppid 1 with `--database` in the browser's default directory. Attribution adds start-window correlation (`browser_process.rs`), which phase 07 reuses. | OBSERVED 16326/16328 (section 3.4) | Settled by K25 |
| C6 | D13 discovery adds bridge session daemons and holders of the chatgpt-web profile. A holder of the jcode-private chatgpt-web profile is reaped at launch while `profile.lock` is held, because the profile is never the user's and a stale holder blocks the launch. | `chatgpt_web_instance.rs:60-67`, `:390-427` | Settled by K24 |
| C7 | `ReapReason` gains `PoolIdle` and `DaemonExec`; `ProcessSupervisor::register` accepts an already-running identity (crashpad). | sections 4.2, 4.3 | Settled by K10 and K11 |
| C8 | `milestone-graph.json`: V1 `depends_on` adds T5. | L06-05 (b) needs setsid-grandchild lineage | Settled by README section 9.6 |
| C9 | `milestone-graph.json`: V3 `depends_on` adds X3. Under K07, L06-14 calls `jcode-process` from `jcode-sdk`, and the dependency line is added by L01-20, which belongs to X3. | phase 01 L01-20 (`crates/jcode-sdk/Cargo.toml` +1), section 7.4 | Settled by README section 9.6 |

### 11.3 Handoffs

- **Phase 00:** the K23 allowlist classes in the checker, the allowlist patch (L06-15), and extraction decisions for `tool/mod.rs` and `jcode-config-types/src/lib.rs`.
- **Phase 01:** `snapshot::environ` on macOS (`KERN_PROCARGS2`, K02), and the `jcode-sdk` dependency on `jcode-process` (L01-20, K07), which L06-14 consumes.
- **Phase 03:** `on_daemon_exec` (K08), the K17 rule 6 for `Server` records, the `mcp_idle_timeout` key (K30), `ReapReason::{PoolIdle, DaemonExec}` (K10) and `register` for an already-running identity (K11).
- **Phase 05:**
  - `session_ended` calls `McpManager::close` and then `sweep_stale_session_files`;
  - resume calls `SharedMcpPool::rename_session`;
  - startup calls `sweep_stale_session_files` after `reconcile_startup`;
  - the D6 exit path terminates `Server` scopes `mcp-pool`, `mcp-unbound`, `claude-code-unbound`, `chatgpt-web`, `hooks`, `mobile-runner`, `voice` and `debug-testers`.
- **Phase 07:** reuse `browser_process.rs` for crashpad attribution (K25); provide `chromium_executable(ChromiumChoice::ChromeOnly)` for `find_chrome` (K26).
- **Phase 10:** show the role labels in section 9.
- **Phase 03 and phase 12:** the K24 legacy sources (bridge session daemons and chatgpt-web profile holders), discovered by phase 03's legacy pass and proved by phase 12 on upgraded installs.
- **Phase 13:** measure crashpad attribution error rates, the hardening-flag effect, and the `mcp_idle_timeout` default; on FreeBSD the F-9 row (shm sysctl, no crashpad, `--no-sandbox` result of L06-20) and the F-1 and F-3 rows for MCP, Chrome and bridge children.
- **Phase 01 (FreeBSD):** `snapshot::environ`, `snapshot::fds` and the `kf_sa_local` of `AF_UNIX` sockets on FreeBSD (`freebsd_abi.rs`) for L06-18 and L06-19.
