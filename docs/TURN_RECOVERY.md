# Turn recovery

What Jcode does with a turn that a usage limit, a daemon stop, a client leaving
or a replaced Claude Code child interrupts. One rule sits above the others: a
prompt and a tool call run at most once. When Jcode cannot prove that
continuing is safe, it stops and shows the error. It does not guess.

Added in December 2026. The ACP side of these rules is in
[`acp-jcode-extension.md`](acp-jcode-extension.md).

## Claude Code follow-ups

Claude Code can start a turn of its own, for example when a background task
finishes. Jcode calls this a follow-up.

- A follow-up ends when its own turn ends, not when another turn does.
- If a usage limit cuts a follow-up, Jcode continues it after the limit resets.
  The reset time is kept when the CLI repeats the limit without a new event.
  Limits of a subagent or of an unknown window do not end the turn.
- If the CLI child is replaced while a follow-up is pending, the work continues
  in the resumed Claude session, or in a new session that is given the
  conversation and told what was lost.
- A follow-up whose origin cannot be proven is refused. So is a follow-up of a
  branch the user left by rewinding.
- A prompt that already ran is never sent again as new input.

Code: `crates/jcode-provider-claude-code-runtime`. Tests use the fake CLI in
its `tests/fake_claude.py`.

## Wakes that find the session busy

A wake is a scheduled task, an applet press, a finished or stalled background
task, a swarm await result, a worker report, a message from another agent, a
coordinator's wake, task assignment or lane edit, a plan proposal or its
rejection. Code: `crates/jcode-app-core/src/server/background_wake.rs`.

- A wake that finds the session briefly held, for example by a client that is
  attaching, runs when the holder lets go. It does not wait for the next prompt.
- A wake that finds a turn running joins that turn, or runs after it.
- A wake that had to wait looks the same in the chat as one that ran at once.
- A message from the phone or the relay follows the same rules. If the running
  turn ends without reading it, it gets a turn of its own. A message an ambient
  cycle did not read is kept for the next cycle.
- Plan updates, approvals, file-change notices and messages sent as an
  interrupt start no turn. The session reads them in its next turn.
- A short attach does not lock the session. A client that leaves at once does
  not keep the next one out.

## Parked waits

A turn the server started that hits a usage limit or an overload is parked: the
daemon waits and sends the request again. Code:
`crates/jcode-app-core/src/server/usage_limit_resume/`.

- A parked wait survives a daemon restart. On every attach the client either
  resumes the wait or is told how it ended.
- A parked turn that the daemon restored is not offered again to a client that
  attaches later. A turn the daemon refused to restore stays on offer.
- A turn that already did work (a tool call or visible output) is marked. A
  marked turn is never sent again; the user sees the error instead.
- An agent that runs its own tools and does not report them is marked from the
  start, because Jcode cannot see what it did.
- A hosted gateway turn whose outcome is unknown, or that the gateway says must
  not be replayed, is never parked. Cost: a harmless gateway worker turn that
  hits a limit stops instead of waiting, because the two cases look the same.
- A new prompt, Stop, or the client closing ends the wait.

## Daemon stop and reload

Code: `crates/jcode-app-core/src/server/reload_*.rs`.

- A turn that a daemon SIGTERM cut can be continued by its client after the
  restart.
- A prompt the stop cut is never run again by itself, and a prompt or turn that
  did not run is never reported as finished.
- Once the client sends something else, the stopped turn is retired for good. A
  turn that another message replaced is never continued.

## ACP turn reports and tool approvals

Code: `src/cli/acp/`.

- The daemon reports over ACP when each of its turns runs, waits and ends. The
  extensions are used only after the client's `initialize` reply lists them.
- A tool approval waits as long as its turn runs.
- A tool whose approval was asked and never answered does not run. If the
  approving client left with an approval open, the session refuses gated calls
  until a client routes it again or a user sends a prompt. A turn the daemon
  starts itself (wake, schedule, retry) does not lift the refusal.

## Route, account and model

- An ACP session keeps its assigned account route across wakes, daemon restarts
  and catalog refreshes. Only a model change the user or client makes drops it;
  an effort change that switches the model drops it too. Old model reports that
  arrive after a change are ignored.
- When a Claude Code account hits its usage limit before the turn used any tool,
  another account may take the turn, also when the request itself is refused.
  Once a tool has started, even without a result, the turn stays where it is.
- The terminal follows the same rule for the turns it runs itself, for every
  subscription with another account ready. A Claude Code turn moves only to
  another Claude Code account. It waits for the reset only when no
  account is ready. It then runs the turn before anything queued behind it, and
  not at all if another turn has answered in the meantime.
- A turn that the terminal sent to the daemon and that already showed output
  goes on from its last saved step after a limit. The prompt is not sent again.
- A Claude Code subagent with no model named runs on the session's model. A
  model the Claude Code instance sets for its own subagents still wins.
- In T3 Code sessions, native Claude Code agents run in the foreground. The
  switch is not passed on to daemons the session spawns.

## Daemon start and stalled files

- A client does not spawn a second server while the daemon lock is held or
  while an earlier start is unfinished; it waits for that start. Code:
  `crates/jcode-app-core/src/server/socket_start.rs`.
- Session and ambient file reads that stall (for example on a slow disk) run
  off the daemon's main tasks, so one stalled session does not block the
  others.

## Known limits

- The final error of a gateway turn that was retried once can still carry a
  retry time. Nothing uses it.
- ChatGPT web sandbox tools are not covered by the parked-wait mark.

## One continuation per interrupted turn

Code: `crates/jcode-app-core/src/server/reload_recovery_turns.rs`. A second daemon
stop no longer loses a headless worker's continuation.

- A continuation stays owed until its reminder is saved, for a headless worker
  and for an attached client alike. A daemon stop before that offers it again; a
  stop between the save and the mark can repeat the reminder, but no model was
  asked yet.
- Each interrupted turn has its own continuation text, ending in
  `(Interrupted turn <cut>.<stop>)`. `<cut>` stays the same when the continuation
  is itself interrupted. Text for an older cut runs nothing. A turn that was
  interrupted without a clean stop, such as a killed daemon, has no such ending.
- Once a continuation ran to its end or the user stopped it, no client can run it
  again, also not with the terminal's retry text in front. After a failure the
  same client text without the retry text is refused and the retry runs. The next
  daemon keeps that knowledge for one more start.
- Other hidden text that a client joined to a refused continuation still runs.
- A client that attaches while another one runs the continuation, or after it
  ran, is told so (`accepted`). The ACP bridge then reports the end of that turn;
  the terminal and the harness API do nothing.
- A turn the daemon started itself is marked (`automatic`), so the ACP bridge
  does not report its end as the end of the user's prompt.
- The terminal's stall watchdog says that it will send the turn again
  (`retry` on `cancel`). Every other stop ends the work.

## Queued messages and tool approvals

A message the daemon queues for a busy or parked session (a background
completion, a peer or swarm message, a system note, a phone prompt) is also
written to `pending-soft-interrupts/<session>.json` before it is queued. The
copy goes away once the saved transcript holds the message. After a daemon stop,
a kill included, the next attach or worker revival queues what the file holds,
except messages the transcript already has from after they were queued. So a
message runs once. It still waits for a parked turn to end.

- A Claude Code wake cannot run after a restart, because the Claude Code process
  that held its output is gone. The next attached client reads one notice that
  the result was not read. The entry stays on disk until a client got it.
- A steer from a client stays with that client, which sends it again. It is
  written only when the daemon closes the session. File activity notices are
  hints and are handled the same way.
- The file is not synced to the disk platter: it survives a killed process, not
  a power loss.

A tool approval whose client went away refuses that session's gated calls. Only
a new approval route or a prompt a person typed lifts the refusal. Prompts a
client sends by itself (loops, pokes, resends) carry `typed: false` and never
lift it. When several clients are attached and the newest one leaves, the next
newest is asked. Time spent waiting for a person does not count toward a tool's
foreground budget.

## Limits, accounts and clients: later changes

These rules replace what the sections above say about the same cases: the cost
of a harmless gateway worker turn, a client closing, the retry time of a
gateway turn, and ChatGPT web sandbox tools.

Turns that stop at a limit or an overload:

- A follow-up of Claude Code that a limit cuts goes on at once on another
  Claude Code account when one has room. It stays where it is while the spent
  account's process still runs a background task.
- After a daemon restart, a limited follow-up that ran no tool goes on at the
  next attach.
- An Antigravity turn whose stream opened is never sent again. The user sees
  the error.
- A gateway worker turn that was refused before any work is parked like a local
  one. If anything of the turn was shown, even only text, it is not sent again.
- An outcome nobody may resend carries no retry time.
- ChatGPT web sandbox use counts as work. Gemini thoughts and tool search do
  not.
- When the last client's connection drops, the parked wait stays. Nothing runs
  unattended; the next attach takes the wait up. Stop, `/clear`, a new prompt
  and `session/close` end it. `session/close` does so for a session the ACP
  bridge has not loaded too.

Accounts and models:

- A usage-limit failover does not change the assigned account. Clients are told
  the assigned one, and the session goes back to it after its reset once the
  backup's process holds no background work. A daemon restart forgets which
  account was spent, so the session can go back early and fail over once more.
- The ACP bridge applies the daemon's model and effort reports in the order
  they were sent, also while the client does not read. A late reply to an
  effort change is applied, and a late refusal takes the effort back.
- OpenRouter's report of `vendor/m` keeps the route that pins `vendor/m` to an
  upstream.

Agents and stalled sessions:

- Claude Code is refused when it sends a message to its own finished agent,
  because that resumes the agent in the background. It starts a new agent
  instead, which does not have the old one's context. Messages to running
  agents and to peers are allowed.
- Each session has its own file history lock. A session whose agent is stuck
  when its client leaves is finished without the server-wide connections lock.
