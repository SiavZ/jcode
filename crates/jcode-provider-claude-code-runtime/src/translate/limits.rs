// Purpose: Convert CLI rate-limit observations into account windows and retry-aware stream errors.
// Invariants: Keep observation time and reset time distinct and identify the limited account.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/src/translate/limits.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-claude-code-runtime/src/translate/limits.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/session_turn.rs
// ├── crates/jcode-provider-claude-code-runtime/src/translate.rs
// ├── crates/jcode-provider-claude-code-runtime/src/translate/events.rs
// ├── crates/jcode-provider-claude-code-runtime/src/translate_tests.rs
// └── crates/jcode-provider-claude-code-runtime/src/turn.rs
use jcode_message_types::StreamEvent;
use jcode_provider_core::cli_usage::{CliAccountUsage, CliUsageWindow};
use serde_json::Value;

/// One rate-limit window (utilization 0..1, reset in unix seconds).
#[derive(Debug, Clone, Copy, PartialEq, Default, serde::Serialize)]
pub struct RateLimitWindow {
    pub utilization: Option<f64>,
    pub resets_at: Option<i64>,
}

/// Latest rate-limit state reported by `rate_limit_event`.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize)]
pub struct ClaudeCodeRateLimits {
    /// `allowed`, `allowed_warning` or `rejected`.
    pub status: String,
    /// Window that triggered this event (`five_hour`, `seven_day`, ...).
    pub rate_limit_type: Option<String>,
    pub utilization: Option<f64>,
    pub resets_at: Option<i64>,
    pub five_hour: Option<RateLimitWindow>,
    pub seven_day: Option<RateLimitWindow>,
    pub is_using_overage: bool,
    /// Unix seconds when this snapshot was observed.
    pub observed_at: i64,
}

impl ClaudeCodeRateLimits {
    pub fn is_rejected(&self) -> bool {
        self.status == "rejected" && !self.is_using_overage
    }

    /// Whether this rejection still binds a turn on `model` at `now`: its
    /// reset lies ahead and its window covers the model. A window of unknown
    /// reach never does, so a reused reset is one the CLI gave for this case.
    pub fn still_rejects(&self, model: &str, now: i64) -> bool {
        self.is_rejected()
            && self.resets_at.is_some_and(|at| at > now)
            && match self.rate_limit_type.as_deref() {
                Some("five_hour" | "seven_day") => true,
                Some("seven_day_opus") => runs_family(model, "opus"),
                Some("seven_day_sonnet") => runs_family(model, "sonnet"),
                _ => false,
            }
    }

    pub fn from_event(info: &Value, now: i64) -> Self {
        let window = |key: &str| {
            info.get("unifiedWindows")
                .and_then(|w| w.get(key))
                .map(|w| RateLimitWindow {
                    utilization: w.get("utilization").and_then(Value::as_f64),
                    resets_at: w.get("resetsAt").and_then(Value::as_i64),
                })
        };
        Self {
            status: info
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            rate_limit_type: info
                .get("rateLimitType")
                .and_then(Value::as_str)
                .map(str::to_owned),
            utilization: info.get("utilization").and_then(Value::as_f64),
            resets_at: info.get("resetsAt").and_then(Value::as_i64),
            five_hour: window("five_hour"),
            seven_day: window("seven_day"),
            is_using_overage: info
                .get("isUsingOverage")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            observed_at: now,
        }
    }

    /// The windows this event reported, for the daemon's account-usage
    /// report. `None` when it reported neither a window nor a rejection.
    pub fn account_usage(&self, label: String) -> Option<CliAccountUsage> {
        let rfc3339 = |secs: i64| {
            chrono::DateTime::from_timestamp(secs, 0)
                .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        };
        let mut windows: Vec<CliUsageWindow> = Vec::new();
        let mut push = |id: &str, window: RateLimitWindow| {
            let Some(utilization) = window.utilization else {
                return;
            };
            if windows.iter().any(|w| w.id == id) {
                return;
            }
            let (kind, label, mins) = match id {
                "five_hour" => ("session", "5h".to_string(), Some(300)),
                "seven_day" => ("weekly", "7d".to_string(), Some(10_080)),
                other => match window_label(Some(other)) {
                    "usage" => ("other", other.replace('_', " "), None),
                    known => ("other", known.to_string(), None),
                },
            };
            windows.push(CliUsageWindow {
                id: id.to_string(),
                kind: kind.to_string(),
                label,
                used_percent: (utilization.clamp(0.0, 1.0) * 1000.0).round() / 10.0,
                resets_at: window.resets_at.and_then(rfc3339),
                window_duration_mins: mins,
            });
        };
        for (id, window) in [("five_hour", self.five_hour), ("seven_day", self.seven_day)] {
            if let Some(window) = window {
                push(id, window);
            }
        }
        // The window that triggered the event, when `unifiedWindows` lacks it
        // (older CLIs, per-model limits).
        if let Some(id) = self.rate_limit_type.as_deref() {
            push(
                id,
                RateLimitWindow {
                    utilization: self.utilization,
                    resets_at: self.resets_at,
                },
            );
        }
        let exhausted = self.is_rejected();
        (exhausted || !windows.is_empty()).then(|| CliAccountUsage {
            instance_id: String::new(),
            provider: "anthropic".to_string(),
            label,
            // shortcut: stays set until the next event, even past the reset; the
            // resumed turn's event clears it.
            exhausted,
            checked_at: rfc3339(self.observed_at).unwrap_or_default(),
            windows,
        })
    }
}

/// Whether `model` (`claude-opus-5-6`, `opus[1m]`) names `family` as a whole word.
fn runs_family(model: &str, family: &str) -> bool {
    model
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|part| part == family)
}

/// Seconds until `resets_at`, at least 1.
fn secs_until(resets_at: Option<i64>, now: i64) -> Option<u64> {
    resets_at.map(|at| (at - now).max(1) as u64)
}

/// Human window label.
fn window_label(kind: Option<&str>) -> &'static str {
    match kind {
        Some("five_hour") => "5-hour",
        Some("seven_day") => "weekly",
        Some("seven_day_opus") => "weekly Opus",
        Some("seven_day_sonnet") => "weekly Sonnet",
        Some("overage") => "overage",
        _ => "usage",
    }
}

fn format_duration(secs: u64) -> String {
    let hours = secs / 3600;
    let minutes = (secs % 3600) / 60;
    if hours >= 24 {
        format!("{}d {}h", hours / 24, hours % 24)
    } else if hours > 0 {
        format!("{hours}h {minutes}m")
    } else {
        format!("{}m", minutes.max(1))
    }
}

/// Error event for a rejected rate limit. `account` names the login, e.g.
/// `Claude Code (claude-hiq)`, so a spent account is not read as an auth break.
pub fn rate_limit_error(limits: &ClaudeCodeRateLimits, now: i64, account: &str) -> StreamEvent {
    let retry = secs_until(limits.resets_at, now);
    let label = window_label(limits.rate_limit_type.as_deref());
    let resets_in = limits.resets_at.map(|at| at - now);
    let far = jcode_provider_core::usage_limit::is_far_usage_limit_reset(resets_in);
    // "out of usage" is the one wording the daemon resumes after without also
    // switching accounts, which "usage limit" and the marker both cause.
    let mut message = if far {
        format!("{account} {label} limit reached")
    } else {
        format!("{account} is out of usage ({label} window)")
    };
    if let Some(secs) = retry {
        message.push_str(&format!("; resets in {}", format_duration(secs)));
    }
    message.push('.');
    if far {
        message.push(' ');
        message.push_str(&jcode_provider_core::account_usage_limit_marker(
            limits.resets_at,
        ));
    }
    StreamEvent::Error {
        message,
        retry_after_secs: retry,
    }
}
