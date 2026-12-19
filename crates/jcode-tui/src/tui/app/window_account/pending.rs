// Purpose: Define the unanswered window account request that App stores as a field, with its scope and match rules.
// Invariants: A superseded request never confirms, and an overtaken request confirms only when the window shows what it asked for.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/window_account/pending.rs
// └── none
/// An account request sent to the server and not yet answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PendingAccountRequest {
    UseInWindow {
        family: String,
        label: String,
    },
    SetDefault {
        family: String,
        label: String,
    },
    Unpin {
        family: String,
    },
    Failover {
        enabled: Option<bool>,
    },
    /// A newer request of the same scope was already answered, so this
    /// one's answer is stale and must not change what the window shows.
    Superseded,
    /// The server moved the window on its own while this pin request was
    /// still unanswered. Its Done confirms only if the window now shows
    /// what it asked for, so a late answer never puts back a stale label.
    Overtaken(Box<PendingAccountRequest>),
}

impl PendingAccountRequest {
    /// Requests that override each other: the window pin (use/unpin) or the
    /// default, per family.
    pub(super) fn scope(&self) -> Option<(&str, bool)> {
        match self {
            Self::UseInWindow { family, .. } | Self::Unpin { family } => Some((family, true)),
            Self::SetDefault { family, .. } => Some((family, false)),
            Self::Overtaken(inner) => inner.scope(),
            _ => None,
        }
    }

    /// Whether `SessionAccountChanged` for `family` with this label/pin is
    /// the server applying this request. An overtaken request only claims
    /// an event without a reason, or with the reason the server attaches when
    /// it applies a pin request: any other reason marks a server-initiated
    /// move (failover, return home) whose explanation must stay visible.
    pub(super) fn produces(
        &self,
        family: &str,
        label: Option<&str>,
        pinned: bool,
        reason: Option<&str>,
    ) -> bool {
        match self {
            Self::UseInWindow {
                family: f,
                label: l,
            } => f == family && pinned && label == Some(l.as_str()),
            Self::Unpin { family: f } => f == family && !pinned,
            Self::SetDefault {
                family: f,
                label: l,
            } => f == family && !pinned && label == Some(l.as_str()),
            Self::Overtaken(inner) => {
                let applied = match label.filter(|_| pinned) {
                    Some(l) => format!("this window now uses {l}"),
                    None => "this window follows the default account".to_string(),
                };
                reason.is_none_or(|r| r.trim().is_empty() || r == applied)
                    && inner.produces(family, label, pinned, reason)
            }
            _ => false,
        }
    }
}
