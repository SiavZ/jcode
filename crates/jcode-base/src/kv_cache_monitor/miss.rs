// Purpose: Format attributed cache misses, observed shortfalls and expected provider refreshes for clients.
// Invariants: Keep reason identifiers stable and avoid inferring eviction from unexplained partial reads.
// Outbound module/file tree:
// crates/jcode-base/src/kv_cache_monitor/miss.rs
// └── none
// Inbound consuming file tree:
// crates/jcode-base/src/kv_cache_monitor/miss.rs
// ├── crates/jcode-base/src/kv_cache_monitor.rs
// ├── crates/jcode-base/src/kv_cache_monitor/tests.rs
// ├── crates/jcode-base/src/kv_cache_monitor/tests/compaction.rs
// └── crates/jcode-base/src/kv_cache_monitor/tests/provider_tails.rs
use super::WireDiagnostics;

/// Why a request missed the cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissReason {
    ProviderSwitch,
    AccountSwitch,
    ModelSwitch,
    UpstreamSwitch,
    Expired,
    DailyRollover,
    SystemChanged,
    ToolsChanged,
    PrefixChanged,
    Compaction,
    ZeroRead,
    LowRead,
}

impl MissReason {
    /// Stable snake_case identifier used on the wire.
    pub fn id(self) -> &'static str {
        match self {
            Self::ProviderSwitch => "provider_switch",
            Self::AccountSwitch => "account_switch",
            Self::ModelSwitch => "model_switch",
            Self::UpstreamSwitch => "upstream_switch",
            Self::Expired => "expired",
            Self::DailyRollover => "daily_rollover",
            Self::SystemChanged => "system_changed",
            Self::ToolsChanged => "tools_changed",
            Self::PrefixChanged => "prefix_changed",
            Self::Compaction => "compaction",
            Self::ZeroRead => "zero_read",
            Self::LowRead => "low_read",
        }
    }

    /// Human-readable explanation.
    pub fn detail(self) -> &'static str {
        match self {
            Self::ProviderSwitch => "provider changed",
            Self::AccountSwitch => "account changed; prompt caches are per account",
            Self::ModelSwitch => "model changed",
            Self::UpstreamSwitch => "upstream provider changed",
            Self::Expired => "cache expired",
            Self::DailyRollover => {
                "provider resets its prompt cache at 00:00 UTC; not avoidable by the harness"
            }
            Self::SystemChanged => "system prompt changed mid-session",
            Self::ToolsChanged => "tool set changed mid-session",
            Self::PrefixChanged => "an earlier message was modified",
            Self::Compaction => "provider automatically compacted the context",
            Self::ZeroRead => "provider reported no cache read",
            Self::LowRead => "provider read only part of the cache",
        }
    }

    /// Whether the harness itself changed the cached prefix. These should
    /// essentially never happen and indicate a bug unless documented.
    pub fn harness_caused(self) -> bool {
        matches!(
            self,
            Self::SystemChanged | Self::ToolsChanged | Self::PrefixChanged
        )
    }
}

/// A classified cache miss for one completed request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KvCacheMiss {
    pub reason: MissReason,
    /// Checked system, tool and prior-message fingerprints are unchanged.
    /// This is evidence about the prefix, not proof of a provider-side cause.
    pub prefix_unchanged: bool,
    pub wire: WireDiagnostics,
    /// Tokens expected to be served from cache (previous reusable boundary).
    pub expected_tokens: u64,
    /// Tokens the provider reported as read from cache.
    pub read_tokens: u64,
    /// Estimated shortfall against the previous reusable prefix. A compaction
    /// changes that prefix, so this is not measured resent or avoidable input.
    pub missed_tokens: u64,
    /// Documented intentional invalidation that explains a harness-caused miss.
    pub documented_cause: Option<String>,
    /// Specific explanation (what changed, from what to what, timing).
    pub detail: String,
}

impl KvCacheMiss {
    /// One-line summary suitable for any client to display.
    pub fn message(&self) -> String {
        if self.reason == MissReason::Compaction {
            return format!(
                "KV cache refresh [provider_auto_compaction]: provider compacted the context; rebuilding cache is expected (previous reusable prefix ~{} tokens, cache read {}).",
                format_token_count(self.expected_tokens),
                format_token_count(self.read_tokens)
            );
        }
        let tokens = format_token_count(self.missed_tokens);
        let tags = self.wire.tags(self.prefix_unchanged);
        let usage = format!(
            "{} cached / {} expected tokens",
            format_token_count(self.read_tokens),
            format_token_count(self.expected_tokens)
        );
        let detail = if self.detail.is_empty() {
            self.reason.detail()
        } else {
            self.detail.as_str()
        };
        match (&self.documented_cause, self.reason.harness_caused()) {
            (Some(cause), _) => {
                format!("KV cache refresh [{cause}]: ~{tokens} tokens resent ({detail}).")
            }
            (None, true) => format!(
                "KV cache miss [{}]{tags}: {usage}: ~{tokens} tokens resent ({detail}). This is likely a harness bug.",
                self.reason.id()
            ),
            (None, false) => format!(
                "KV cache miss [{}]{tags}: {usage}: ~{tokens} tokens resent ({detail}).",
                self.reason.id()
            ),
        }
    }
}

/// Human-friendly token count: `987`, `4.12K`, `33.1K`, `336K`, `1.25M`.
pub fn format_token_count(value: u64) -> String {
    fn trim(text: String) -> String {
        if text.contains('.') {
            text.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            text
        }
    }
    let v = value as f64;
    if value >= 1_000_000 {
        format!("{}M", trim(format!("{:.2}", v / 1_000_000.0)))
    } else if value >= 100_000 {
        format!("{}K", (v / 1_000.0).round() as u64)
    } else if value >= 10_000 {
        format!("{}K", trim(format!("{:.1}", v / 1_000.0)))
    } else if value >= 1_000 {
        format!("{}K", trim(format!("{:.2}", v / 1_000.0)))
    } else {
        value.to_string()
    }
}

/// Compact duration for diagnostics: `45s`, `6m 2s`, `1h 5m`.
pub fn format_duration_secs(secs: u64) -> String {
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3_600 {
        let (m, s) = (secs / 60, secs % 60);
        if s == 0 {
            format!("{m}m")
        } else {
            format!("{m}m {s}s")
        }
    } else {
        let (h, m) = (secs / 3_600, (secs % 3_600) / 60);
        if m == 0 {
            format!("{h}h")
        } else {
            format!("{h}h {m}m")
        }
    }
}

fn or_unknown(value: Option<&str>) -> &str {
    value.filter(|v| !v.is_empty()).unwrap_or("default")
}

/// Inputs for a specific, human-readable explanation of one cache miss.
#[derive(Debug, Clone, Copy)]
pub struct MissContext<'a> {
    pub old_provider: &'a str,
    pub new_provider: &'a str,
    pub old_model: &'a str,
    pub new_model: &'a str,
    pub old_account: Option<&'a str>,
    pub new_account: Option<&'a str>,
    pub old_upstream: Option<&'a str>,
    pub new_upstream: Option<&'a str>,
    /// Seconds between the previous request completing and this one starting.
    pub idle_secs: Option<u64>,
    pub ttl_secs: Option<u64>,
    pub ttl_is_estimate: bool,
    pub expected_tokens: u64,
    pub read_tokens: u64,
    /// Index of the first previously sent message that changed, when known.
    pub first_changed_message: Option<usize>,
}

impl MissContext<'_> {
    fn timing(&self) -> String {
        let idle = self
            .idle_secs
            .map(|s| format!("{} after the previous call", format_duration_secs(s)));
        let ttl = self.ttl_secs.map(|t| {
            format!(
                "{}TTL {}",
                if self.ttl_is_estimate {
                    "estimated "
                } else {
                    ""
                },
                format_duration_secs(t)
            )
        });
        match (idle, ttl) {
            (Some(i), Some(t)) => format!("{i}, within {t}"),
            (Some(i), None) => i,
            (None, Some(t)) => t,
            (None, None) => String::new(),
        }
    }
}

/// Specific explanation for a classified miss: what changed, from what to
/// what, and the timing that rules other causes in or out.
pub fn describe_miss(reason: MissReason, ctx: &MissContext<'_>) -> String {
    let prefix = format_token_count(ctx.expected_tokens);
    let read = format_token_count(ctx.read_tokens);
    match reason {
        MissReason::ProviderSwitch => format!(
            "provider switched {} -> {}; caches are not shared across providers",
            ctx.old_provider, ctx.new_provider
        ),
        MissReason::AccountSwitch => format!(
            "account switched {} -> {} (e.g. failover after a rate limit); prompt caches are per account",
            or_unknown(ctx.old_account),
            or_unknown(ctx.new_account)
        ),
        MissReason::ModelSwitch => format!(
            "model switched {} -> {}; caches are per model",
            ctx.old_model, ctx.new_model
        ),
        MissReason::UpstreamSwitch => format!(
            "upstream route switched {} -> {}; cache lives on the previous upstream",
            or_unknown(ctx.old_upstream),
            or_unknown(ctx.new_upstream)
        ),
        MissReason::Expired => match (ctx.idle_secs, ctx.ttl_secs) {
            (Some(idle), Some(ttl)) => format!(
                "idle {} exceeded the {} cache TTL",
                format_duration_secs(idle),
                format_duration_secs(ttl)
            ),
            _ => "cache retention elapsed".to_string(),
        },
        MissReason::DailyRollover => {
            "provider resets its prompt cache at 00:00 UTC; not avoidable by the harness"
                .to_string()
        }
        MissReason::SystemChanged => "system prompt changed mid-session".to_string(),
        MissReason::ToolsChanged => "tool set changed mid-session".to_string(),
        MissReason::PrefixChanged => match ctx.first_changed_message {
            Some(index) => {
                format!("earlier message #{index} was modified, invalidating everything after it")
            }
            None => "an earlier message was modified".to_string(),
        },
        MissReason::Compaction => "provider automatically compacted the context".to_string(),
        MissReason::ZeroRead | MissReason::LowRead => {
            let timing = ctx.timing();
            let timing = if timing.is_empty() {
                String::new()
            } else {
                format!(" {timing}")
            };
            let same = if ctx.old_account.is_some() && ctx.new_account.is_some() {
                "provider, model, account"
            } else {
                "provider, model"
            };
            format!(
                "provider read {read} of the {prefix}-token prefix{timing}; no detected change to {same}, system prompt, tools or message prefix; cause unconfirmed (possible provider routing, eviction or cache-boundary differences)"
            )
        }
    }
}
