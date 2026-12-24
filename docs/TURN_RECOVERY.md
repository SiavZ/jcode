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

## Parked waits

A turn the server started that hits a usage limit or an overload is parked: the
daemon waits and sends the request again. Code:
`crates/jcode-app-core/src/server/usage_limit_resume/`.

- A parked wait survives a daemon restart. On every attach the client either
  resumes the wait or is told how it ended.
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
- A headless worker's reload continuation is acknowledged when its turn is
  scheduled, not when the reminder is saved. If the daemon stops a second time
  in between, the continuation is lost. This ordering is older than this work
  and is not fixed yet.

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

## Second round of fixes: what changed again

These rules replace what the section above says about the same cases.

Turns that stop at a limit or an overload:

- A follow-up of Claude Code that a limit cuts still stays while the spent
  account's process runs a background task, because a move would end that task.
  It moves as soon as the task has ended: the spent account is asked once more,
  and if it refuses again before any tool ran, the follow-up goes on at once on
  another account with room.
- An Antigravity turn is parked when it fails before the agent got the prompt
  (start, sign-in, `session/new`, `session/load`, model change). Once the agent
  got the prompt it has it in its own conversation, so it is never sent again.
- A gateway worker turn that showed only text before the limit is parked. So is
  one whose limit follows a summary the gateway made of a long history. A tool,
  or a finished answer of the turn itself, still counts as work.
- When the last client's connection drops, the parked wait goes on at the reset
  time with no client attached, once. It waits for the next attach instead when
  the session's host answers tool approvals (T3 Code does), because gated calls
  would run unasked, and after a daemon restart, because the daemon then does
  not know whether the host answers them. A client that attaches while the wait
  runs is told that the server resumes the turn.

Stop and close:

- Stop ends the daemon's turn also when the ACP client was never shown that
  turn, or did not opt in to `turns`.
- `session/close` ends what the closing client started itself, and a wait or
  turn that no other client is attached to. A wait another client is attached
  to stays. This is the same whether or not the ACP bridge has the session
  loaded.
- The save at a disconnect holds up only its own session, not the list of all
  connections.

Accounts and models:

- The daemon keeps which account is spent, and until when, in
  `JCODE_HOME/account_exhaustion.json`. After a restart a session does not go
  back to that account before its reset.
- When another client unpins a model, each client is told the new route, also
  when the model stays the same and the event names no route. The pin leaves the
  screen.

Agents:

- The refusal of a message to a finished Claude Code agent names that agent's
  transcript file, when it exists, so the new agent can read the old one's
  context.
- When a second follow-up of Claude Code starts after the next prompt was sent
  and dies with its process, it is reported as not continued. Before, the first
  follow-up's good end hid it.
- After a Claude Code process died in the middle of a turn, a session that moves
  to another account starts a new session there with jcode's history. It no
  longer tries to resume the dead process's session, which belongs to the first
  account.
