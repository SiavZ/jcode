# 03: Spawn inventory, browser, MCP and LSP lifecycles

Track 3 of the "leftovers" audit. This is an evidence report only; it holds no fix plan and changes no code.

## 1. Scope and baseline

- Repo: `/Users/siavash/Projects/jcode`, HEAD `314c250d6759342795fa56bbe8b95acb54931278` ("Merge pull request #19 from SiavZ/merge/harmonization-into-fork", 2026-12-01).
- The main checkout has someone else's uncommitted changes (policy files, and `crates/jcode-base/src/extension_runtime/*`, where `native.rs` and `native_tests.rs` are staged new files). None of the spawn files cited below is dirty: `git status` is clean for `tool/bash.rs`, `background.rs`, `platform.rs` and `mcp/`. VERIFIED.
- Searched: `crates/` and `src/`, excluding `vendor/` and `target/`. The pattern `Command::new|process::Command|posix_spawn|CreateProcess|.exec()|CommandExt` gives 663 lines in 21 crates. `.spawn()` calls and command-building helpers were also followed. There are no `posix_spawn` or `CreateProcess` calls; Windows uses `creation_flags` and `taskkill`. VERIFIED.
- Method: four parallel sub-agents covered app-core, base plus `src/` plus the other crates, the browser, and MCP/LSP/hooks/extensions. The parent re-read every load-bearing path (marked **[P]**) and took a read-only `ps` snapshot of this Mac at about 13:10 on 2026-12-01. No process was started or signalled.
- Markers:
  - **VERIFIED** means the code was read.
  - **VERIFIED [P]** means the parent re-read it.
  - **OBSERVED** means it was seen live in `ps`.
  - **INFERRED** means it was reasoned, not read or seen.

## 2. Spawn inventory

Column key:
- **Cleanup:**
  - `KOD` = tokio `kill_on_drop`, which SIGKILLs the direct child PID only.
  - `PG` = `process_group(0)`.
  - `setsid` = new session via `pre_exec`.
  - `killpg` = `kill(-pgid)`.
  - `PDS` = Linux `PR_SET_PDEATHSIG`.
- **PID rec.:** where the PID is recorded. `mem` = in memory only, `file` = on disk, `-` = nowhere.
- **Risk:** whether a session-scoped process can outlive its session. `BY DESIGN` = meant to outlive.

### 2.1 Bash tool and background tasks (`jcode-app-core/src/tool/bash.rs`, `jcode-base/src/background.rs`)

| path:line | runs | owner | lifetime | cleanup | cfg | PID rec. | risk |
|---|---|---|---|---|---|---|---|
| `tool/bash.rs:1157-1160` via `build_detached_shell_wrapper` `:749-760` **[P]** | `bash -lc 'eval "$JCODE_RELOAD_DETACH_COMMAND"; …'`, stdout and stderr to the task output file | tool call. This is the **default path for every agent turn** (`supports_reload_persistence`, `:1124-1130`) | until the shell exits; on timeout or reload it becomes a detached task | `platform::spawn_detached` (setsid). Plain `std::process::Child`: no KOD, no guard. On normal exit (`:1166-1179`) it only deletes the output and status files and never signals the group. | unix | mem (`ToolHandoff.pids`) while running; file (`register_detached_task`, `background.rs:467-505`) only after a timeout or reload | **YES (top)** |
| `tool/bash.rs:961-1120`, KOD at `:981`, setsid at `:652-664` **[P]** | `bash -c` (plain foreground fallback for non-agent-turn contexts) | tool call | the call | KOD (bash PID only). A timeout promotes it via `adopt_handoff` (`:1068-1079`) instead of killing it. | unix (cmd.exe on Windows) | mem | YES |
| `tool/bash.rs:1292-1416` (`run_in_background`) | `bash -c` with setsid and KOD | in-process background task | until the shell exits; no default timeout (`:92`) | `ProcessGroupKillGuard` (`:674-696`) SIGKILLs the group on abort, timeout (`:1364`) or cancel. It is disarmed on normal exit (`:1407,1416`). | unix | mem; the status file has `pid: None` (`background.rs:566`) | partial |
| `background.rs:1597-1615` `terminate_detached_groups` **[P]** | no spawn; SIGTERM, then SIGKILL after a 400 ms grace, to each `-pgid` | kill path for `bg cancel` | - | - | unix; Windows does `taskkill /T` | reads `pid` from the status file | - |
| `background.rs:1660-1720` `abort_live_tasks_for_reload` **[P]** | no spawn; aborts in-process task futures before the exec | server reload | - | drop runs KOD or the guard | all | - | detached tasks are skipped by design |

### 2.2 Server, reload, session launch (`jcode-app-core/src`)

| path:line | runs | owner | lifetime | cleanup | cfg | PID rec. | risk |
|---|---|---|---|---|---|---|---|
| `server/socket.rs:345-381` | `jcode serve` daemon, setsid | global daemon | permanent | none | unix | server registry | BY DESIGN |
| `server/reload.rs:272` → `platform.rs:499` `replace_process` | exec of the new server | daemon | same PID | exec runs no destructors | unix exec; Windows spawns and exits | - | no, but inherited children carry over (§4) |
| `server/runtime_upgrade.rs:101-110, 286, 353` | version probe (10 s); exec of the bundled runtime | one-shot / daemon | short / exec | KOD / exec | all | - | no |
| `server/client_actions.rs:201-228` + `server/input_shell_output.rs:3-13` **[P]** | user `!cmd` → `bash -c`, `.output().await` | session, per input | **unbounded** | none: no timeout, no KOD, no group of its own, so it stays in the server's pgid | all | - | **YES** |
| `server/debug_testers.rs:113,177` | jcode TUI tester on a PTY | debug server | until the `stop` command | `kill -TERM <pid>` (`:302`) | all | file (testers JSON) | debug-only |
| `session_launch.rs:400,447` | focus hook; `sh -c wmctrl/xdotool` | one-shot | short | `spawn_detached`, dropped | unix | - | no |
| `session_launch.rs:488,539,671,799` (TerminalCommand) and `:701,716,731,829,843,857` (Windows) → `jcode-base/src/terminal_launch.rs:59-72,133` | new terminal running `jcode --resume <id>` / `self-dev` | user client | outlives the spawner | `spawn_detached` | all | - | BY DESIGN |
| `session_launch.rs:578,679,687,807,815` | `where` | one-shot | wait | - | Windows | - | no |
| `ambient/runner_cycle.rs:70-82` | `kitty -e jcode ambient run-visible` | global ambient | window | dropped, not reaped | all | - | low |
| `ssh_remote.rs:129,144,161,244` | `ssh -O check/exit`, probe, control-master terminal | one-shot | wait | - | all | - | low |
| `network_retry.rs:574,593` | `command -v`, network monitor | retry loop | until the first line | KOD + `kill()` (`:608`) | linux, macos | - | no |
| `notifications.rs:506,657,804,818,849`; `session_window.rs:63,90`; `session_rebuild.rs:63,84`; `update.rs:135,691,709-764,1184` | open, osascript, notify-send, niri, cargo, git, patchelf | one-shot | wait / reaped | - | mixed | - | no |

### 2.3 Other app-core tools

| path:line | runs | owner | lifetime | cleanup | cfg | PID rec. | risk |
|---|---|---|---|---|---|---|---|
| `tool/browser.rs:1150-1152` **[P]** | bridge CLI `<bin> <action> <json>` | tool call | one action | KOD (CLI only) | all | - | no (see §3) |
| `tool/lsp.rs:333-356`, spawned at `:999`, shutdown `:479-492` | plugin LSP server | tool call | one request | KOD + LSP shutdown/exit, then `kill()`; **no PG** | all | - | low (grandchildren leak) |
| `tool/remote_exec.rs:135-142` | `sh -c <worker>` persistent worker | global static | until the channel closes | KOD (does not run on exec) | all | - | low; INFERRED leak across reload |
| `tool/desktop_selfdev.rs:450-470` | selfdev program | tool call | timeout | PG + KOD + Drop `killpg` | unix group | mem | no |
| `tool/selfdev/build_queue.rs:93-105` | cargo build | background task | build | KOD only, no PG | all | - | low (rustc grandchildren) |
| `tool/bridge_reload.rs:200-206, 250` | API bridge daemon (PG); `--help` preflight | daemon / one-shot | across reloads / 10 s | reaper thread; `stop_process` on restart (`:165-176`) / KOD | unix | socket lookup | BY DESIGN |
| `tool/selfdev/ui_diff.rs:126,220` | `python3` | tool call | `.output()` | none | all | - | low |
| `tool/computer/osa.rs:97`; `sys.rs:13,22,132,138,156`; `setup.rs:21,43,82,91`; `screen.rs:218,271` | osascript, pbcopy, screencapture, swift, open | one-shot | timed / wait | `kill()` at the deadline | macOS | - | no |
| `tool/selfdev/{logs,status,setup}.rs`, `ambient/schedule.rs:123`, `agent/utils.rs:30`, `overnight.rs:707`, `update_dev_guard.rs:88` | git, which | one-shot | wait | KOD / wait | all | - | no |

### 2.4 jcode-base (outside browser, MCP and hooks)

| path:line | runs | owner | lifetime | cleanup | cfg | PID rec. | risk |
|---|---|---|---|---|---|---|---|
| `platform.rs:409-421` `spawn_detached` **[P via callers]** | caller's command, setsid / `DETACHED_PROCESS` | helper | outlives the parent | none; the caller must reap or killpg | all | - | helper |
| `platform.rs:446`, `:466` | `spawn_detached_without_console_window`, `reap_detached` (wait thread) | helper | - | - | all | - | helper |
| `terminal_launch.rs:133` `spawn_via_hook` | user spawn hook | per request | unbounded | reaper thread after 2 s; no kill, no setsid | all | - | low-medium |
| `power_inhibit.rs:202` (built at `:470,488`) | `caffeinate -i -s -t 150` / `systemd-inhibit sleep 150` | daemon, activity | 150 s TTL | `kill+wait` (`:240`), Drop (`:262`), TTL self-expiry | macos, linux | mem | low (OBSERVED in the server pgid) |
| `mobile_runner_process.rs:66` (cmd at `mobile_runner.rs:464`) | `<exe> run --ndjson` | cloud daemon, per command | `TURN_TIMEOUT` | KOD + `kill()`; **no PG** | all | - | medium (setsid'd bash tasks of `jcode run` survive) |
| `provider/chatgpt_web_instance.rs:490-499` | private Chrome/Brave (see §3.4) | process singleton | 10-minute idle reaper | KOD + `Browser.close` | all | - | low-medium |
| `auth/claude.rs:952,1040`; `prompt.rs:840,859,873,982`; `github.rs:40`; `auth/copilot.rs:575`; `auth/google/setup.rs:104,118`; `gateway/config.rs:44,74`; `companion_client.rs:282` | security, git, lspci, gh, gcloud, tailscale, `open::that_detached` | one-shot | wait / timeout | kill on timeout | mixed | - | no |
| `background.rs`, `inherited_children.rs` | no spawn (registry and reaper) | - | - | - | - | - | - |

### 2.5 MCP, hooks, plugins, codemode, providers

| path:line | runs | owner | lifetime | cleanup | cfg | PID rec. | risk |
|---|---|---|---|---|---|---|---|
| `jcode-base/src/mcp/client.rs:366-387` **[P]** | stdio MCP server (`JCODE_MCP_CHILD=1`) | shared pool by default (one per server per daemon, `pool.rs:105`); per-session for `shared:false` and channel servers (`manager.rs:60`, `pool.rs:55-66`) | pool: daemon lifetime; owned: the `McpManager` | KOD + PG + Drop/shutdown `kill(-pgid, SIGKILL)` (`:746,807,815-823`) | group kill unix only | - | see §4 |
| `jcode-base/src/hooks/process.rs:56-64` | gate, transform and plugin hooks | per event | deadline | PG + KOD + `Group` guard SIGKILLs the group on drop, including on normal return (`:22-31,84-89`) | unix | - | low |
| `jcode-base/src/hooks.rs:376-392` `dispatch_observer` **[P]** | observer hook command | per event | **unbounded** | `spawn_detached_without_console_window` (setsid) + `reap_detached`; no timeout | all | - | BY DESIGN, but leaks if a hook backgrounds work |
| `jcode-base/src/plugin.rs:576-592` | git | one-shot | `.output()` | wait | all | - | no |
| `jcode-base/src/extension_runtime/*` (incl. uncommitted `native.rs`) | **no spawn** | - | - | - | - | - | - |
| `jcode-codemode` | **no spawn**; in-process QuickJS on one thread (`engine.rs:121`) | - | - | - | - | - | - |
| `jcode-provider-claude-code-runtime/src/process.rs:278-314` **[P]** | long-lived `claude` stream-json CLI | per session (`lib.rs:194`) | session | KOD; `shutdown()` closes stdin, waits 500 ms, SIGTERMs **the PID only** (`:251-254`), waits 2 s, then `start_kill`. **No PG.** | unix SIGTERM | - | **medium-high** |
| `jcode-provider-claude-code-runtime/src/lib.rs:90-101, 837-849` | `claude` probe / one-shot | per call | timeout | KOD | all | - | low |

### 2.6 TUI, voice, companion, desktop, terminal launch, SDK, CLI, build

| path:line | runs | owner | lifetime | cleanup | cfg | PID rec. | risk |
|---|---|---|---|---|---|---|---|
| `jcode-tui/src/tui/app/input/shell_commands.rs:49-62` **[P]** | TUI `!cmd` → `bash -c`, `.output()` on a thread | client | **unbounded** | none | all | - | **YES (client side)** |
| `jcode-tui/.../app/dictation.rs:92,497-512` | `sh -lc` dictation, setsid | client | key-stop or timeout | SIGINT to the group, then `start_kill` | unix | mem | low-medium |
| `jcode-tui/.../app/commands_desktop.rs:75-107` | Jcode Desktop, PG | client | outlives | reaper thread | all | - | BY DESIGN |
| `jcode-tui/.../app/commands_cloud.rs:319-400` | `jcode cloud move/return` | client | command | none, no PG | all | - | low-medium |
| `jcode-tui/.../app/cloud_environment.rs:157-226`; `cloud_git.rs:224-291` | `jcode cloud env fulfill`; ssh/git | client | bounded | PG + KOD + Drop killpg; cloud_git adds PDS on Linux | all / PDS linux | mem | no (exemplars) |
| `jcode-tui/.../auth_remote/command.rs:65-127`; `session_picker/loading/mobile_inventory.rs:119-131`; `justrust_status.rs:268` | ssh login, jcode one-shot, `justrust --watch` | client | bounded / long-lived | KOD | all | - | low |
| `jcode-tui` misc: `herdr.rs:341`, `terminal_events.rs:307`, clipboard (`clipboard_helper.rs:20-36`, `helpers.rs:650,1282`, `productivity.rs:117,138`), sounds (`jarvis_listen.rs:23`, `history_control.rs:169`), `video_export.rs:315-357`, `$EDITOR` (`commands.rs:3012,3489`), git and curl one-shots | | client | short | kill / wait | mixed | - | no |
| `jcode-voice/src/command_capture.rs:54-65,209-242` | recorder | capture | capture | PG + `KillOnDrop` (TERM, 300 ms, KILL on the group) | unix group | mem | low |
| `jcode-voice/src/dictation.rs:34-48` | `sh -lc <cfg>` (tokio) | daemon or TUI | `timeout_secs` | **no KOD, no kill on timeout, no PG** | all | - | medium (INFERRED) |
| `jcode-voice/src/speech.rs:139,321`, `speech/http.rs:384` | espeak-ng, pw-play, probes | utterance | short | `stop_child`, Drop | all | - | low |
| `jcode-companion/src/jarvis_launch.rs:55,59,79`; `lid_override.rs:352,372`; `voice.rs:601` | `systemd-run --scope` terminal; `sudo pmset`; notify-send | companion | outlives / one-shot | `spawn_detached`; Drop disengage | linux / macos | lid journal file | BY DESIGN |
| `jcode-desktop-open/src/lib.rs:78-101,242` and `:122-497` | xdg-open, gio, open, explorer (own private `spawn_detached`, setsid) | one-shot | 500 ms grace | none | all | - | no |
| `jcode-terminal-launch/src/lib.rs:429-460,570`, `lib_spawn_command.rs` | builders; the spawn closure is injected by the caller | - | - | - | - | - | - |
| `jcode-sdk/src/launch.rs:223,268,474-491` **[P 474]** | `jcode api-bridge`; private `spawn_detached` for `jcode serve` **without setsid on unix** | SDK instance / global | Drop / persistent | Drop → `stop_instance_daemon` (killpg) + `terminate_child` | all | daemon PID via registry | low; INFERRED Ctrl-C/SIGHUP exposure |
| `jcode-sdk/src/ssh.rs:234,640-646`; `auth.rs:477-527,646` | ssh; auth flow | connection | connection | PG + killpg + Drop | all | mem | low |
| `src/cli/companion_autostart.rs:54-76` | `jcode companion`, PG | client | persistent | none; dropped without `wait()` | all | - | BY DESIGN |
| `src/cli/commands/menubar.rs:191-209` | `jcode menubar`, setsid | client | persistent | none | macOS | pid file | BY DESIGN |
| `src/cli/cloud_session_ops.rs:392-428` | `/bin/sh -c SUPERVISOR` running `jcode run`, setsid | cloud | detached turn | none | unix | pid JSON + exit file | BY DESIGN |
| `src/cli/cloud_mux.rs:127-145` | ssh ControlMaster, PG | cloud | persistent | killpg on timeout | unix | - | BY DESIGN |
| `src/cli/ssh_transport.rs:230,357-395` | ssh as `OwnedChild` | connection | connection | PG + PDS (linux) + KOD + Drop killpg | all | mem | no (exemplar) |
| `src/cli/cloud_env.rs:162-251`; `cloud_move.rs:1517-1532`; `cloud_move/transport.rs:413-587`; `cloud_diagnostics.rs:242` | fulfil transport, ssh, git, tar | one-shot | bounded | PG+killpg / kill+wait | all | - | low |
| `src/cli/debug.rs:256-265`; `dispatch.rs:1469-1498` | `jcode serve` (debug; non-unix) | CLI | server | spawn and drop, no setsid | all | - | low-medium |
| `src/cli/{hot_exec,tui_launch:758,791,startup:442,hibernate_wait:43,ssh:225,cloud_move:2213,2318}.rs` | `replace_process` exec | client | exec | - | - | - | no |
| `src/cli/commands.rs:2545-2613` **[P]** | kill path: SIGTERM, then signal 0, then SIGKILL to the **server's pgid** | CLI `kill`/`restart` | - | - | unix | server info | - |
| `jcode-setup-hints/src/windows_setup.rs:290,322,348` | hotkey listener; `server keepalive` held by a stdin pipe | setup | persistent | pipe close | Windows | - | BY DESIGN |
| `jcode-setup-hints` (`cli_launch_hints.rs:359-403`, `macos_hotkeys.rs:273`, `linux_niri.rs`, `keymap/terminal.rs`, `lib.rs:1098` plain `cmd.spawn()` as the terminal closure); `jcode-build-support/src/lib.rs:585-655` (temp `serve`, kill + `JCODE_SERVER_OWNER_PID` + 300 s idle); `linux_prerelease.rs:46`; git in `source_state.rs`, `paths.rs`, `jcode-build-meta/build.rs:292`; `jcode-tui-markdown/.../markdown_latex_image.rs:801-827`; `jcode-tui-mermaid/.../mermaid_runtime.rs:163`; `jcode-terminal-image/src/display.rs:15,466` | | one-shot / build | short | wait / kill | mixed | - | no |

### 2.7 Test-only spawns (not production)

- jcode-app-core:
  - `restart_snapshot_tests.rs:107,147`, `stdin_detect_tests.rs:20-166`, `notifications_tests.rs:74`
  - `ambient/delivery_tests.rs:211`, `ambient/queue_transaction_tests.rs:96`
  - `server/runtime_commands.rs:962`, `server/headless_recovery_tests.rs:590`, `server/debug_tests.rs:61`, `server/runtime_upgrade_tests.rs:175-214`, `server/reload_state.rs:785`
  - `session_launch.rs:167`, `tool/plugin_mcp_refresh.rs:284`, `tool/patch.rs:639`, `tool/browser_user_browser_tests.rs:230`, `tool/selfdev/tests.rs:182`, `tool/tests/mcp_collision.rs:175,186`
- jcode-base:
  - `platform_tests.rs`, `background/tests.rs:1139,1239,1285`, `browser_tests.rs`, `browser_session_tests.rs`, `import_tests.rs`
  - `mobile_runner_process_tests.rs`, `power_inhibit.rs:557,590`, `session_tests/cases.rs:2403`, `terminal_launch.rs:166-221`
  - `tests/mcp_stdio_collision_integration.rs`, `tests/prompt_guidance_integration.rs`
- jcode-sdk: `launch.rs:735-1019`, `ssh.rs:722,861`, `ssh_integration_tests.rs`, `shared_ssh_tests.rs`
- jcode-voice: `speech.rs:379,426`, `speech/http.rs:196,330`, `command_capture.rs:263,466,512`
- jcode-companion: `jarvis_launch.rs:106-132`
- jcode-terminal-launch: `lib.rs:735+,1355,1569`, `windows_portable_tests.rs`
- jcode-tui: `cloud_git.rs:512-566`, `dialog_plugin_tests.rs:216,352`, `terminal_events_pty_tests.rs`, the support_failover and scroll_copy tests, `interactive_editor_tests.rs`
- src/cli: `cloud_managed_tests.rs`, `menubar_tests.rs`, `ssh_transport.rs:684-1018`, `cloud_env.rs:696-760`
- other crates: `jcode-core/src/stdin_detect_tests.rs`, `jcode-telemetry-core/tests/session_creation_latency.rs`, `jcode-provider-claude-code-runtime/src/settings.rs:684`, the jcode-provider-openai-runtime tests

## 3. Browser

### 3.1 How the `browser` tool finds or launches a browser (VERIFIED)

- **It never launches its own Chrome.** It drives the user's own running browser through the third-party "Firefox Agent Bridge" (`1jehuang/firefox-agent-bridge`):
  - The bridge is a downloaded CLI at `jcode_dir()/browser/browser` (`jcode-base/src/browser.rs:5-10,73`).
  - That CLI talks to a native-messaging host and a browser extension.
  - Supported browsers are Firefox, Chrome, Chromium, Edge, Brave, Opera and Safari (`browser.rs:169`).
- If no browser is running, `browser.rs:1940-1995` starts the user's browser detached: `platform::spawn_detached` on Linux, `open -a/-b` on macOS, `cmd /C start` on Windows. It passes the default profile, no ports and no headless flag.
- Safari uses the extension plus a relay host on TCP 127.0.0.1:8767 (`browser.rs:27,1431-1447`).
- A grep of `crates/`, `src/` and `docs/` finds no `--headless`, `--remote-debugging-port`, `9222` or `DevToolsActivePort` in the tool path. The only `--remote-debugging-*` use is `chatgpt_web_instance.rs` (§3.4).

### 3.2 How it connects (VERIFIED)

1. `tool/browser.rs:1141-1185` `run_bridge_cli` runs `<bin> <action> <params_json>` with `kill_on_drop` (`:1152` [P]).
2. The CLI connects to the native host on `ws://127.0.0.1:<port>`. jcode scans 8766-8775 (`browser.rs:361,393`) and sets `FAB_BROWSER` and `FAB_WS_URL` (`:231,237`).
3. The host talks to the extension over native messaging. The extension acts in the page.

- The protocol is the bridge's own action set (`open`, `eval`, `click`, `snapshot`, …). **It is not CDP.**
- On Linux the CLI routes through a per-session bridge daemon (`BROWSER_SESSION=<name>`, `tool/browser.rs:1167`). macOS removes that variable (`:1161`).
- The `bash` tool rewrites bridge CLI invocations to the full path and injects `BROWSER_SESSION` (`tool/bash.rs:894-907`).

### 3.3 Ownership and stop

| process | owner | stop | PID recorded | evidence |
|---|---|---|---|---|
| user's browser | the user, shared | never stopped by jcode | no | VERIFIED |
| bridge CLI per action | tool call | `kill_on_drop` | no | VERIFIED [P] |
| bridge session daemon `session start <name>` (`browser_session.rs:229-254`) | jcode session (Linux path) | only `reset_browser_session_for` (`:145-163`), a SIGTERM used when the bound tab is stale (#1743). **No stop on session close, server reload or jcode exit. No startup sweep of stale `browser-session-*.pid`.** | file: `browser-session-<name>.pid` + `.sock` in `$XDG_RUNTIME_DIR` or `/tmp` (`:12-22`) | VERIFIED [P] for the spawn (plain `std::process::Command`, no KOD, no setsid, no PG; the `pre_exec` at `:203` only sets CLOEXEC on fd 9). INFERRED that the daemon persists after the session ends, since its exit behaviour lives in the external binary. |

### 3.4 ChatGPT-web private browser (`jcode-base/src/provider/chatgpt_web_instance.rs`, 1403 lines)

- **Binary:** Chrome or Chromium via `find_chrome()` (`:68-80`). Overridable by `JCODE_CHATGPT_WEB_CHROME` or config.
- **Profile:** `~/.jcode/chatgpt-web/profile`, mode 0700.
- **Flags:** `--user-data-dir`, `--remote-debugging-pipe`, `--headless=new` (`:204-227`).
- **CDP channel:** fds 3/4 set up with `dup2` in `pre_exec` (`:493-499`). No TCP port; a test asserts this (`chatgpt_web_instance_profile_tests.rs:11-15`). VERIFIED.
- **Ownership:** a process-wide `INSTANCE` static (`:665`) guarded by a `profile.lock` flock, with a file handoff to other jcode processes (`:372-415`).
- **Stop:**
  - a 10-minute idle reaper (`:667-700`);
  - `shutdown()`: `Browser.close`, 5 s, then kill (`:546-558`), called only from `src/cli/commands.rs:2098,2122`;
  - `kill_on_drop` (`:490`).
  - No PID file and no startup reap. VERIFIED.
- **OBSERVED:** Brave `--user-data-dir=/Users/siavash/.jcode/chatgpt-web/profile --remote-debugging-pipe` (pid 12643) runs inside the server's pgid 48734. Its `chrome_crashpad_handler` (12654) has ppid 1 and its own pgid 12652, so it already escaped the group. A second Brave crashpad handler (54909, pgid 54908), ppid 1 and 16 h old, is still alive with no Brave parent. Chromium's crashpad handler daemonizes, so **killing a Chrome's process group does not reach crashpad**. INFERRED that 54909 came from an earlier chatgpt-web instance, because Brave is the browser in use.

### 3.5 Can REA attach to a jcode CDP endpoint?

- **Not today.** No code path surfaces a CDP `host:port` or `ws://` URL to the agent. The ports 8766-8775 speak the bridge protocol. The one jcode-launched Chromium uses a pipe. VERIFIED.
- `docs/BROWSER_PROVIDER_PROTOCOL.md:13,112-113` lists "Chrome remote debugging / CDP adapters" and `chrome.attach_debug_target` / `cdp.send` as provider extensions. A grep of `crates/` and `src/` finds no implementation, so it is a draft. VERIFIED.
- Smallest insertion points (INFERRED, not a plan):
  - a third provider next to `FIREFOX_PROVIDER` and `SAFARI_PROVIDER` (`tool/browser.rs:14-19`) that launches Chromium with a per-session `--user-data-dir` and `--remote-debugging-port=0`, reads `DevToolsActivePort`, and returns the `ws://` URL from `status`; or
  - a dedicated action returning `{ws_url, pid}`.
- Chrome 136+ ignores the remote-debugging switches on the default profile, so a non-default `--user-data-dir` is required anyway (https://developer.chrome.com/blog/remote-debugging-port).
- **Why agents hand-rolled Chrome:**
  - The tool description (`tool/browser.rs:26-30`) mentions status, setup, eval, click and type, and says nothing about headless use, CDP or bundle analysis.
  - No prompt or skill in the repo tells agents to prefer `browser` over a bash-launched Chrome. VERIFIED by grep, but INFERRED that the grep covered every prompt file.
  - The tool cannot give REA what it needs, which is a CDP endpoint.

### 3.6 External references (online)

- Puppeteer `@puppeteer/browsers` `launch.ts` (https://raw.githubusercontent.com/puppeteer/puppeteer/main/packages/browsers/src/launch.ts):
  - on non-Windows it launches `detached: true`, so Chrome leads its own process group;
  - it handles SIGINT, SIGTERM and SIGHUP plus an `exit` hook;
  - `kill()` does `process.kill(-pgid, 'SIGKILL')`, falling back to `child.kill`.
  - VERIFIED from source by the sub-agent.
- Puppeteer `ChromeLauncher.ts` (https://raw.githubusercontent.com/puppeteer/puppeteer/main/packages/puppeteer-core/src/node/ChromeLauncher.ts): it uses `--remote-debugging-pipe`, or else `--remote-debugging-port=${port||0}`. VERIFIED by the sub-agent.
- `--remote-debugging-port=0` writes `DevToolsActivePort` (line 1 the port, line 2 the browser ws path) into the user-data-dir. See https://chromium.googlesource.com/chromium/src/+/e57486c901b4616d7c883b10249e2a625475fcd7/chrome/test/chromedriver/chrome_launcher.cc and https://bugzilla.mozilla.org/show_bug.cgi?id=1706581. INFERRED, because no official format spec was found.
- That Chrome exits on EOF of `--remote-debugging-pipe` is not proven by any primary source found. Open question.

## 4. MCP servers

- **Spawn:** `jcode-base/src/mcp/client.rs:366-387` [P]. The env is cleared, `JCODE_MCP_CHILD=1` is set, stdio is piped, and the child gets `kill_on_drop` and `process_group(0)`.
- **Kill:** Drop and `shutdown()` call `kill_process_group` (`:815-823`, `kill(-pid, SIGKILL)`) and then `child.kill()`. VERIFIED [P].
- **Scope:**
  - `shared: true` (default): one process per server per daemon, in a pool shared by all sessions (`pool.rs:105`).
  - `shared: false` and `claude/channel` servers: one per session in `McpManager.owned_clients` (`manager.rs:60`, `pool.rs:55-66`).
  - This machine's `~/.jcode/mcp.json` has `rea`, `codebase-memory-mcp` and `phone` as shared (through `mcp-lazy`) and `amq` as not shared. VERIFIED (read the config keys only).

| event | effect | evidence |
|---|---|---|
| session close, pooled | `release_handles` only decrements a refcount (`pool.rs:283-300`) [P]; no kill at refcount 0, no idle timeout | VERIFIED [P] |
| session close, owned | the Drop of `McpClient` runs the group kill when the `McpManager` drops; no non-test caller of `disconnect_all` in app-core | INFERRED that the manager drops on close |
| MCP reload or config change; dead-handle reconnect | `manager.rs:826`, `manager/plugin_reload.rs:53`, `pool.rs:236-246,352,389,505-510`: `shutdown` or Drop, then group kill | VERIFIED |
| server exec reload | no destructors run. `inherited_children::start()` (`inherited_children.rs:84-131`, called at `server.rs:1986` and `src/main.rs:145`) SIGKILLs inherited children marked `JCODE_MCP_CHILD`, but **on macOS `has_mcp_marker` returns `false`** (`:62-67` [P], "shortcut" comment), so it only reaps there. Servers exit if they notice stdin EOF; their grandchildren are not touched. | VERIFIED [P] |
| graceful daemon exit | `server/lifecycle.rs:15-25` drains session saves only; no pool teardown found | INFERRED (exit path not traced) |
| jcode SIGKILL or crash | no PDEATHSIG, no PID file, no startup reaper keyed on recorded PIDs; `JCODE_MCP_CHILD` is never scanned system-wide | VERIFIED (absence by grep) |
| grandchildren | the group kill reaches a Chrome an MCP server launched without setsid; anything that calls setsid or double-forks (for example `chrome_crashpad_handler`) escapes, and nothing records it | VERIFIED code + OBSERVED crashpad behaviour |

- **OBSERVED, server pgid 48734.** In that one group are 16 `claude --output-format stream-json` CLIs (Claude Code provider children, no group of their own). Each has its own `mcp-lazy … rea-agents`, phone, codebase-memory and `amq-mcp` children, which sit in the server's pgid, not in their own groups.
- So REA instances started by Claude Code inside jcode are claude-CLI grandchildren. jcode signals only the `claude` PID (`process.rs:251-254` [P]). jcode-spawned MCP servers lead their own pgids (for example 60751 for rea).
- Remote (HTTP) MCP spawns nothing (`mcp/remote.rs`). VERIFIED.

## 5. LSP

- `jcode-app-core/src/tool/lsp.rs` (1027 lines) is the only LSP code. There is no persistent manager.
- Each tool call spawns the plugin's server (`:333-356`, call at `:999`), sends one request, then `shutdown`/`exit`, waits 1 s and kills (`:479-492`, `:1025`).
- It uses `kill_on_drop` and no process group, so grandchildren of a language server survive a kill.
- Exposure is small because the scope is a single call. VERIFIED by the sub-agent.

## 6. Other subsystems, in brief

| subsystem | spawns | lifecycle | evidence |
|---|---|---|---|
| hooks (gate, transform, plugin) | `hooks/process.rs:56-64` | group-killed on return and on timeout; best bounded pattern in base | VERIFIED |
| observer hooks | `hooks.rs:376-392` [P] | setsid, unbounded, never killed, PID not kept | VERIFIED [P] |
| plugins / extension runtime | git only (`plugin.rs:576-592`); `extension_runtime/*` spawns nothing (including uncommitted `native.rs`) | - | VERIFIED |
| codemode | in-process QuickJS (`jcode-codemode/Cargo.toml:25`, `engine.rs:121`) | its tool calls inherit those tools' risks (for example bash) | VERIFIED |
| voice | recorder group-killed; `dictation.rs:34-48` leaves `sh -lc` running on timeout | - | VERIFIED code; INFERRED effect |
| terminal launch / session launch / desktop open | detached by design (new user windows) | not recorded | VERIFIED |
| companion | autostart (PG, never reaped), jarvis `systemd-run --scope`, lid override with Drop | by design | VERIFIED |
| cloud / ssh | `ssh_transport.rs`, `cloud_git.rs`, `cloud_env.rs` use PG + killpg (+PDS on Linux); `cloud_session_ops` supervisor and `cloud_mux` ControlMaster persist by design | - | VERIFIED |
| Claude Code provider | per-session `claude` CLI, PID-only SIGTERM | §2.5 | VERIFIED [P] |
| server `kill`/`restart` CLI | signals the whole server pgid (`src/cli/commands.rs:2552-2613` [P]), which reaches every child without its own group (claude CLIs and their MCP children, chatgpt-web Chrome, `!cmd` shells), but not MCP servers, bash tasks or setsid'd children | - | VERIFIED code; INFERRED reach |

## 7. Sites at risk of outliving their owner, ranked

1. **`tool/bash.rs:1157-1179`, the default agent-turn bash path.** The wrapper is setsid'd and its pgid equals its PID. When it exits normally, nothing signals the group. A `chrome --headless … &`, `nohup vite &` or `pnpm dev &` keeps running with ppid 1, unrecorded (the PID is only in memory and is dropped on exit). **This is the incident mechanism.** VERIFIED [P]; the outcome for Chrome specifically is INFERRED.
2. **Timeout- and reload-promoted detached tasks (`register_detached_task`, `background.rs:467-505` [P]).** They keep `session_id` and `pid` on disk, but **no session-close or disconnect path cancels them**:
   - `remove_session_entry` (`server.rs:191-203` [P]) and `client_disconnect_cleanup.rs` (`:420`) kill nothing;
   - the only killers are `bg cancel`, the TUI tasks dialog, the build queue and elapsed review;
   - `persisted_detached_running_tasks_for_session` (`:1767`) is a lookup, not a sweep.
   OBSERVED: orphaned wrappers with ppid 1, still running:
   - 14317 and 72108 (since Nov 23, each holding an `ssh savage-pi …`);
   - 52315, 85637 and 8554 (since Nov 30, holding `pnpm run dev` / vite-plus dev servers).
3. **No session-close cleanup at all.** Nothing ties any child (bash tasks, the browser session daemon, pooled MCP servers) to session teardown. VERIFIED [P] (absence in `server.rs:191-203` and `client_disconnect_cleanup.rs`).
4. **Claude Code provider CLI (`jcode-provider-claude-code-runtime/src/process.rs:251-254,278-287`).** It signals the PID only and has no process group, so its MCP servers (REA, which may launch Chrome) and Bash children are not group-killed by jcode, and nothing covers a jcode crash. OBSERVED 16 such CLIs with their MCP children.
5. **MCP after a crash, and after an exec reload on macOS.** There is no PDEATHSIG, PID file or reaper, and the macOS marker scan is stubbed (`inherited_children.rs:62-67`). Pooled servers are never stopped at refcount 0. Grandchildren that daemonize escape the group kill.
6. **`run_in_background` bash (`bash.rs:1292-1416`).** The group is killed only on abort, timeout or cancel, never after a normal shell exit. There is no default timeout. A grandchild holding the pipes keeps the task "running".
7. **An abort before registration (`bash.rs:1160` plus `HandoffProcess` Drop, `background.rs:51-58` [P]).** Dropping the guard only removes the PID from a set. If the tool future is aborted (for example at `agent/turn_streaming_mpsc.rs:1977`) before a timeout or reload registers it, the shell is orphaned and unrecorded. INFERRED that interrupt reaches this window.
8. **`!cmd` input shells**, server (`client_actions.rs:201-228`) and TUI (`shell_commands.rs:49-62`): no timeout, no kill, no group.
9. **Observer hooks (`hooks.rs:376-392`):** setsid, unbounded.
10. **The browser bridge session daemon (`browser_session.rs:229-254`):** no stop on session close and no stale-pidfile sweep (Linux path).
11. **chatgpt-web Chrome (`chatgpt_web_instance.rs:490`):** no PID file or startup reap after a crash; its crashpad handler always escapes (OBSERVED).
12. **Lower:**
    - `jcode-voice/src/dictation.rs:34-48`;
    - `mobile_runner_process.rs:66` (no PG);
    - `tool/lsp.rs:355` (no PG);
    - `selfdev/build_queue.rs:105`;
    - `tool/remote_exec.rs:135` (KOD lost on exec);
    - `server/debug_testers.rs:177`;
    - `terminal_launch.rs:133` hook;
    - `jcode-sdk/src/launch.rs:474` (no setsid on unix);
    - `src/cli/debug.rs:256`.
13. **By design (excluded):** terminal windows, companion, menubar, API bridge, cloud supervisor and ControlMaster, the Windows keepalive, Desktop.

## 8. Candidate reusable spawn helpers

| helper | path:line | what it gives | gap |
|---|---|---|---|
| `spawn_detached`, `spawn_detached_without_console_window`, `reap_detached`, `signal_detached_process_group`, `is_process_running`, `replace_process` | `jcode-base/src/platform.rs:409,446,466,290,~247,499` (522 lines, **no `//!` header**) | the shared detach and group-signal primitives already used by bash, background, hooks, browser, session_launch, terminal_launch, companion, dictation and the CLI kill path | no owner, no PID record, no kill_on_drop variant, no crash cover |
| `BackgroundTaskManager` (`register_detached_task`, `cancel_with_grace`, `terminate_detached_groups`, `persisted_detached_running_tasks_for_session`) and `ToolHandoff` / `HandoffProcess` | `jcode-base/src/background.rs:467,1479,1597,1767,40-125` (1863 lines, header yes) | the only persisted registry with `session_id` + `pid` per process group; TERM, grace, then KILL on the group | not every spawn is registered; nothing sweeps by session; PID reuse is unguarded (no start-time check, INFERRED) |
| `hooks::process::run` + `Group` guard | `jcode-base/src/hooks/process.rs:22-89` (100 lines, header yes) | PG + KOD + group SIGKILL on drop, plus a timeout | hook-specific signature |
| `kill_process_group` | `jcode-base/src/mcp/client.rs:815` | killpg SIGKILL | private |
| `ProcessGroupKillGuard` | `jcode-app-core/src/tool/bash.rs:674-696` | killpg on drop, disarmable | private |
| inline PG + PDS + KOD + Drop-killpg recipe | `jcode-tui/src/tui/cloud_git.rs:224-248`, `src/cli/ssh_transport.rs:307-395` (`OwnedChild`), `jcode-tui/.../cloud_environment.rs:222-230` (`FulfillProcessGroup`) | the strongest pattern in the repo | copied, not factored out; PDS is Linux-only |
| `KillOnDrop` / `terminate` | `jcode-voice/src/command_capture.rs:209-242` | group TERM, 300 ms, KILL | private |
| sdk `signal_process_group`, `terminate_child`, `stop_daemon_pid`, `spawn_detached`, `no_console_window` | `jcode-sdk/src/launch.rs:595,611,562,474`; `process.rs:13` | dependency-free duplicates | sdk `spawn_detached` has no setsid on unix |
| private `spawn_detached` duplicates | `jcode-desktop-open/src/lib.rs:78-101`; `src/cli/companion_autostart.rs:54-76` | - | three diverging copies |
| `inherited_children::start` | `jcode-base/src/inherited_children.rs` (196 lines, header yes) | reaps across exec; kills MCP children on Linux | macOS stub |

**Files over 500 lines in this area** (lines, `//!` header):
- jcode-app-core:
  - `tool/bash.rs` 1486 no
  - `server.rs` 2192 no
  - `server/client_actions.rs` 1240 yes
  - `server/client_disconnect_cleanup.rs` 513 no
  - `server/reload.rs` 680 no
  - `server/socket.rs` 562 no
  - `server/util.rs` 1177 no
  - `session_launch.rs` 876 yes
  - `tool/remote_exec.rs` 585 yes
  - `tool/bridge_reload.rs` 507 yes
  - `tool/lsp.rs` 1027 yes
  - `tool/mcp.rs` 1220 yes
  - `tool/browser.rs` 1385 no
  - `tool/browser_fast.rs` 818 yes
  - `tool/browser_jev.rs` 611 yes
- jcode-base:
  - `background.rs` 1863 yes
  - `platform.rs` 522 no
  - `browser.rs` 2271 no
  - `browser_detect.rs` 628 yes
  - `browser_safari.rs` 700 yes
  - `provider/chatgpt_web_instance.rs` 1403 yes
  - `mcp/client.rs` 1019 yes
  - `mcp/manager.rs` 1480 yes
  - `mcp/pool.rs` 769 yes
  - `hooks.rs` 614 yes
  - `hooks/plugin_hooks.rs` 1038 yes
  - `plugin.rs` 888 yes
  - `power_inhibit.rs` 685 yes
- jcode-provider-claude-code-runtime: `lib.rs` 948 yes, `process.rs` 561 yes, `settings.rs` 737 yes
- jcode-sdk: `launch.rs` 1048 yes, `ssh.rs` 984 yes
- jcode-terminal-launch: `lib.rs` 1603 no
- jcode-tui: `cloud_git.rs` 655 yes, `app/cloud_environment.rs` 546 yes, `app/dictation.rs` 549 no
- jcode-voice: `command_capture.rs` 546 yes, `dictation.rs` 690 no
- jcode-desktop-open: `lib.rs` 516 yes
- src/cli: `ssh_transport.rs` 1295 yes
- Test files over 500 lines: `jcode-base/src/browser_tests.rs` 1478, `tool/browser_tests.rs` 1273, `tool/browser_fast_tests.rs` 1286, none with a header.

All counts are VERIFIED with `wc -l`.

## 9. Constraints

- **macOS (this machine):**
  - no `PR_SET_PDEATHSIG`;
  - reading another process's environment needs `KERN_PROCARGS2`, hence the stub in `inherited_children.rs:62-67`;
  - the existing parent-death protection (`cloud_git.rs:231`, `ssh_transport.rs:375`, `cloud_managed.rs:443`, `dispatch_debug_parent.rs:36`) is Linux-only.
- **Reload is `exec`:** the PID and pgid are kept, no destructors run, and `kill_on_drop` never fires. Only `abort_live_tasks_for_reload` and `inherited_children` act. Detached tasks are meant to survive a reload (`background.rs:491-493` [P]: "Detached processes outlive this server … reconciliation must never clobber them"). Any session-close sweep must not break reload persistence.
- **Escape from group kills:** setsid, double-fork and daemonizing helpers (for example `chrome_crashpad_handler`, OBSERVED) leave the group. Group kill is not a full process-tree kill.
- **`kill_on_drop` semantics:** tokio's `kill_on_drop` signals only the direct child, never its group or descendants. INFERRED from tokio docs (https://docs.rs/tokio/latest/tokio/process/struct.Command.html#method.kill_on_drop); not re-read in this audit.
- **Stored PIDs** (status files, pid files) have no start-time check, so killing by stored PID risks PID reuse. INFERRED.
- **Windows:** group kill is `taskkill /T /F`, so `signal_detached_process_group` ignores the signal number (`platform.rs:314-345`). `terminate_detached_groups` on Windows therefore kills on its "probe" call (`background.rs:1611-1614`).
- **Chrome 136+** requires a non-default `--user-data-dir` for remote debugging (https://developer.chrome.com/blog/remote-debugging-port).
- **Uncommitted work:** others' uncommitted changes in `extension_runtime/` and `tool/policy/` must not be disturbed.

## 10. Open questions

1. OBSERVED wrappers such as 8554 (pgid 8512), 52315 (pgid 52311) and 85637 (pgid 85626) have **pgid ≠ pid**. `platform::spawn_detached` setsids, so the wrapper should lead its own group. Which path or build spawned them: an older binary, the batch tool, or a swarm worker process that already led the group? Their group leaders are gone.
2. Does a user interrupt (Esc) or a turn cancel abort the bash tool future before `register_detached_task`, leaving an unrecorded orphan (§7 item 7)?
3. Does the Claude Code CLI kill its own MCP servers and Bash children on SIGTERM or stdin EOF? jcode relies on that.
4. Does the external bridge `session start` daemon exit when its jcode session or server dies?
5. Does REA launch its own Chrome (it has `capture_browser_scenario`, `capture_web_screenshot`), or only attach to an existing CDP endpoint? Which processes did the six surviving Chromes have as parents: the bash wrappers, `claude` CLIs or REA? The root agent's process data should settle this. No Chrome with `--remote-debugging-port` was running at snapshot time.
6. Does headless Chrome exit on EOF of `--remote-debugging-pipe` when jcode is SIGKILLed? No primary source was found.
7. Is the session's `McpManager` actually dropped on session close? Does the daemon exit via `process::exit`, which skips the pool Drop?
8. Are 14 `amq-mcp local channel jcode` and 14 `claude-peers-mcp` servers (ppid 48734, all 46 min old) one per live session, or leftovers from closed sessions? This needs the live session count.
9. What is the PID-reuse exposure of `terminate_detached_groups` on stale status files?
