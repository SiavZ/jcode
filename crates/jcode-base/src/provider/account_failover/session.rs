// Purpose: Store the session override and each provider's preferred home pin.
// Invariants: Forks copy the preference and pins into independent locks. Clearing a home affects just its provider.
// Outbound module/file tree:
// crates/jcode-base/src/provider/account_failover/session.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/account_failover/session.rs
// ├── crates/jcode-base/src/provider/account_failover.rs
// ├── crates/jcode-base/src/provider/account_selection.rs
// ├── crates/jcode-base/src/provider/fork.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/multi_provider.rs
// └── crates/jcode-base/src/provider/provider_impl.rs
use super::*;

/// Per-session (per `MultiProvider` instance) failover state.
#[derive(Default)]
pub(in crate::provider) struct SessionAccountFailover {
    /// Session toggle. `None` follows `[provider].same_provider_account_failover`.
    pub(in crate::provider) enabled: RwLock<Option<bool>>,
    /// Preferred pin to return to after an automatic move, per provider.
    pub(in crate::provider) home: RwLock<BTreeMap<AccountProviderKind, AccountPin>>,
}

impl SessionAccountFailover {
    /// Copy for a fork (a resumed session or helper keeps the same setting).
    pub(in crate::provider) fn copy(&self) -> Self {
        Self {
            enabled: RwLock::new(self.enabled()),
            home: RwLock::new(
                self.home
                    .read()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .clone(),
            ),
        }
    }

    pub(in crate::provider) fn enabled(&self) -> Option<bool> {
        *self
            .enabled
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(in crate::provider) fn set_enabled(&self, enabled: Option<bool>) {
        *self
            .enabled
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = enabled;
    }

    pub(in crate::provider) fn home(&self, kind: AccountProviderKind) -> Option<AccountPin> {
        self.home
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&kind)
            .cloned()
    }

    pub(in crate::provider) fn set_home(
        &self,
        kind: AccountProviderKind,
        home: Option<AccountPin>,
    ) {
        let mut map = self
            .home
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match home {
            Some(pin) => {
                map.insert(kind, pin);
            }
            None => {
                map.remove(&kind);
            }
        }
    }
}
