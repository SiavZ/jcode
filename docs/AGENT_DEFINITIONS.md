# Agent definitions

An agent definition is a Markdown file with YAML frontmatter, compatible with
Claude Code's `.claude/agents/*.md`. The body is the persona. The swarm tool's
`spawn` action takes an optional `agent` name, and the new worker receives the
persona as a hidden message at the start of its transcript. The system prompt is
never replaced, so prompt caching stays stable.

```markdown
---
name: aidlc-architect-agent      # required: a-z, 0-9, '-', '_' (max 256 chars)
description: Solutions architect # required
---
You are a senior solutions architect ...
```

```text
swarm spawn label="design" agent="aidlc-architect-agent" prompt="Design the API"
```

## Where definitions live

First match by `name` wins:

1. `<project>/.jcode/agents/`
2. `<project>/.claude/agents/`
3. `~/.jcode/agents/`
4. `~/.claude/agents/`

Project directories are scanned from the session working directory up to the
project root, closest first. Scans are recursive and identity comes from `name`,
not the file name. A file without `name` is treated as documentation and
skipped silently. A missing `description`, an invalid `name` or bad YAML skips
the file with one warning. Unknown frontmatter keys are ignored.

The `agent` property in the swarm tool schema is a plain string. It describes
the user-level definitions only, because the tool schema is shared by every
session and cannot know which project a session works in. Project definitions
are looked up from the coordinator's working directory, never from the
`working_dir` the worker is sent to. An unknown name is an error that lists
the valid names.

## Identity

A worker spawned with a definition reports `agent_type` equal to the
definition's `name` in its hook payloads (see [HOOKS.md](HOOKS.md)). Without a
definition `agent_type` is the spawn label.

## Model, effort and tools

`model`, `effort`, `tools` and `disallowedTools` (also `disallowed-tools`) in a
definition are **operator configuration**: a person wrote the file, as with
Claude Code and Codex. The agent only picks *which* definition, so this does not
conflict with the rule that the swarm tool never lets an agent choose effort.

Order, highest first:

1. `[agents] force_swarm_defaults = true` (or `JCODE_SWARM_FORCE_DEFAULTS=1`):
   `swarm_model`, `swarm_effort` and your own tool policy always win, and the
   definition's `model`, `effort` and `tools` are ignored
2. the definition's `model`, `effort`, `tools`
3. `[agents] swarm_model` and `swarm_effort`
4. the coordinator's model and effective reasoning effort. Workers inherit
   the CLI default by omission. Only launches without a coordinator use `low` as a fallback.

The per-spawn `model` parameter still needs `swarm_model_selection` and the
allowlist, and loses to a definition's `model`. There is no per-spawn effort.

- `model`: a model id, `route:model` (for example `openai-api:gpt-5.5`), or
  `inherit` to use the coordinator's model even when `swarm_model` pins another.
  The worker runs exactly that model, on that route if one is named, or the
  spawn fails with the reason. `claude-opus-5` never becomes `claude-opus-5-6`.
  A release date, a vendor prefix or `[1m]` may be left out. For Claude Code
  write `claude-code:<model>`. An account in front of the model, as in
  `claude-code:work:claude-opus-5`, is refused. Choose the account separately.
  Inherited model IDs keep their provider and any `@` suffix. Jcode checks
  the worker's active model, account and route before creating the session.
  A missing parent snapshot, removed gateway or unavailable billing method
  stops the spawn. A pinned OAuth request never falls back to API billing.
- `effort`: `none`, `minimal`, `low`, `medium`, `high`, `xhigh` or `max`. An
  unknown value is logged and ignored.
- `tools` narrows the worker to those tools and `disallowedTools` removes some.
  The result is the global tool policy intersected with `tools`, minus
  `disallowedTools`, minus the worker block list. It never widens anything.
  Tool names use Claude's vocabulary (`Read`, `Write`, `Edit`, `Bash`, `Grep`,
  `Glob`, `WebFetch`, `WebSearch`, `Task`, `TodoWrite`) and map onto jcode tools.
  A command-constrained allowlist entry such as `Bash(git push *)` grants
  nothing because Jcode cannot enforce that command pattern. In a denylist it
  removes the whole tool. Unknown names grant nothing; an empty allowlist stays
  empty. Edit/write denials also remove patch tools that can perform the same action.
- Tools are enforced and persisted for headless, inline and headed workers before
  the worker becomes available. Resuming a worker retains its restrictions.

## Trust

Project definitions, including those in a project's `.claude/agents`, apply
their `model`, `effort` and `tools` only when the `agents` scope of the
[project trust](PROJECT_TRUST.md) store holds the exact digest of those policy
fields. Otherwise the worker gets the persona only, with operator defaults, and
one log line says so. Review with `jcode trust show` and approve with
`jcode trust grant --scope agents`. The digest covers each definition's name,
`model`, `effort`, `tools` and `disallowedTools` and not the persona text, which
is prompt-only like skills and `AGENTS.md`. Editing the policy needs approval
again, editing the persona does not. User-level definitions need no trust.

## Existing session profiles

Body-only profiles and profiles without definition frontmatter retain their
existing `.jcode/agents/<name>.md` lookup, persona bounds and tool narrowing.
A valid named definition takes precedence; project model and effort changes
still require the exact `agents` approval above.

A child also inherits its coordinator's complete current tool-name ceiling,
including SDK filters and immutable grants, even when it has no definition.
All allowlists intersect, all denials remain, and the restriction persists on
resume. `None` means inheritance; an explicit empty list grants no tools.
Command-constrained entries are never promoted to unrestricted tool grants.
The existing sandbox and per-tool argument/path validation continue to apply.
