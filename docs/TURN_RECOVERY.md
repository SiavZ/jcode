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
- If a usage limit cuts a follow-up, it goes on at once on another Claude Code
  account when one has room. It stays on its account while that account's
  process still runs a background task, because a move would end that task. Once
  the task has ended the spent account is asked once more; if it refuses again
  before any tool ran, the follow-up goes on on another account with room.
  Otherwise it goes on after the limit resets. The reset time is kept when the
  CLI repeats the limit without a new event. Limits of a subagent or of an
  unknown window do not end the turn.
- After a daemon restart, a limited follow-up that ran no tool goes on at the
  next attach.
- A follow-up follows the same rules in a session with a swarm effort. The swarm
  reminder is added to user messages only, not to a wake.
- A follow-up that waited in the queue behind another turn follows the same
  rules.
- If the CLI child is replaced while a follow-up is pending, the work continues
  in the resumed Claude session, or in a new session that is given the
  conversation and told what was lost. A session that moves to another account
  always starts a new session there, also when the old process is already gone
  or a first start on the new account failed: the old process's session belongs
  to the first account. The stored session id names its account and login, so
  this also holds after a daemon restart. An id that names none, from an import
  or an earlier version, is still resumed.
- Another person's login that takes the label of a saved Claude account counts as
  another account, also when only the login changed. The email tells two logins
  apart, so the same person's new login keeps the session and a follow-up that
  waits. If one of the two has no saved email, only a refreshed token of the same
  login keeps them, and a new login starts a new session. An account with its own
  Claude Code home is not checked: Jcode does not know who is logged in there.
- A limited follow-up that waited through a daemon restart goes on in the same
  way when its session cannot be resumed, also when the model, the account or the
  agent profile changed meanwhile. The server first checks that the saved
  history still ends with it. That holds for one turn. A wake alone proves
  nothing, and neither does one of a conversation the user cleared or stopped.
- Another model on the same Claude Code account keeps the session and its process,
  also while that process holds a follow-up nobody has shown yet. Another account
  or provider starts a new session.
- After a changed model, effort or other launch setting, an outdated process is
  kept only for a turn that shows its follow-up and prompts nothing. A prompt
  that comes meanwhile runs with the new setting in the resumed session. The
  follow-up stays in that session, and a message sent while it is shown waits
  for the end of the turn.
- When a saved session attaches to a running follow-up, Jcode waits up to
  five seconds for it to finish before writing a new prompt. An exit before
  that write leaves the prompt pending. Once Jcode writes it, the same
  delivery checks apply regardless of how long the follow-up takes.
- When the process dies, the state of the follow-up decides, not whether a turn
  had already shown it. One that only talked goes on in its own session. One that
  used a tool or asked jcode for something, or may have, ends with one error, and
  no wake that is still queued starts it again. Nothing it still asked for is put
  to the user or run. The next prompt goes on in the same session.
- If the CLI dies with several follow-ups waiting, Jcode shows each completed
  result once, in order, before handling the interrupted one. It ignores control
  requests from the dead process.
- A follow-up goes on by itself once in a row. If its process dies again, that is
  reported and nothing goes on. A prompt of the user, or a follow-up that reaches
  its own end, starts the count again.
- A saved Claude Code session delivers the exact ordered rows admitted by
  Jcode. Adjacent messages, earlier attempts, native resume hints and timestamps
  alone never identify a new request. An automatic wake leaves pending user
  input alone. Context limits do not truncate the selected requests.
- Before saving new rows, Jcode records the batch and previously verified
  groups in `claude-unread`. Each group names the initiating connection, the
  row IDs, the branch and a fingerprint of the content and rendering. An
  incomplete append cannot qualify a group. Initialization leaves it pending.
  The live attempt claims the matching revision immediately before writing.
  It can rearm the group after a failed launch without a write, a confirmed
  quota refusal before output, or a queued-only exit with a clean drain.
  A partial write or a possible start leaves no automatic replay right.
- An unversioned record, even one containing a single request, cannot prove
  that an action is still owed. After an uncertain start or a failed check,
  earlier rows stay in context. Jcode shows a resend notice. A second failed
  launch can carry forward only the new and separately verified groups.
  An account change drops the native hint and preserves pending input.
- A follow-up whose origin cannot be proven is refused. So is a follow-up of a
  branch the user left by rewinding.
- A prompt that already ran is never sent again as new input. A fork, rewind,
  undo or Stop records the last retained message. Everything through it stays
  in context, even when the last row is a request with no reply. A fork leaves
  unread work with its parent. Replacing the transcript invalidates unread
  work in the same commit, including when a restart completes the commit.
- Stop during launch retires the admitted request even before the first stream
  event. A later group of newly queued messages still reaches the CLI together.
  A wake that has yet to collect a held reply remains distinct from user input.
- A tool result that Jcode saved cut, because it is over 512 KiB, keeps the
  session and its follow-up. Results are compared by their first 256 KiB.
- Without a follow-up, the same proof decides about a prompt whose CLI died. Any
  other prompt may have run. If nothing of it was shown, the next child is
  given it as context and told to check the current state and go on. If the CLI
  had asked for a tool, or the prompt cannot be passed on as context (an image, a
  slash command, a very long text), the exit is reported and nothing is sent.
- The CLI has 60 seconds to read and answer `initialize`. If it does not, the
  same session is launched up to two more times, but only while the turn has
  sent no input. If every launch fails before the first write, Jcode keeps
  the fresh requests for the next turn, even across a daemon restart. This
  also applies when the turn began with no unread requests. A non-retry
  Stop cancels the batch even after the final startup error. The server
  commits the last retained message and clears the proof together before
  reporting interruption. A retry leaves the pending batch available.
  An intentional submission with the same text is a separate request.
- A session execution lock excludes other sockets and offline writers. A
  stale turn or another viewer cannot close the current owner's work. Closing
  one shared attachment can withdraw its own pending group. The last close
  and worker Stop retire input, waits, queue entries and wakes. If persistence
  fails, close reports an error. Retry close to finish a pending retirement.
  An ACP client waits for a matching retirement receipt from the daemon.
- The CLI also has 60 seconds to read a prompt. If it stops reading, or the user
  stops the turn meanwhile, the process is ended, because half a line may be in
  its input. Such a prompt may have run, so the rule for a CLI that died applies.
- The same limit holds for every other line jcode writes to the CLI, such as a
  message the user sends during a turn or the result of a jcode tool. A Stop
  gives the CLI 3 more seconds to read it.

Code: `crates/jcode-provider-claude-code-runtime`. Tests use the fake CLI in
its `tests/fake_claude.py`.

## Wakes that find the session busy

A wake is a scheduled task, an applet press, a finished or stalled background
task, a swarm await result, a worker report, a message from another agent, a
coordinator's wake, task assignment or lane edit, a plan proposal or its
rejection. Code: `crates/jcode-app-core/src/server/background_wake.rs`.

- A wake that finds the session briefly held, for example by the model list of a
  client that is attaching, runs when the holder lets go. It does not wait for
  the next prompt. The same holds for a message that is already queued.
- A wake that finds a turn running joins that turn, or runs after it.
- A wake that had to wait looks the same in the chat as one that ran at once.
- A message from the phone or the relay follows the same rules. If the running
  turn ends without reading it, it gets a turn of its own, also when the client
  has left and the daemon has unloaded the session in the meantime.
- Plan updates, approvals, file-change notices and messages sent as an
  interrupt start no turn. The session reads them in its next turn.
- A short attach does not lock the session. A client that leaves at once does
  not keep the next one out.

## Queued messages

A message the daemon queues for a busy or parked session (a background
completion, a peer or swarm message, a system note, a phone or relay prompt) is
first written to `pending-soft-interrupts/<session>.json` and synced to the
disk. It gets a delivery id there, which is also its id in the transcript. The
copy goes away once the transcript that holds that id is synced to the disk, or
when a person cancels the message or rewinds past it, also after its delivery. A
copy that could not be removed is removed with the next save that delivers a
message or with a rewind. A full rewrite of a transcript that holds such an id is
synced too. Code: `crates/jcode-base/src/soft_interrupt_store.rs` and
`crates/jcode-app-core/src/agent/interrupts/commit.rs`.

- If the transcript cannot be saved, the turn ends with an error before the model
  gets the message, and the message is queued again. The same holds for the
  message a wake, phone or queued relay turn starts with. The daemon tries the
  disk again after 2 seconds, then with growing pauses of at most 5 minutes, and
  runs the message when a save works. A failed save is never read as an account
  limit, whatever the system calls it ("Disk quota exceeded"). A relay prompt that
  found the session idle never waited: its sender is told that it failed.
- A spawned swarm worker whose queued message still waits this way is not idle.
  The sweep that closes idle workers leaves it until the message ran.
- If the session moved to another machine during the turn, nothing is saved here
  and the message stays queued on this machine. A move does not take queued
  messages along. The agent is told on arrival how many stayed, and they run once
  the session is back and attached here.
- If the transcript is saved and only the folding of its journal into the
  snapshot fails, the save counts and the turn goes on.
- The retry of a phone or relay prompt is still the same prompt. It does not end
  an app's responsibility for approvals a second time. If it meets a usage limit,
  it waits as a parked turn and is no longer queued.
- After a daemon stop, a kill or a power loss, the next attach, worker revival or
  startup recovery of a headless worker queues what the file holds, except
  messages whose delivery id the transcript already has. So a message runs once,
  also next to another one with the same text. It still waits for a parked turn
  to end. Entries of an older version have no id: their text, files and time are
  compared.
- A message that arrives while a session is being attached is queued for the
  agent that is being attached.
- A phone or relay prompt restored this way gets a turn of its own. No client
  will send it again.
- A background task that finishes while the daemon reloads wakes its session
  once, whether the queue, the reload record or both hold the result, and
  whichever way the client attaches. The result leaves the reload record only
  after the queue file has it. If the record cannot be rewritten then, the wake
  still starts, and the next attach drops the repeat by its delivery id. If a
  turn is running, that turn reads the result after its next tool call. A queued
  stall notice does not count as the result.
- Only the transcript shows that such a wake ran, and a rewind can remove it from
  there. So a rewind first ends the wakes that ran in the reload record. If that
  record cannot be saved, the rewind is refused and the client is told why.
- An older gateway joins queued messages into one transcript entry, which has the
  id of only one of them. The result of a task is then known by its text.
- The old daemon records a task as soon as it ends during the reload's wait, and
  leaves the wake to the next daemon, because the reload would cut that turn off.
  If the record cannot take the task, the old daemon wakes. It also wakes a
  headless worker, which no client attaches to. The next daemon continues the
  worker's turn if the reload cut it off. If the old daemon posts the result to a
  closed T3 thread, the record gives up the wake before the post, and gets it
  back if the post failed.
- In external wake mode the host's answer names no wake, so a second request
  would be a second turn. The record therefore gives up the wake before the host
  is asked, and nothing is asked while that cannot be saved. If no client could
  be reached, the record gets the wake back.
- A Claude Code wake cannot run after a restart, because the Claude Code process
  that held its output is gone. The next attached client reads one notice that
  the result was not read. The entry stays on disk until a client got it.
- Claude Code reserves a keyed steer in the session queue before writing it.
  The same ID can be recognized across reconnects. A confirmed withdrawal or
  a clean queued exit before a tool boundary lets the queue deliver it.
  An unknown start stays inert. A steer without an ID waits for normal
  admission. Idle pickup is acknowledged after the transcript save.
- A message sent into a running ambient cycle is kept in the ambient directives
  until the cycle's transcript holds it. If the cycle ends or is killed first,
  the next cycle gets it.

## Parked waits

A turn the server started that hits a usage limit or an overload is parked: the
daemon waits and sends the request again. Code:
`crates/jcode-app-core/src/server/usage_limit_resume/`.

What is parked:

- A turn that did work which no saved message tells of is never parked. It ends
  at once with its error. Such work is a command a Cursor turn ran through
  Jcode, a generated image, hosted code execution or ChatGPT web sandbox use.
  Gemini thoughts and tool search are not work.
- Jcode keeps this call by call (`crates/jcode-app-core/src/agent/open_work.rs`).
  A call is open until its result is saved, and an image or hosted work until
  the answer that holds it is saved. So a Claude Code turn whose Jcode tools all
  have a saved result is parked, and so is a turn that fails after its image was
  saved. The calls of a Claude Code subagent close with the result of the agent.
- A tool of Claude Code itself that was cut off does not stop the running daemon
  from going on, because Claude Code's own session continues from there.
- The record of a wait names the calls that were open, that tool included. After
  a restart a headless worker goes on when none was open. With an open call its
  request is not sent again and the worker ends with the error. The record of an
  older version says only that a tool ran. Such a worker goes on only from a
  saved tool result.
- The rule is stricter for a session that a client attaches to. After a restart,
  or once the session was unloaded, a parked turn that ran any tool is not sent
  again and the user sees the error instead. A Claude Code or Cursor request that
  only failed ran none, although its error text says that work was done.
- An agent that runs its own tools and does not report them is marked from the
  start, because Jcode cannot see what it did.
- An Antigravity turn is parked when it fails before the agent got the prompt
  (start, sign-in, opening the session, model change). When the agent refused
  the model change, it stays open and the turn goes on in its conversation.
  After that the prompt is in the agent's own conversation, so it is never sent
  again.
- A gateway worker turn that was refused before any work, or that showed only
  text, is parked like a local one. So is one whose limit follows a summary the
  gateway made of a long history. A tool or a finished answer of the turn itself
  counts as work. A gateway from before 16 December 2026 does not say which
  request is the turn's own, so there every finished answer counts as work, a
  summary too. If the outcome is unknown, or if the gateway says it must not be
  replayed, the turn is never parked.
- An outcome nobody may resend carries no retry time.
- If the disk takes no record of a wait, the daemon keeps the wait in memory and
  the client is told so. It tries the disk again after 2 seconds, then with
  growing pauses of at most 5 minutes. The request is not sent before the record
  is saved, because a restart could then send it a second time.

How a wait ends:

- When the last client's connection drops, the wait goes on, and its request is
  sent once at the reset with no client attached. A client that attaches
  meanwhile is told that the server resumes the turn.
- It stays parked while the app that answers the session's tool approvals is
  away and did not leave the session full access, because the gated calls would
  only be refused. It goes on once that app routes approvals again or a person
  sends a prompt. A client that only attaches does not take it up. This also
  holds after a daemon restart, and when the daemon is killed while it unloads
  the session. The daemon does not unload the session while the wait is only in
  memory.
- After a restart the daemon itself resumes the waits of sessions that no such
  app is responsible for, or whose app left full access. It does so once and
  unloads the session afterwards. A session from before Jcode noted these apps
  (`approval-hosts.since`) may have had one, so its wait stays until a client
  attaches. A request that was already sent is not sent again.
- A client that looks in on a retry that runs unattended does not end it by
  leaving. If that client answers approvals and did not leave full access, it
  does.
- A parked wait survives a daemon restart. A turn that the daemon restored is
  not offered again to a client that attaches later. A turn the daemon refused
  to restore stays on offer.
- Stop, `/clear` and a new prompt end it. Stop also ends a turn the ACP client
  was never shown.
- `session/close` ends what the closing client started itself, and a wait or
  turn no other client is attached to, whether or not the ACP bridge has the
  session loaded. Like Stop, it also ends the continuation of an interrupted
  turn, also one that nothing has started yet. This holds when no daemon runs at
  that moment, and when the bridge is just attaching to the next daemon. A wait
  or a continuation another client is attached to stays. A close that a running
  daemon did not carry out ends no continuation.
- A close with no other client attached also drops the input that still waits in
  the queue, such as a wake or a phone prompt the disk refused. A task that ended
  during a reload is still shown at the next attach, but starts no turn.
- Stopping a swarm worker ends its continuation, its queued input and those wakes
  in the same way.

## Daemon stop and reload

Code: `crates/jcode-app-core/src/server/reload_*.rs`.

- A turn that a daemon SIGTERM cut can be continued by its client after the
  restart. The daemon itself continues a headless worker.
- A prompt the stop cut is never run again by itself, and a prompt or turn that
  did not run is never reported as finished.
- Before a reload is announced, the daemon runs the new build once. If that
  build does not run, the daemon refuses the reload, tells its clients why and
  goes on. No client waits for a restart and no turn is cut.
- Once the client sends something else, the stopped turn is retired for good. A
  turn that another message replaced is never continued.

Each interrupted turn has one continuation
(`crates/jcode-app-core/src/server/reload_recovery_turns.rs`):

- It stays owed until its reminder is saved, for a headless worker and for an
  attached client alike. A daemon stop before that offers it again, also when
  the turn was a retry after a limit. A stop between the save and the mark can
  repeat the reminder, but no model was asked yet.
- Each interrupted turn has its own continuation text, ending in
  `(Interrupted turn <cut>.<stop>)`. `<cut>` stays the same when the continuation
  is itself interrupted. Text for an older cut runs nothing. A turn that was
  interrupted without a clean stop, such as a killed daemon, has no such ending.
- Once a continuation ran to its end or the user stopped it, no client can run it
  again, also not with the terminal's retry text in front. After a failure the
  same client text without the retry text is refused and the retry runs. The next
  daemon keeps that knowledge for one more start. For a session that was closed
  it is kept until a later turn has saved its input, because until then the
  transcript still ends in the interrupted turn.
- Other hidden text that a client joined to a refused continuation still runs.
- A client that attaches while another one runs the continuation, or after it
  ran, is told so (`accepted`). The ACP bridge then reports the end of that turn;
  the terminal and the harness API do nothing.
- A turn the daemon started itself is marked (`automatic`), so the ACP bridge
  does not report its end as the end of the user's prompt.
- The terminal's stall watchdog says that it will send the turn again
  (`retry` on `cancel`). Every other stop ends the work.

## ACP turn reports and tool approvals

Code: `src/cli/acp/`.

- The daemon reports over ACP when each of its turns runs, waits and ends. The
  extensions are used only after the client's `initialize` reply lists them.
- A tool approval waits as long as its turn runs. Time spent waiting for a
  person does not count toward a tool's foreground budget.
- A tool whose approval was asked and never answered does not run.
- The app that routes a session's approvals (T3 Code, an editor) is responsible
  for them, also after it left. Jcode notes this on disk with the access the app
  last declared (`approval-hosts/` in the Jcode folder), and each approval that
  is open (`lost-approvals/`). An attach that fails, or a client that never
  routes, changes no note.
- While no app routes them, a turn the daemon starts itself (wake, schedule,
  retry) has its gated calls refused, unless the app last declared full access
  and left no approval open. With full access it runs as if there had been no
  app. This is the same in the running daemon and after a restart, with and
  without other clients, and when the app is connected but turned its route off.
- The refusal lasts until the app routes approvals again (an editor does so with
  its next prompt) or a person sends a new message while no app routes them. The
  message also ends the app's responsibility. A prompt a client sends by itself
  (loops, pokes, resends), which carries `typed: false`, does not count, and
  neither does a message that was queued or restored from before.
- Work that a refusal would use up is not started. A scheduled task stays
  queued, also one that starts a new session for this one, and a parked wait
  stays parked. Wakes run.
- A note that cannot be read or written refuses too, and the error names the
  file. The notes of a deleted session are removed at a daemon start.
- A client that will route approvals says so when it attaches. It is asked from
  that moment, also by a queued wake that starts before the attach is done. An
  older ACP bridge cannot say so: such a wake waits up to 25 seconds for its
  route. If the bridge says nothing, the gated call is refused, unless the last
  app left full access or a person sent a message since.
- An app that attaches while a Claude Code turn runs unasked is asked from that
  turn's next native call on. A call that already runs is not stopped. If Claude
  Code cannot be told to ask, the turn ends with an error and is not sent again.
- When several clients are attached and the newest one leaves, the next newest
  is asked.

## Route, account and model

- Workers, forks and unconfigured review and judge sessions inherit the
  effective transport, gateway, billing method, account and full model ID.
  This includes one-shot commands on a machine with a separate Codex login.
  A session or global role choice can override the default.
- A gateway selector such as `team:team:future-777` selects profile `team`
  and runtime model `team:future-777`. ACP reports a structured route ID so
  reapplying it preserves the full model across forks, workers and restarts.
- Workers inherit the parent's effective reasoning level unless an explicit
  request, agent definition or `agents.swarm_effort` sets it. Swarm mode
  supplies its root level. A parent using the CLI default passes no effort
  flag to its workers, including after a reset or restart. Only independent
  launches without a coordinator fall back to `low`.
- The active Claude Code pin or default takes precedence over an old route
  label, including when a busy parent can supply only a saved snapshot.
  A rejected switch keeps the previous account, model and held reply.
- A saved gateway session and its forks check the configured transport,
  endpoint including base path, profile and exact model before attachment.
  Renewal at the same destination remains valid. A removed, changed or
  unverifiable gateway requires an explicit choice. The transcript remains
  available. A confirmed Claude Code model keeps its entire `@` suffix.
- To repair an inactive local session, verify the profile address and run
  `jcode session reselect <session-id> <profile:model>`. Review the transport
  and destination fingerprint. Repeat the command with `--confirm <token>`.
  A changed destination or session invalidates the preview. An active owner
  must release the session before repair.

- An ACP session keeps its assigned account route across wakes, daemon restarts
  and catalog refreshes. Only a model change the user or client makes drops it;
  an effort change that switches the model drops it too.
- The ACP bridge applies the daemon's model and effort reports in the order
  they were sent, also while the client does not read. Old reports that arrive
  after a change are ignored. A late reply to an effort change is applied, and a
  late refusal takes the effort back.
- OpenRouter's report of `vendor/m` keeps the route that pins `vendor/m` to an
  upstream.
- When a Claude Code account hits its usage limit before the turn used any tool,
  another account may take the turn, also when the request itself is refused.
  Once a tool has started, even without a result, the turn stays where it is.
- Such a failover does not change the assigned account. Clients are told the
  assigned one, and the session goes back to it after its reset once the
  backup's process holds no background work. Only a refusal marks an account as
  spent, not the search for one with room. Which account is spent, and until
  when, is kept in `JCODE_HOME/account_exhaustion.json`, so a daemon restart
  does not send a session back early. All Jcode processes of that folder share
  the file and only its owner can read it. A removed account leaves it. If the
  file is damaged, its backup counts, or else no account is taken as spent until
  the next limit says so.
- When another client unpins a model, every client is told the new route, also
  when the model stays the same.
- The terminal follows the same rule for the turns it runs itself, for every
  subscription with another account ready. A Claude Code turn moves only to
  another Claude Code account. It waits for the reset only when no
  account is ready. It then runs the turn before anything queued behind it, and
  not at all if another turn has answered in the meantime.
- A turn that the terminal sent to the daemon and that already showed output
  goes on from its last saved step after a limit. The prompt is not sent again.
- A Claude Code subagent with no model named runs on the session's model. That
  includes the Explore agent, which the CLI would run on Opus under a larger
  model. A model the Claude Code instance sets for its own subagents still wins.
  An instance's own `--settings` replace Jcode's, so Jcode adds only these
  defaults to what the running CLI holds, unless those settings name them. The
  file is not changed.
- In T3 Code sessions, native Claude Code agents run in the foreground. The
  switch is not passed on to daemons the session spawns.
- Claude Code is refused when it sends a message to its own finished agent,
  because that resumes the agent in the background. It starts a new agent
  instead. The refusal names the finished agent's transcript file when it
  exists, so that the new one can read it. Messages to running agents and to
  peers are allowed.

## Daemon start and stalled sessions

- A client does not spawn a second server while the daemon lock is held or
  while an earlier start is unfinished; it waits for that start. Code:
  `crates/jcode-app-core/src/server/socket_start.rs`.
- Session and ambient file reads that stall (for example on a slow disk) run
  off the daemon's main tasks, so one stalled session does not block the
  others.
- Each session has its own file history lock. A session whose agent is stuck
  when its client leaves is finished without the server-wide connections lock.
  The save at a disconnect holds up only the next attach of the same session.
- A client that comes back at once waits up to five seconds for the runtime of
  its old connection to go and for that close to be saved, instead of being
  refused. A scheduled task that needs the session waits the same way. Code:
  `crates/jcode-app-core/src/server/session_vacancy.rs`.
- An attach that is refused gets the reason before its connection closes.

## Known limits

- Jcode does not know that a host answered a session's approvals if that host
  last connected to a version before `approval-hosts/` existed, because nothing
  was written then. The next connection of the host sets it right.
- An ACP bridge from before 1 December 2026 never says whether it answers
  approvals, and its attach looks the same as that of the first bridges that do.
  Gated calls of turns the daemon starts are refused there, and a parked wait
  stays, until a person sends a message or the bridge is restarted.
- A turn whose outcome Jcode cannot see (unreported tools, an unknown gateway
  outcome) stops at a limit even if it did nothing. Sending it again could run
  a tool twice.
- A daemon that stops while the disk still takes no record of a parked wait
  loses that wait. The client was told so when the wait began, and a new message
  continues the session.
- In external wake mode, a kill after the reload record gave up a wake and before
  the host was asked costs the automatic turn. Asking again could run it twice.
  The next attach still shows the result.
