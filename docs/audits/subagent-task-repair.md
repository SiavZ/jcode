# Subagent interaction comparison

Compared the fork with upstream Jcode `bcbc2f5fd9c85a60c6bf974fd1ad9d1742d08282` and the installed Claude Code 2.1.339 executable. Its SHA-256 is `0f3681c1426926c04e2f9355e13cf5770c77ab228842d1e6cb420c95aeda3614`.

Upstream already provides worker spawn, scoped messages, status, asynchronous waits, completion reports and cleanup through `swarm`. Its legacy `/subagent` command still invokes an unregistered `subagent` tool. The fork inherited that broken command. Upstream does not contain the fork's Claude Code runtime, background task dialog or swarm-session navigation additions.

The repair sends `/subagent` through the existing swarm lifecycle. `--continue <session>` sends a wake message to the existing worker. Agent activity is listed beneath the composer, independently of the pinned todo checklist. The Tasks dialog's `m` action prepares that command in the normal editor. Connected clients deliver the message directly, so the parent can keep working. Enter still opens a Jcode worker session; the existing return shortcut comes back to the parent. Spawn models, profiles and permissions retain the shared swarm policy.

The fork's Claude Code runtime previously reduced native subagents to shell-shaped background rows. Their output, stop action and task identity never reached the owning CLI. Native agents now have separate records, updated by the CLI's task events and nested assistant stream. The dialog shows their output and retains recent terminal results. Stop requests carry both task and run identity, validate against that session's current child and call `stop_task`. They do not cancel the parent or other agents. Controls use a weak child handle because the foreground turn holds the runtime's conversation-state mutex. Both daemon-backed and standalone clients use this path.

## REA evidence and limits

- `ev_b542035aba85bb370033483020093d43a5e3783dd3239e70f1147778e2c824e3` records a bounded static inspection of the installed artifact. Its schema text at byte 90358660 explicitly promises that one task's run IDs sort by plain string comparison in opening order. The tracker uses that contract to reject late events while accepting newer progress before the corresponding start event.
- `ev_8915a59fd333d185f1923db3f6a47971bb40b38fe8c58787aed0884ebee491fd` records an isolated SDK initialization and control probe. The CLI accepted `stop_task`; `get_task_output` was limited to shell or Monitor tasks. `send_task_message` returned `unsupported_request`. That probe used no inference prompt and no real credentials.
- Direct native-agent input is therefore not offered as a working SDK action. The native task page tells the user to ask the parent to message the named task through Claude Code's agent tools. Jcode-owned workers support the direct `m` action. A CLI that omits run identity can still display native tasks; direct stop fails closed and directs the user to the parent.

Static artifact text establishes the declared run contract, not execution of an agent. The SDK probe exercised control dispatch without creating a real model-backed child. Regression checks use a real subprocess speaking the recorded SDK shapes, a real Jcode daemon socket for manual spawn and continuation, and local/remote dialog tests. They do not prove every model follows a parent-mediated messaging request.
