# Account routing priorities

These behaviors describe the local router. Serverless uses a tenant-vault
transport and is not yet functionally identical. See
[the serverless parity audit](audits/SERVERLESS_ROUTING_PARITY_2026_12_05.md)
for shared policy coverage, remaining gaps and rollout requirements.

Fresh sessions select a ready account from the highest available priority tier in
the automatic account pool. A saved default model is preferred on that account
when supported. It does not pin new sessions to the last-used login. Explicit
CLI/environment provider selections still take precedence, and existing sessions
keep their current account.

Lower numeric values have higher priority. Account rows communicate priority
through dimming only, without numeric badges. Accounts in the same tier keep their pool order. Failover
cycles within a tier before considering lower-priority accounts. Exhausted or
unavailable accounts are skipped while a ready account exists.

A rejected login or a spent limit of one `[providers.<name>]` profile holds back
only that profile, for up to five minutes. Other profiles keep working, also
when they use the same gateway address. This holds for every profile type. An
`anthropic-compatible` profile does not hold back your own Claude API key either.
When Jcode is told of a new or renewed login, the next message to a held back
profile is sent again without that wait. Profile names are case-sensitive, so
`team` and `Team` are held back separately.

Sessions that are already open use the renewed key of their profile with the next
message, both for an inline `api_key` and for one from `env_file`. An open session
keeps the address it was opened with. If the profile moves, is renamed
or is removed, that session keeps the last key it used at the old address.
It no longer reads a file that may now belong to another profile. Select the
model on the new profile to use the new address.

An ACP fork or headless worker that inherits a gateway must use the parent’s
protocol and endpoint, including the base path. Jcode checks the selected
runtime against a digest saved with the route, even while the parent is busy.
The digest excludes the login. A missing digest, ambiguous URL or changed
destination blocks inheritance before the child can send a prompt. Select the
intended route explicitly to establish a new binding.

## Automatic defaults

### Manual account hot-swapping

In chat, press `Ctrl+Alt+J` for the next saved OAuth account or `Ctrl+Alt+K`
for the previous one. Cycling wraps at either end, traverses Claude accounts
then OpenAI accounts, and preserves your input draft. These shortcuts switch
immediately using the normal account-switch path. They skip API keys and
management actions such as add, replace, and remove. Remote sessions use only
the daemon-reported account inventory, never local credentials.

The header's active-account marker follows the daemon's confirmed session
credential, not the global preferred login or an unacknowledged request. A
same-provider account switch preserves the selected model. If a response is
still running, the switch waits until the session is idle. Repeated presses
continue from the latest requested account while that switch is pending.

### Plan-based priorities

The plan label is read from locally stored account metadata, without a network
request in the rendering or routing path:

- Claude: the saved `subscription_type`, populated by the profile fetch from
  `organization.organization_type`. Known Max rate-limit tiers distinguish 5x
  and 20x. An explicit `organization.subscription_type`, if provided, wins.
- OpenAI: `chatgpt_plan_type` in the saved ID token, falling back to the access token.

Known Claude Max and OpenAI Pro/ProMax plans default to P1. Standard subscriptions
and unknown plans default to P2. Known free plans and metered API keys default to
P3. These are routing heuristics, not price or remaining-credit estimates. Unknown
plan names are not treated as premium plans. A plan hint never authorizes billing.

Manual priority overrides take precedence over detected subscription metadata.
Resetting an account's priority to automatic removes only its override, not its
pool membership. Setting a priority never enrolls an account in automatic routing.

In `/account`, select a credential and press `[` for higher priority, `]` for
lower priority, or `Ctrl+R` to restore automatic plan-based priority. The picker
shows the plan when known and labels unknown plans explicitly. Normalized
brightness makes lower-priority identities subtly dimmer, never brighter than
their original colors, while
status dots and usage-limit colors keep their existing meaning.

A Claude login with `jcode login`, also a scripted one, asks the profile endpoint
first and saves the email and plan together with the new token. If the profile
fails or names no email, no email is saved. The email and plan that were saved
under that account name before are never taken over. A token refresh keeps both.

Missing Claude plan metadata is backfilled asynchronously through the normal
profile endpoint at startup. At most two requests run concurrently. Each account
is attempted no more than once per fifteen minutes per process, including failed
attempts, and no network request blocks startup routing or rendering.

Preferences are stored in `~/.jcode/account-pool.json`. Its optional `priorities`
object maps account keys such as `openai:openai-fox` or `openai-api` to zero-based
priority values. Older files without this object continue to load.

API keys remain manual unless explicitly added to the pool. Antigravity is also
manual by default. Exclusion takes precedence over membership if a file contains
conflicting entries. Accounts remain available for explicit manual selection.

## OpenAI API key monthly cap (optional)

If your OpenAI project key already has a monthly USD spending limit, its
Account router row can show `monthly cap: ~$12.35 left`. This estimates the
key's cap minus its reported costs since the start of the UTC month. Costs can
lag. This is **not** the organization's prepaid credit balance, a guarantee of
available funds, or a ChatGPT subscription quota. Check OpenAI Platform's
Billing overview for prepaid funds.

Keep your regular `OPENAI_API_KEY` configured as usual. To opt in, put these
settings in the local `~/.config/jcode/openai-admin.env` file (owner-only,
mode `0600`). Environment variables with the same names take precedence.

```dotenv
JCODE_OPENAI_API_KEY_ID=key_...
OPENAI_PROJECT_ID=proj_...
OPENAI_ADMIN_API_KEY=<admin credential>
```

Use the project's key **ID**, not its secret, on the first line. The admin
credential is privileged. Keep it out of source control, router exports and
chat. It must be able to read project key metadata and organization costs.
Remove `JCODE_OPENAI_API_KEY_ID` to disable the feature.

The local TUI checks the key's ID and redacted value against your configured
key and refreshes about every five minutes while the row is eligible. It omits
the amount for unavailable or mismatched data, missing caps, SSH inventories,
and vault-only credentials. This does not add a key to the pool, change a
limit, buy credits, or affect routing.
