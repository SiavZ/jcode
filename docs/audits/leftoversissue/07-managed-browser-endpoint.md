# Phase 07: Managed browser endpoint

Execution mode: parallel domain track.
Depends on: O3 (supervisor with `register`, `terminate_record`, `owned`) and D1 (per-session scratch layout, [phase 08](08-scratch-isolation-and-retention.md)) for W1. W3 also needs R3 (listening-port attribution, [phase 09](09-resource-governance.md)) and U2 (the `jcode processes` CLI, [phase 10](10-user-client-and-api-surfaces.md)) and V3, because L07-12 calls `browser_process.rs` from phase 06 task L06-09 (README section 9.6).
Produces:
- W1: `browser` action `cdp_endpoint` and `cdp_stop` backed by a session-owned headless Chromium with a loopback CDP endpoint, shared Chromium executable discovery, idle stop and crash recovery.
- W2: exact agent guidance in the `browser` tool description, its schema, the system prompt, and a non-blocking bash advisory for hand-launched debug browsers.
- W3: the CDP port recorded on the browser's record through phase 09's `ports::refresh`, the bash advisory naming the current holder of a fixed port, and crashpad attribution for the managed browser through phase 06's `browser_process.rs` (K25).

## 1. Goal, findings covered and limits

Agents launched Chrome from `bash` because nothing in jcode returns a CDP endpoint, and REA's tool schemas need one. This phase gives every session one jcode-owned headless Chromium on a kernel-chosen loopback port, tells agents to use it, and flags hand-launched debug browsers in the bash result.

| Finding | Contract that closes it | Milestone |
| --- | --- | --- |
| F29 No jcode tool provides a CDP endpoint | `browser` with `action: "cdp_endpoint"` returns `http://127.0.0.1:<port>` and `ws://127.0.0.1:<port>/devtools/browser/<id>` for one Chromium per session. The process is registered as `Session { session_id }`, role `Browser`, label `managed-browser`, so D2 stops it with the session. `--remote-debugging-port=0` makes port collisions impossible. | W1, W3 |
| F30 No guidance or advisory | Tool description, schema text and system prompt line in section 9, plus an advisory appended to every bash result whose command launches a Chromium-family browser with `--remote-debugging-port`. | W2, W3 |

Limits, each stated with its mitigation:
- The CDP port has no authentication. Any local process, including another local user's, that reaches `127.0.0.1:<port>` controls the browser. Chrome rejects `Host` headers that are neither an IP address nor `localhost`, and cross-origin WebSocket upgrades (VERIFIED locally, section 3), the profile is fresh per session, 0700, and holds no user cookies, the port is random, and the browser stops when idle. Phase 13 records the multi-user residual.
- Idle detection sees jcode tool calls and CDP targets with an attached client. A client that only issues browser-level commands without attaching to a target is invisible to the second signal; the lease from the last `cdp_endpoint` call still covers it for `browser_idle_timeout`.
- jcode never adds `--no-sandbox`. On Linux as root, or where unprivileged user namespaces are blocked, Chromium refuses to start and the action returns Chromium's own stderr line with that cause.
- FreeBSD (D15, limit F-9): the ports Chromium is installed as `/usr/local/bin/chrome`, a wrapper that exits 1 unless `kern.ipc.shm_allow_removed=1`. The launcher reads that sysctl first and returns an error that names it and the command `sysctl kern.ipc.shm_allow_removed=1`; jcode never changes a sysctl. The port has no crashpad handler, so no crashpad record exists there. The port has no real sandbox (INFERRED, research 06 section 6); jcode still never adds `--no-sandbox`. If the stock flags fail in the FreeBSD VM, L07-13 records Chromium's stderr line in F-9 and the live test uses the stub of that task.
- Snap and Flatpak Chromium are not used: their confinement does not grant access to hidden directories in `$HOME` such as `~/.jcode` (INFERRED from snapd's `home` interface documentation, https://snapcraft.io/docs/home-interface). Discovery skips `/snap/bin` and `flatpak run` candidates and falls back to Playwright's Chromium.
- A script that launches Chrome internally (for example a Python Playwright script) is not seen by the advisory. Its processes are still owned through phase 04 residual adoption (D3) and phase 02 argv markers (D10).

Skipped on purpose: a visible (headed) mode, a user-supplied executable setting, a `url` argument on `cdp_endpoint`, and a jcode-side CDP driver for `open`, `eval` or `click`. Nothing in F29 or F30 needs them. The agent opens pages through the endpoint consumer.

## 2. Decision: an action in the existing `browser` tool

The managed endpoint is two new values of the existing `browser` tool's `action` enum, handled before provider resolution. It is not a new provider and not a new tool.

| Option | Evidence | Verdict |
| --- | --- | --- |
| New `BrowserProvider` | The trait (`crates/jcode-app-core/src/tool/browser.rs:133-160`) requires `execute(action, &BrowserInput, ...)` for page actions such as `open`, `eval`, `click`, which the bridge implements. A CDP provider would need a jcode CDP driver for all of them. `resolve_provider` (`:486-504`) selects by browser name, not by backend kind. | Rejected: large driver with no consumer. |
| Separate tool | `docs/BROWSER_PROVIDER_PROTOCOL.md:9` commits to "a single first-class `browser` tool" and lists CDP adapters as a backend (`:13`, `:112-113`). Every tool definition is sent to the model on every turn, sorted by name (`crates/jcode-app-core/src/tool/mod.rs:655-679`), so a new tool costs prompt tokens in every session. | Rejected. |
| Action in `browser` | `BrowserTool` is a stateless singleton registered once (`tool/mod.rs:489`). `execute` receives `ToolContext.session_id` (`crates/jcode-tool-core/src/lib.rs:98-108`). The dispatch `match` at `browser.rs:381-396` already special-cases `status`, `setup`, `handoff`. Two enum values plus one description sentence cost the least. | Chosen. |

The action must be intercepted before `resolve_provider` (`browser.rs:360`) and before the macOS bridge safety deny (`:362-379`), because that deny runs for every action except `status` and `setup`, calls `bridge_request` for every action other than `handoff`, and would reject an unknown action.

## 3. Evidence and entry conditions

Code at baseline `314c250d67`, re-read by this writer:

| Claim | Evidence | Tag |
| --- | --- | --- |
| The `browser` tool never launches Chrome. It drives the user's browser through the bridge CLI. | `browser.rs:1142-1200` `run_bridge_cli`; research 03 section 3.1 | VERIFIED |
| Description strings and the handoff switch | `browser.rs:27-39` | VERIFIED |
| Parameter schema with the `action` enum and `browser` enum | `browser.rs:240-351` (action enum `:247-252`, browser enum `:283-290`) | VERIFIED |
| Dispatch | `browser.rs:353-397` | VERIFIED |
| `crates/jcode-app-core/src/tool/browser.rs` is 1385 lines, no `//!` header, and pinned at 1385 by the size ratchet; `crates/jcode-base/src/browser.rs` is a different file of 2271 lines, pinned at 2271 | `wc -l`; `scripts/code_size_budget.json:20` | VERIFIED |
| Only jcode-launched Chromium uses `--remote-debugging-pipe`, no TCP port | `crates/jcode-base/src/provider/chatgpt_web_instance.rs:204-227` | VERIFIED |
| Chrome discovery exists twice: `find_chrome` (env, config, PATH, macOS apps, Playwright cache, no Windows) and `BrowserKind` tables (macOS app names, Linux commands, Windows relative paths inside `is_installed`) | `chatgpt_web_instance.rs:69-166`; `crates/jcode-base/src/browser_detect.rs:141-211`, `:226-236`, `:360-401` | VERIFIED |
| chatgpt-web idle reaper and shutdown pattern | `chatgpt_web_instance.rs:660-701`, `:546-558` | VERIFIED |
| `jcode-base` already has `reqwest` and `tokio-tungstenite`; `jcode-app-core` reaches `jcode-base` through `pub use jcode_base::*` | `crates/jcode-base/Cargo.toml:30-31`; `crates/jcode-app-core/src/lib.rs:68` | VERIFIED |
| MCP servers get only process env and static config env; pooled servers are shared across sessions | `crates/jcode-base/src/mcp/child_env.rs:35-42`; `crates/jcode-base/src/mcp/pool.rs:1-10` | VERIFIED (via child agent, spot-read) |
| REA tools take the endpoint as a `cdp_endpoint` argument: "Literal loopback CDP endpoint: `http://127.0.0.1:PORT`, or `ws://127.0.0.1:PORT/devtools/browser/ID`". Their schema example is `http://127.0.0.1:9222`, the incident's port. | REA MCP tool schemas `list_browser_targets`, `inspect_web_page`, `capture_browser_scenario` (`browser.mode: "connect"`), loaded in this session | VERIFIED |
| System prompt has no browser or dev-server guidance | `crates/jcode-base/src/prompt/system_prompt.md:1-35`, embedded at `crates/jcode-base/src/prompt.rs:7` | VERIFIED |
| Bash result note pattern | `crates/jcode-app-core/src/tool/bash.rs:912-918` appends `file_edit_hint` to foreground results only; background returns at `:890-892` before it; background text built at `:1457` | VERIFIED |
| `jcode-command-risk` classifies deletion blast radius for a refuse/reflect gate and has no advisory output | `crates/jcode-command-risk/src/lib.rs:45-57`, `:205`; `gate.rs:25-32`; called only from `bash_destructive_gate.rs:18-44` and `apply_patch.rs:188-189` | VERIFIED |
| FreeBSD discovery: `BrowserKind::is_installed` and its command tables are gated `not(any(macos, windows))`, so FreeBSD takes the Linux PATH branch; `PATH_CANDIDATES` already holds the bare name `chrome` | `browser_detect.rs:165`, `:336`, `:392-395`; `chatgpt_web_instance.rs:90-96` | VERIFIED |
| FreeBSD browser state: `is_browser_running` reads `/proc` only under `cfg(linux)` and its fallback `not(any(linux, macos, windows))` returns `false` (`browser.rs:1920-1923`). `launch_browser_detached` has a Linux block (`:1938`) and a fallback that returns `false` (`:2000-2004`). On FreeBSD a browser therefore always looks closed and is never launched. The file is 2271 lines, pinned at 2271 | `crates/jcode-base/src/browser.rs`; `scripts/code_size_budget.json:33` | VERIFIED |
| Ports Chromium on FreeBSD: binary `/usr/local/share/chromium/chrome` behind the wrapper `/usr/local/bin/chrome`; no `chromium` binary; the wrapper exits 1 unless `kern.ipc.shm_allow_removed=1`; crashpad is dropped under `is_bsd` and the package has no `chrome_crashpad_handler`; the sandbox is an OpenBSD-style stub | [research 06](research/06-freebsd.md) section 6 (freebsd-ports `www/chromium` 158.0.8127.36, Makefile `:420-428`, `files/chrome.in`) | VERIFIED (ports tree), INFERRED (sandbox) |
| Not yet run on FreeBSD: `--headless=new --remote-debugging-port=0 --user-data-dir=<dir>` with the port's Chromium; L07-13 runs it in the VM | research 06 section 6 | UNVERIFIED |

Local experiment by this writer (macOS 26, Chrome 158, throwaway profile under `/tmp`, all processes killed and the directory removed afterwards):
- `--headless=new --remote-debugging-port=0 --user-data-dir=<dir>` wrote `DevToolsActivePort` (`64640` then `/devtools/browser/<uuid>`) and printed `DevTools listening on ws://127.0.0.1:64640/...` on stderr. `lsof` showed one listener on `127.0.0.1` only. `[::1]` and the LAN address refused. VERIFIED.
- `GET /json/version` with `Host: evil.example` returned "Host header is specified and is not an IP address or localhost". A WebSocket upgrade with no `Origin` and with `Origin: http://127.0.0.1:<port>` got `101`, with `Origin: https://evil.example` got `403`. VERIFIED. Source: https://chromium.googlesource.com/chromium/src/+/refs/heads/main/content/browser/devtools/devtools_http_handler.cc
- `Target.getTargets` reported the page as `attached: false`, then `attached: true` while a second WebSocket client was attached to it, then `false` after that client closed. VERIFIED. This is the idle signal in section 8.
- 8 processes shared one process group. SIGTERM to the browser ended all of them within 0.2 s. `DevToolsActivePort`, `SingletonLock -> <host>-<pid>` and `SingletonSocket` stayed behind as stale files. VERIFIED. The launcher therefore deletes stale files before every launch.
- With `TMPDIR` set to a 109-byte path, macOS Chrome still put `SingletonSocket` under `/var/folders/.../T/`, so it ignores `TMPDIR`. On Linux, Chromium creates the socket directory in the temp directory and aborts with `LOG(FATAL) "Socket path too long"` when the path exceeds `sun_path` (https://chromium.googlesource.com/chromium/src/+/refs/heads/main/chrome/browser/process_singleton_posix.cc). INFERRED for Linux. This drives the short scratch layout in phase 08.

External facts used: Google Chrome-branded builds 136+ ignore `--remote-debugging-port` on the default profile (https://developer.chrome.com/blog/remote-debugging-port), which a session profile satisfies. Chrome binds the DevTools server to `127.0.0.1` and does not read `--remote-debugging-address` in `chrome/browser/devtools/remote_debugging_server.cc` (https://chromium.googlesource.com/chromium/src/+/refs/heads/main/chrome/browser/devtools/remote_debugging_server.cc), VERIFIED by a child agent. Puppeteer and Playwright default flags: https://raw.githubusercontent.com/puppeteer/puppeteer/main/packages/puppeteer-core/src/node/ChromeLauncher.ts and https://raw.githubusercontent.com/microsoft/playwright/main/packages/playwright-core/src/server/chromium/chromiumSwitches.ts.

Entry conditions: O3 gives `ProcessSupervisor::register`, `terminate_record`, `owned(owner)` and the `SpawnRegistrar` through which phase 01's `OwnedCommand` registers (K03; README sections 3.3 and 9.2). D1 gives `scratch_maintenance::layout::session_scratch_dir(session_id)`. W3 also needs R3's port lookup and U2's `jcode processes list --json` (section 11). L07-12 needs `browser_process::attribute_crashpad` from phase 06 L06-09 (K25).

## 4. Proposed modules and owners

```
crates/jcode-base/src/
├── browser_detect.rs                  (628 -> about 420) declares `mod executable; mod system_default;`
├── browser_detect/executable.rs       new, <= 220: `impl BrowserKind { executable_path() }`, `chromium_executable(choice)`
├── browser_detect/executable_tests.rs new, <= 200
├── browser_detect/system_default.rs   new, <= 230: moved `:420-625` unchanged
├── managed_browser.rs                 new, <= 250: facade, per-session lock, ledger lookup, recovery, stop
├── managed_browser/launch.rs          new, <= 230: flags, OwnedCommand, stale-file cleanup, readiness wait
├── managed_browser/probe.rs           new, <= 180: DevToolsActivePort parse, /json/version, Target.getTargets
├── managed_browser/idle.rs            new, <= 140: idle reaper task
├── managed_browser/freebsd.rs         new, <= 90: `shm_allow_removed_enabled()` through `sysctlbyname`, `browser_running(names)` through `jcode_process::snapshot`; both compile on every OS and return the neutral value off FreeBSD
├── managed_browser/freebsd_tests.rs   new, <= 120
├── managed_browser/*_tests.rs         new, each <= 300
├── provider/chatgpt_web_instance.rs   (1403 -> about 1230) `find_chrome` keeps its overrides, then calls `chromium_executable`
└── lib.rs                             (244) adds `pub mod managed_browser;` and the header tree line
crates/jcode-app-core/src/tool/
├── browser.rs                         (1385 -> about 1265) intercept + module declarations
├── browser_schema.rs                  new, <= 180: description and schema moved from `browser.rs:27-39`, `:240-351`
├── browser_managed.rs                 new, <= 160: action handler and result text
├── browser_managed_tests.rs           new, <= 300
├── bash_browser_advisory.rs           new, <= 140: detector and advisory text
└── bash_browser_advisory_tests.rs     new, <= 200
```

| Interface | Signature | Owner |
| --- | --- | --- |
| Executable discovery | `pub fn chromium_executable(choice: ChromiumChoice) -> Result<(BrowserKind, PathBuf)>`; the flavor filter `ChromiumChoice::{Any, ChromeOnly, Kind(BrowserKind)}` (K26). `Any` order: Chrome, Chromium, Edge, Brave, newest Playwright Chromium; the managed browser calls it. `ChromeOnly` keeps today's `find_chrome_in` candidates and order: the PATH names `google-chrome`, `google-chrome-stable`, `chromium`, `chromium-browser`, `chrome` (`chatgpt_web_instance.rs:90-96`), the macOS Chrome and Chromium apps (`:98-102`), then the newest Playwright Chromium (`:131-153`); chatgpt-web calls it. | phase 07 |
| Ensure endpoint | `pub async fn managed_browser::ensure(session_id: &str, choice: ChromiumChoice) -> Result<ManagedEndpoint>` | phase 07 |
| Endpoint value | `ManagedEndpoint { http: String, ws: String, port: u16, pid: u32, record_id: String, browser: String, profile_dir: PathBuf, reused: bool, restarted: bool, idle_timeout: Duration }` | phase 07 |
| Stop | `pub async fn managed_browser::stop(session_id: &str) -> Result<bool>` | phase 07 |
| Reaper | `pub fn managed_browser::start_idle_reaper()` (idempotent, `Once`) | phase 07 |
| Advisory | `pub(super) fn browser_launch_advisory(command: &str) -> Option<String>` | phase 07 |

## 5. Tasks and sequencing

| Task | Milestone | Files and line budgets | Work | Acceptance check |
| --- | --- | --- | --- | --- |
| L07-01 | W1 | `browser_detect.rs` (shrinks), `browser_detect/executable.rs` <= 220, `browser_detect/system_default.rs` <= 230, `browser_detect/executable_tests.rs` <= 200, `chatgpt_web_instance.rs` (shrinks) | Move `system_default_browser_id` and its mappers (`browser_detect.rs:420-625`) unchanged into `system_default.rs` with `pub use`. Move the Windows relative-path table out of `is_installed` (`:378-386`) into `executable.rs` and have `is_installed` call it. Add `executable_path()`: macOS `/Applications` and `~/Applications/<macos_app_name>.app/Contents/MacOS/<process_names()[0]>`; Windows `ProgramFiles`, `ProgramFiles(x86)`, `LOCALAPPDATA` joined with the table; Linux PATH lookup of the non-Flatpak `linux_commands()` plus bare `chrome`, skipping `/mnt/<drive>` (moved `is_windows_mount`, `chatgpt_web_instance.rs:156-166`) and `/snap/`. Move the Playwright cache search (`:131-153`). `find_chrome` (`:69-88`) keeps `JCODE_CHATGPT_WEB_CHROME` and config, then calls `chromium_executable(ChromiumChoice::ChromeOnly)` (K26). Move tests `:1190-1234` and `:1303-1312`. | `cargo test -p jcode-base browser_detect` and `cargo test -p jcode-base chatgpt_web_instance` pass on macOS, Linux and Windows CI. New tests use fake trees under a temp dir for each OS layout, the WSL mount filter, the snap filter and Playwright ordering. A fake tree that holds only Edge and Brave yields Edge for `Any` and no Edge or Brave candidate for `ChromeOnly`; a tree with Chrome and Edge yields Chrome for both. `find_chrome` resolves the same binary as before on the audit Mac. |
| L07-02 | W1 | `managed_browser/probe.rs` <= 180, `probe_tests.rs` <= 300 | `read_active_port(profile) -> Option<(u16, String)>` needs two non-empty lines, port 1 to 65535, path starting `/devtools/browser/`. `version(port)` is `GET http://127.0.0.1:<port>/json/version` with a 2 s timeout, returning `webSocketDebuggerUrl`. `attached_clients(ws)` connects with tokio-tungstenite without an `Origin` header, sends `Target.getTargets`, counts `attached: true`, 3 s timeout. | Unit tests parse good, truncated, non-numeric and wrong-path files. A fake HTTP and WebSocket server on `127.0.0.1:0` serves `/json/version` and `Target.getTargets` fixtures, including a hung server that must time out. |
| L07-03 | W1 | `managed_browser/launch.rs` <= 230, `launch_tests.rs` <= 300 | Profile `<session scratch>/browser/profile`, created 0700. Before launch: refuse if `SingletonLock` names this host and a live PID whose argv carries this `--user-data-dir` and no ledger record owns it; otherwise delete `DevToolsActivePort`, `SingletonLock`, `SingletonSocket`, `SingletonCookie`. Spawn through `OwnedCommand` with owner `Session { session_id }`, lifetime session, role `Browser`, label `managed-browser`, markers `[profile]`, `DropAction::Detach` (the record, not the handle, carries the lifetime, and every stop goes through `terminate_record`), stdin null, stdout null, stderr appended to `<session scratch>/browser/chromium.log`. Flags in section 7. Poll `DevToolsActivePort` every 100 ms for up to 20 s, then confirm with `version`. On timeout or exit: `terminate_record`, return the last 20 lines of `chromium.log`. | Test with a fake executable script that writes `DevToolsActivePort` and serves the fake endpoint: record registered before readiness; stale files removed; a fake that exits early yields an error carrying its stderr; a fake that never writes the file is terminated after the deadline and no process with its marker remains. |
| L07-04 | W1 | `managed_browser.rs` <= 250, `managed_browser_tests.rs` <= 300 | Per-session `tokio::sync::Mutex` in a `LazyLock<Mutex<HashMap<String, Arc<..>>>>`. `ensure` looks up `owned(Session { session_id })` for a `Running` record labelled `managed-browser` (the ledger is the truth, so exec reload, resume and `/clear` transfers find the transferred record). Reuse when identity matches and `version` returns the recorded WebSocket URL. If alive but unanswering on two probes 1 s apart, `terminate_record` with `ReapReason::Unresponsive` (K10) and relaunch. If dead, relaunch with `restarted: true`. Record `last_used = now` on every call. `stop` terminates the record. | Tests with the fake executable: two concurrent `ensure` calls in one session start one process; two sessions get two processes, two profiles and two ports; killing the fake makes the next call return `restarted: true` and a new port; a fake that stops answering is terminated and its closed record carries `ReapReason::Unresponsive`; after a simulated owner transfer the new session id reuses the same record. |
| L07-05 | W1 | `managed_browser/idle.rs` <= 140, `idle_tests.rs` <= 200; one line in `crates/jcode-app-core/src/server.rs` near `:2022` (patch to phase 05) | Every 30 s, for each `Running` `managed-browser` record of this daemon instance: if `attached_clients > 0`, set `last_active = now`. Stop with `ReapReason::Idle` (K10) when `now - max(last_used, last_active) >= browser_idle_timeout`, read from the validated `SupervisorPolicy` (phase 03 O5). Records with no in-memory entry (first pass after an exec reload) start their clock at the reaper's first sight. `start_idle_reaper()` runs at daemon start and on the first `ensure`. | Paused-clock tokio test: a lease expires and stops the fake, and its closed record carries `ReapReason::Idle`; an attached client keeps it alive past the timeout; a reload simulation (fresh map, existing record) stops it one timeout after the reaper first sees it; with `browser_idle_timeout = "0"` in config the reaper still stops the fake after the 10 m default (K30); with `supervision = false` the reaper writes one `would_terminate` line and the fake keeps running. |
| L07-06 | W1 | `browser.rs`, `browser_schema.rs` <= 180, `browser_managed.rs` <= 160, `browser_managed_tests.rs` <= 300, `scripts/code_size_budget.json` | Move `browser_tool_description_text`, `browser_handoff_disabled` and the body of `parameters_schema` into `browser_schema.rs`. Add `cdp_endpoint` and `cdp_stop` to the action enum. In `execute`, before `resolve_provider`, `if let Some(result) = browser_managed::dispatch(&params, &ctx).await { return result; }`. `browser` accepts `auto` (mapped to `ChromiumChoice::Any`, K26), `chrome`, `chromium`, `edge`, `brave` (each `ChromiumChoice::Kind`) for these actions; any other value errors naming the allowed ones. Result text and metadata in section 9. Lower the `browser.rs` budget to its new length. | `cargo test -p jcode-app-core browser_managed` passes with the fake executable. A schema test asserts both actions. A test asserts `cdp_endpoint` on macOS never reaches `require_safe_macos_bridge_command`. `python3 scripts/check_code_size_budget.py` passes. |
| L07-07 | W1 | `managed_browser/live_tests.rs` <= 250, `.github/workflows/ci.yml` (patch to phase 00) | A live test launches the real discovered Chromium through `ensure`, checks `/json/version`, the loopback-only listener, `Host` rejection, `Origin` rejection, `attached` toggling, `stop` leaving zero processes with the profile marker, and a second session getting a different port. CI sets `JCODE_REQUIRE_CHROMIUM=1` so a missing browser fails instead of skipping. | Passes on `ubuntu-latest`, `macos-latest` and `windows-latest`, which ship Chrome and Edge, under isolated `JCODE_HOME` with `JCODE_TEST_SESSION=1`. |
| L07-08 | W2 | `browser_schema.rs`, `crates/jcode-base/src/prompt/system_prompt.md`, `browser_managed_tests.rs` | Insert the exact texts of section 9.1. | Tests assert both description variants and `DEFAULT_SYSTEM_PROMPT` contain `cdp_endpoint`, and that the system prompt contains `run_in_background`. |
| L07-09 | W2 | `bash_browser_advisory.rs` <= 140, `bash_browser_advisory_tests.rs` <= 200, `bash.rs`, `bash_output.rs` (patch to phase 04; its extraction of the result code lives in `bash_output.rs`) | Detector and text of section 9.2. In `BashTool::execute`, compute `let advisory = bash_browser_advisory::browser_launch_advisory(&params.command);` before the background branch (`bash.rs:890`) and append it after two newlines to the foreground output (beside `file_edit_hint`, `:912-918`) and to the background start text (`:1457`). Also set `metadata.advisory = "managed_browser"`. Never blocks or changes the command. | Detector tests: positives and negatives listed in section 9.2. Tool tests: a foreground `echo` command and a `run_in_background` command containing the trigger both carry the advisory; an unrelated command does not. |
| L07-10 | W3 | `managed_browser/launch.rs`, `bash_browser_advisory.rs`, their tests | After readiness, call phase 09's `ports::refresh` for the record, which writes the CDP listener into its `ports`. In the advisory, when the command names a fixed port, call `ports::holder` and append its line (phase 09 section 4.6.2). | With a fake listener registered as another session's record on port P, the advisory for `--remote-debugging-port=P` names that session and task. Against a private-socket daemon with an isolated `JCODE_HOME` and `JCODE_TEST_SESSION=1`, after `cdp_endpoint` with the fake executable, `jcode processes list --json` (phase 10 L10-11, milestone U2) contains the managed browser's record with role `Browser`, label `managed-browser` and a `ports` entry with address `127.0.0.1` and the returned port, and the plain-text `jcode processes list` row shows `127.0.0.1:<port>`. |
| L07-11 | W3 | `docs/BROWSER_PROVIDER_PROTOCOL.md`, `docs/PROCESS_SUPERVISION.md` section (patch to phase 10), `architecture/process-supervision-ownership.json` records and headers (patch to phase 00) | Replace the draft CDP lines (`:13`, `:112-113`) with the implemented `cdp_endpoint` contract and the security limits of section 8. Render headers for every new or changed code file with `scripts/architecture/render_headers.py`. New ownership records go only into `architecture/process-supervision-ownership.json`, owner `phase07-managed-browser` (K33). | `python3 -m scripts.architecture.check --changed-from <base>` is clean for every file in section 10. |
| L07-12 | W3 | `managed_browser/launch.rs`, `managed_browser/launch_tests.rs`, `managed_browser/live_tests.rs` (inside the budgets above) | Crashpad attribution (K25). On macOS the profile marker does not reach `chrome_crashpad_handler`, which double-forks to ppid 1 (phase 06 section 3.4, OBSERVED). After readiness, the launcher calls phase 06's `browser_process::attribute_crashpad(record, snapshot)` 2 s and 5 s after spawn, as the chatgpt-web launch does, and registers each match through `ProcessSupervisor::register` with `RegisterRoot::Running(identity)` (K11), owner `Session { session_id }`, role `Browser`, label `crashpad`. No second correlation is written in this phase. | Unit test with synthetic `ProcessInfo` sets: a crashpad started in the window under the launched bundle is registered with the browser record's owner, and the 54891/54909 shape (an unowned main process of the same bundle in the window) registers nothing. The L07-07 live test on macOS asserts that 3 s after `cdp_stop` no `chrome_crashpad_handler` started within 5 s of the managed browser's start is alive, and records whether the hardening flags suppressed crashpad. |
| L07-13 | W1 | `managed_browser/freebsd.rs` <= 90, `managed_browser/launch.rs`, `browser_detect/executable.rs` (inside its 220), `managed_browser/launch_tests.rs`, `managed_browser/live_tests.rs`, `.github/workflows/freebsd-process.yml` (phase 00 file, no edit) | FreeBSD managed browser (D15, F-9). `executable.rs`: on FreeBSD the Linux PATH lookup runs and gains the absolute candidate `/usr/local/bin/chrome` for a daemon whose PATH lacks `/usr/local/bin`; the `/snap/` and `/mnt/<drive>` filters stay. `launch.rs`: before spawning, call `freebsd::shm_allow_removed_enabled()`; when it is false, return the section 1 error and spawn nothing. No `--no-sandbox`. The launcher skips the crashpad step of L07-12 on FreeBSD. `live_tests.rs` runs in the FreeBSD VM: with the `www/chromium` package installed it runs the L07-07 checks; if the package does not install or the stock flags fail, it runs a stub `chrome` script that serves the fake endpoint, and the real-browser check becomes a manual run that phase 13 records under F-9. | In the FreeBSD 15.1 VM (`vmactions/freebsd-vm@v1`): `cargo test -p jcode-base managed_browser` passes; with `kern.ipc.shm_allow_removed=0` the stub-based test returns the actionable error and leaves no process, with `=1` it launches; the live test or the manual run records the Chromium version and whether the stock flags start it. Unit tests on every OS cover the sysctl-off error text through an injected reader. |
| L07-14 | W1 | `crates/jcode-base/src/browser.rs` (patch, line count unchanged), `managed_browser/freebsd.rs`, `managed_browser/freebsd_tests.rs` <= 120 | Make `is_browser_running` and `launch_browser_detached` work on FreeBSD. In `is_browser_running`, replace the body `false` of the `not(any(linux, macos, windows))` block with `crate::managed_browser::freebsd::browser_running(names)`. On FreeBSD that function enumerates `jcode_process::snapshot::enumerate(Detail::Full)` (phase 01, X2) and matches the `exe` file name or `argv[0]` file name against `names`; elsewhere it returns `false`. Change the cfg of the Linux launch block (`:1938`) to `any(linux, freebsd)` and the cfg of the fallback (`:2000`) to `not(any(linux, freebsd, macos, windows))`. Both edits keep `browser.rs` at 2271 lines. | In the FreeBSD VM: a test spawns a copy of `sleep` named like a `process_names()` entry and `is_browser_running` is true, then false after it exits; `launch_browser_detached` starts a fake command from the Linux table found through a test `PATH`. `python3 scripts/check_code_size_budget.py` passes with the pin at 2271. |

Sequence: L07-01 and L07-02 in parallel, then L07-03, L07-04, L07-05, L07-06, L07-07 (W1). L07-13 follows L07-07, and L07-14 needs X2. Then L07-08 and L07-09 (W2). Then L07-10, L07-11 and L07-12 (W3); L07-12 starts once phase 06 L06-09 has merged.

## 6. Parallel lanes, dependencies and locks

| Shared file | Integrator | This phase's patch |
| --- | --- | --- |
| `crates/jcode-app-core/src/tool/bash.rs` | phase 04 | advisory call before the background branch and two appends (L07-09) |
| `crates/jcode-app-core/src/server.rs` | phase 05 | `crate::managed_browser::start_idle_reaper();` in daemon startup (L07-05) |
| `crates/jcode-base/src/provider/chatgpt_web_instance.rs` | phase 06 (V3 changes ownership of the same file) | discovery move (L07-01), with `find_chrome` calling `chromium_executable(ChromiumChoice::ChromeOnly)` (K26); lands before or rebases on V3 |
| `crates/jcode-base/src/browser_process.rs` | phase 06 (L06-09) | none: this phase calls `attribute_crashpad` and `chrome_hardening_args` unchanged (L07-03, L07-12) |
| `crates/jcode-base/src/browser.rs` | none; phase 07 alone for the FreeBSD cfg edits | L07-14, line count unchanged (pinned at 2271) |
| `crates/jcode-base/src/prompt/system_prompt.md` | phase 07 | browser and dev-server line (L07-08); phase 08's scratch line (L08-03) lands through this phase's lane |
| `.github/workflows/ci.yml`, `architecture/*.json` | phase 00 | live test job, ownership records |
| `docs/PROCESS_SUPERVISION.md` | phase 10 | managed browser section |

`browser.rs`, `browser_schema.rs`, `browser_detect*`, `managed_browser*` and `bash_browser_advisory*` are owned by this phase alone.

## 7. Configuration, launch flags, migration, rollback and data scope

- `[processes] browser_idle_timeout`, default `"10m"`, env `JCODE_PROCESSES_BROWSER_IDLE_TIMEOUT`. Validation (K30): at least `1m`, at most `24h`; `0` is rejected, because a managed browser without an idle stop would bring back the incident. A rejected or out-of-range value falls back to the `10m` default with one warning (phase 03 L03-18). Defined in `ProcessSupervisionConfig` by phase 03.
- Flags, in order: `--headless=new`, `--remote-debugging-port=0`, `--user-data-dir=<profile>`, `--no-first-run`, `--no-default-browser-check`, `--password-store=basic`, `--use-mock-keychain`, `--disable-background-networking`, `--disable-component-update`, `--disable-sync`, `--disable-default-apps`, `--disable-extensions`, then phase 06's `browser_process::chrome_hardening_args()` (`--disable-breakpad`, `--disable-crash-reporter`), then `--disable-dev-shm-usage`, `--mute-audio`, `--hide-scrollbars`, `--window-size=1280,900`, `about:blank`.
- Never passed: `--remote-debugging-address` (not read by the DevTools server, section 3), `--remote-allow-origins` (absent means only no-`Origin` and same-origin WebSocket clients connect, which REA, Playwright and Puppeteer satisfy), `--remote-debugging-pipe` (reachable only by the parent, so REA could not use it), `--no-sandbox`.
- Data scope: the profile lives in the session scratch directory and holds what the agent browsed. It is pruned with the session's scratch under phase 08 retention, never while the browser or any record references it.
- Migration: none. No existing data or wire field changes; the new metadata fields are additive.
- Rollback: the two actions can be removed from the enum without data loss. With `processes.supervision = false` (D14), `cdp_endpoint` still works; the idle reaper and the `Unresponsive` recovery write `would_terminate` lines and stop nothing, and session-end termination is absent, which is the documented pre-plan behavior. `cdp_stop` is an explicit user or agent action and still stops the browser.

## 8. Failures, races, cancellation and security

| Case | Handling |
| --- | --- |
| Two `cdp_endpoint` calls at once in one session | Per-session mutex; the second returns `reused: true`. |
| Two daemons on one `JCODE_HOME` (F39) | The ledger record is found by both. Chromium's `SingletonLock` blocks a second browser on the same profile; launch refuses rather than kill an unrecorded owner. |
| Browser crash or SIGKILL | Next call detects the dead identity, closes the record, deletes stale files and relaunches with `restarted: true` and a new port. The result tells the agent to pass the new endpoint again. |
| Wedged browser (incident class F40) | Two failed probes lead to `terminate_record` with `ReapReason::Unresponsive` (K10), which escalates to SIGKILL (phase 01). |
| Turn cancel during launch | The record exists before the child runs, so an aborted future leaves a registered process that the idle reaper or session end stops. |
| Exec reload | Processes and records survive (D5). The in-memory map is rebuilt from the ledger; the reaper restarts at daemon start. |
| Session end, daemon stop, daemon crash | D2, D6, D7 through the record. Helpers carry the profile argv marker (D10) and are group or job members. The marker does not reach `chrome_crashpad_handler`, which double-forks to ppid 1 on macOS; it is attributed by phase 06's start-window correlation in `browser_process.rs` (K25) and registered as its own record with the browser's owner (L07-12). |
| PID reuse | Every reuse and every signal goes through the record's identity check (O3). |
| Port collision | Impossible by construction: the kernel picks the port. |
| CDP exposure | Loopback only, `Host` check, `Origin` check, fresh 0700 profile, random port, idle stop. Section 1 states the residual. |
| Prompt injection from pages | Page content reaches the agent only through the endpoint consumer, which already treats it as untrusted (REA marks it). jcode returns no page content from these actions. |
| FreeBSD: `kern.ipc.shm_allow_removed` is 0, or the ports wrapper is missing | `cdp_endpoint` fails before spawning with the sysctl name and fix, or with the hint `pkg install chromium`. Nothing on the host is changed. |
| FreeBSD: no crashpad, no real sandbox | No crashpad record is made. Chromium helpers carry the profile marker and sit in the browser's process group; a helper that left the group is found through the reaper subtree (D10). |
| Windows job nesting | Chromium's renderer sandbox creates its own jobs inside the phase 01 job. Nested jobs need Windows 8 or later (INFERRED). L07-07 runs on `windows-latest` and proves renderers start. |

## 9. Surface contracts and acceptance

### 9.1 Guidance text (W2)

`browser` tool description: both variants at `browser.rs:29` and `:31` gain this final sentence:

> For a DevTools (CDP) endpoint for REA, Playwright or Puppeteer, use action=cdp_endpoint and pass on the returned endpoint. Never launch Chrome from bash.

`action` schema description: `cdp_endpoint starts or reuses this session's headless Chromium and returns its CDP endpoint; cdp_stop stops it.`

System prompt, new lines after `system_prompt.md:21`:

> Need a browser DevTools (CDP) endpoint? Call `browser` with action `cdp_endpoint` and pass the returned `http://127.0.0.1:<port>` to the tool that needs it. Never launch Chrome, Chromium, Edge or Brave from bash.
> Start dev servers and other long-running commands with `run_in_background: true`, and stop them with `bg` when you no longer need them.

### 9.2 Bash advisory (W2, W3)

Detector, on the lowercased command: it fires when the command contains `--remote-debugging-port` and any of `chrome`, `chromium`, `msedge`, `microsoft edge`, `microsoft-edge`, `brave`. The port is the digits after `--remote-debugging-port` and `=` or whitespace. A substring detector is used instead of `jcode_command_risk::tokenize` because it also handles cmd.exe quoting on Windows and `open -a ... --args`, and a false positive costs one extra note.

Positives: `"/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" --headless=new --remote-debugging-port=9222 --user-data-dir="$JCODE_SCRATCH_DIR/a" &`, `open -a "Google Chrome" --args --remote-debugging-port=9223`, `google-chrome --remote-debugging-port 9333`, `chromium-browser --remote-debugging-port=0`, `"C:\Program Files\Google\Chrome\Application\chrome.exe" --remote-debugging-port=9444`, `msedge --remote-debugging-port=9222`, `brave-browser --remote-debugging-port=9222`. Negatives: `chrome --headless --dump-dom https://example.com`, `node --inspect=9229 server.js`, `code --remote-debugging-port=9222` (no browser name).

Text appended to the result:

> Note: this command starts a Chromium-family browser with a DevTools port. Hand-launched browsers on fixed ports collide with other agents and outlive their purpose. Next time call `browser` with action `cdp_endpoint`: it returns this session's own headless Chromium endpoint on a free port, for any tool that takes a `cdp_endpoint`.

W3 adds, when the port is not 0 and `ports::holder` finds a holder, the holder line of phase 09 section 4.6.2, for example `Port 9222 is held by a process of session fox (task bg_51ab). Pick another port or a free one (0).`

### 9.3 Result of `cdp_endpoint`

Text:

```
Managed headless Chromium for this session is ready (<browser>, pid <pid>).
CDP endpoint: http://127.0.0.1:<port>
WebSocket: ws://127.0.0.1:<port>/devtools/browser/<id>
Pass the CDP endpoint to tools that take `cdp_endpoint`. It stops after <timeout> with no attached client and no browser call, and when this session ends.
```

When `restarted` is true the first line becomes `The previous managed Chromium had stopped. A new one is ready (<browser>, pid <pid>). Pass the new endpoint again.` Metadata: `{"managed_browser": ManagedEndpoint}` as JSON, plus the existing `backend: "managed_chromium"` key set by `attach_browser_metadata`.

### 9.4 Platform and client acceptance

| Surface | Acceptance |
| --- | --- |
| macOS | L07-07 live test; Chrome from `/Applications`; no Keychain prompt; zero processes with the profile marker 3 s after `cdp_stop` |
| Linux | L07-07 live test on `ubuntu-latest` with `google-chrome`; Playwright Chromium fallback test with no system browser; snap candidate skipped |
| Windows | L07-07 live test on `windows-latest` (Chrome, then Edge with Chrome hidden from discovery); job termination leaves zero `chrome.exe` with the marker |
| TUI and harness | The tool result renders as plain text; metadata is JSON and passes the harness event round trip (phase 10 U3) |
| CLI | `jcode processes list` lists role `Browser`, label `managed-browser` and the CDP port `127.0.0.1:<port>` (L07-10; W3 depends on U2) |
| FreeBSD | L07-13 in the 15.1 VM: sysctl preflight error and a launch with the stub; real Chromium run or manual check recorded in F-9; L07-14 `is_browser_running` test; zero processes with the profile marker 3 s after `cdp_stop` |
| REA | Manual check recorded by phase 13: `list_browser_targets` with the returned `http://127.0.0.1:<port>` lists the `about:blank` page |

## 10. Header policy and extraction ledger

Every new or changed code file gets the version-1 header rendered by `scripts/architecture/render_headers.py`. New ownership records go only into `architecture/process-supervision-ownership.json`, with owner `phase07-managed-browser`, never into harmonization fragments (K33). A file that already has a record keeps its owner.

| Existing file | Lines | `//!` | Decision | Owner |
| --- | ---: | --- | --- | --- |
| `crates/jcode-app-core/src/tool/browser.rs` | 1385 | no | Extract description and schema (`:27-39`, `:240-351`) to `browser_schema.rs`. Remainder about 1265 lines: size exemption, cohesion reason "one Firefox-bridge provider and its CLI transport", boundary `:162-230` and `:486-1373`, re-review trigger "next change to `FirefoxBridgeProvider` or to `run_bridge_cli`". Decision record written by phase 00 (G2, F35). | phase 07 |
| `crates/jcode-base/src/browser_detect.rs` | 628 | yes | Extract `:420-625` to `browser_detect/system_default.rs` and the Windows table to `executable.rs`; result about 420 lines, under 500. | phase 07 |
| `crates/jcode-base/src/provider/chatgpt_web_instance.rs` | 1403 | yes | Remove discovery `:90-166` and its tests; about 1230 lines remain. Its extraction decision belongs to phase 06, which changes the file for V3. | phase 06 |
| `crates/jcode-app-core/src/tool/bash.rs` | 1486 | no | Patch only, through phase 04's extraction. | phase 04 |
| `crates/jcode-app-core/src/server.rs` | 2192 | no | One-line patch, through phase 05. | phase 05 |
| `crates/jcode-base/src/lib.rs` | 244 | yes | Module line plus header tree entry. | phase 07 |
| `crates/jcode-base/src/browser.rs` | 2271 | no | FreeBSD cfg edits only (L07-14), no net lines; keeps its pin. | phase 07 (patch) |

## 11. Handoffs and completion gates

- W1 is done when L07-01 to L07-07 are merged and their checks pass on all three CI operating systems. L07-13 and L07-14 must also pass in the FreeBSD VM (D15).
- W2 is done when L07-08 and L07-09 pass.
- W3 is done when L07-10, L07-11 and L07-12 pass. It requires from phase 09 (R3) `ports::refresh`, which writes a record's listening ports, and `ports::holder`, which names the holder of a local port. It requires from phase 10 (U2) `jcode processes list` with `--json`, which L07-10's check reads. It requires from phase 06 (L06-09) `browser_process::attribute_crashpad` and `chrome_hardening_args` (K25).
- `milestone-graph.json` W3 `depends_on` includes V3 (README section 9.6), because L07-12 calls `browser_process.rs` from L06-09.
- Handoff to phase 04: the advisory call site. Phase 04's D3 residual result names hand-launched browsers' ports; the advisory does not repeat that.
- Handoff to phase 10: `/processes` and `jcode processes` show role `Browser`, label `managed-browser` and its CDP port; `docs/PROCESS_SUPERVISION.md` section.
- Handoff to phase 13: the FreeBSD VM run of the managed browser tests and the F-9 entry (sysctl, no crashpad, sandbox result, Chromium version), the REA manual check, the multi-user exposure residual, and the Windows renderer-sandbox result.
