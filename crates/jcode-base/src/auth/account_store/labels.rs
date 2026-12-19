// Purpose: Allocate memorable labels, select active accounts and migrate legacy labels across account mutations.
// Invariants: Reserve existing names before migration, preserve survivor identities and update selection through the label mapping.
// Outbound module/file tree:
// crates/jcode-base/src/auth/account_store/labels.rs
// ├── crates/jcode-base/src/logging.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/account_store/labels.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/account_store/tests.rs
// ├── crates/jcode-base/src/auth/claude/accounts.rs
// ├── crates/jcode-base/src/auth/claude_native_selection.rs
// ├── crates/jcode-base/src/auth/claude_refresh_cas.rs
// ├── crates/jcode-base/src/auth/claude_replacement.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/codex/accounts.rs
// └── crates/jcode-base/src/auth/codex/credentials.rs
use anyhow::Result;
use std::collections::HashSet;

/// Memorable, provider-independent account names. Keeping this list fixed makes
/// labels stable across restarts and gives the same ordinal account the same
/// animal for every provider (for example `claude-otter` and `openai-otter`).
const ACCOUNT_ANIMALS: &[&str] = &[
    "otter", "fox", "panda", "wolf", "owl", "lynx", "badger", "raven", "tiger", "koala", "falcon",
    "gecko", "bison", "heron", "moose", "orca", "rabbit", "yak", "zebra", "beaver", "cougar",
    "dolphin", "ibis", "jaguar", "lemur", "marten", "newt", "quail", "seal", "wombat", "alpaca",
    "penguin",
];

pub fn canonical_account_label(prefix: &str, index: usize) -> String {
    let animal = index
        .checked_sub(1)
        .and_then(|index| ACCOUNT_ANIMALS.get(index).copied());
    match animal {
        Some(animal) => format!("{prefix}-{animal}"),
        // Extremely large account sets remain unique without making the common
        // case less friendly.
        None => format!("{prefix}-animal-{index}"),
    }
}

fn legacy_account_ordinal(prefix: &str, label: &str) -> Option<usize> {
    // Primary-account sentinels from before numbered/animal labels.
    if matches!(label, "default" | "main") {
        return Some(1);
    }
    let suffix = label.strip_prefix(prefix)?.strip_prefix('-')?;
    if suffix.is_empty() || !suffix.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    parse_account_ordinal(suffix).filter(|index| *index > 0)
}

fn account_ordinal(prefix: &str, label: &str) -> Option<usize> {
    let suffix = label.strip_prefix(prefix)?.strip_prefix('-')?;
    ACCOUNT_ANIMALS
        .iter()
        .position(|animal| *animal == suffix)
        .map(|index| index + 1)
        .or_else(|| parse_account_ordinal(suffix.strip_prefix("animal-")?))
        .or_else(|| legacy_account_ordinal(prefix, label))
}

// User-chosen labels and out-of-range suffixes are not numbered accounts.
fn parse_account_ordinal(suffix: &str) -> Option<usize> {
    match suffix.parse() {
        Ok(index) => Some(index),
        Err(error) => {
            crate::logging::debug(&format!(
                "Account label suffix is not a representable ordinal: {error}"
            ));
            None
        }
    }
}

pub fn next_account_label<'a>(prefix: &str, labels: impl IntoIterator<Item = &'a str>) -> String {
    let labels = labels.into_iter().collect::<HashSet<_>>();
    let highest = labels
        .iter()
        .filter_map(|label| account_ordinal(prefix, label))
        .max()
        .unwrap_or(0);
    let mut index = highest.checked_add(1).unwrap_or(1);
    loop {
        let candidate = canonical_account_label(prefix, index);
        if !labels.contains(candidate.as_str()) {
            return candidate;
        }
        index = index.checked_add(1).unwrap_or(1);
    }
}

pub fn login_target_label<T, F>(
    prefix: &str,
    requested: Option<&str>,
    active_label: Option<String>,
    accounts: &[T],
    label_of: F,
) -> String
where
    F: Fn(&T) -> &str + Copy,
{
    if let Some(requested) = requested
        .map(str::trim)
        .filter(|requested| !requested.is_empty())
    {
        if accounts
            .iter()
            .any(|account| label_of(account) == requested)
        {
            return requested.to_string();
        }
        return next_account_label(prefix, accounts.iter().map(label_of));
    }

    active_label
        .or_else(|| {
            accounts
                .first()
                .map(|account| label_of(account).to_string())
        })
        .unwrap_or_else(|| canonical_account_label(prefix, 1))
}

pub fn active_account_label<T, F>(
    override_label: Option<String>,
    stored_active_label: Option<String>,
    accounts: &[T],
    label_of: F,
) -> Option<String>
where
    F: Fn(&T) -> &str + Copy,
{
    override_label.or(stored_active_label).or_else(|| {
        accounts
            .first()
            .map(|account| label_of(account).to_string())
    })
}

/// Stored default account: the persisted active label if it still exists,
/// else the first account. Ignores the process-local runtime override, which
/// is reserved for one-shot CLI processes.
pub fn default_account_label<T, F>(
    stored_active_label: Option<&str>,
    accounts: &[T],
    label_of: F,
) -> Option<String>
where
    F: Fn(&T) -> &str + Copy,
{
    stored_active_label
        .and_then(|label| {
            accounts
                .iter()
                .find(|account| label_of(account) == label)
                .map(|account| label_of(account).to_string())
        })
        .or_else(|| {
            accounts
                .first()
                .map(|account| label_of(account).to_string())
        })
}

pub fn set_active_account<T, F>(
    label: &str,
    accounts: &[T],
    stored_active_label: &mut Option<String>,
    missing_message: &str,
    label_of: F,
) -> Result<()>
where
    F: Fn(&T) -> &str + Copy,
{
    if !accounts.iter().any(|account| label_of(account) == label) {
        anyhow::bail!(missing_message.replace("{}", label));
    }
    *stored_active_label = Some(label.to_string());
    Ok(())
}

pub fn upsert_account<T, FGet, FSet>(
    prefix: &str,
    accounts: &mut Vec<T>,
    stored_active_label: &mut Option<String>,
    account: T,
    label_of: FGet,
    set_label: FSet,
) -> String
where
    FGet: Fn(&T) -> &str + Copy,
    FSet: Fn(&mut T, String) + Copy,
{
    let requested_label = label_of(&account).to_string();
    if let Some(existing) = accounts
        .iter_mut()
        .find(|existing| label_of(existing) == requested_label)
    {
        *existing = account;
        return requested_label;
    }

    let label = next_account_label(prefix, accounts.iter().map(label_of));
    let mut account = account;
    set_label(&mut account, label.clone());
    accounts.push(account);

    if stored_active_label.is_none() || accounts.len() == 1 {
        *stored_active_label = Some(label.clone());
    }

    label
}

pub struct RelabelOutcome {
    pub changed: bool,
    pub canonical_override_label: Option<String>,
}

pub fn relabel_accounts<T, FGet, FSet>(
    prefix: &str,
    accounts: &mut [T],
    stored_active_label: &mut Option<String>,
    override_label: Option<String>,
    label_of: FGet,
    set_label: FSet,
) -> RelabelOutcome
where
    FGet: Fn(&T) -> &str + Copy,
    FSet: Fn(&mut T, String) + Copy,
{
    // Account labels are identities, not positions. Never renumber surviving
    // canonical (or user-named) accounts when an earlier account is removed.
    // Reserve every existing identity before migrating numeric legacy labels
    // and the old primary-account sentinels (default/main).
    let mut used = accounts
        .iter()
        .map(|account| label_of(account).to_string())
        .collect::<HashSet<_>>();
    let label_map = accounts
        .iter()
        .map(|account| {
            let original = label_of(account).to_string();
            let canonical = match legacy_account_ordinal(prefix, &original) {
                Some(index) => {
                    let candidate = canonical_account_label(prefix, index);
                    if used.contains(&candidate) {
                        next_account_label(prefix, used.iter().map(String::as_str))
                    } else {
                        candidate
                    }
                }
                None => original.clone(),
            };
            used.insert(canonical.clone());
            (original, canonical)
        })
        .collect::<Vec<_>>();
    let mut changed = false;

    for (account, (_, canonical_label)) in accounts.iter_mut().zip(label_map.iter()) {
        if label_of(account) != canonical_label {
            set_label(account, canonical_label.clone());
            changed = true;
        }
    }

    let desired_active = if accounts.is_empty() {
        None
    } else {
        stored_active_label
            .as_deref()
            .and_then(|label| {
                label_map
                    .iter()
                    .find(|(original, _)| original == label)
                    .map(|(_, canonical)| canonical.clone())
            })
            .or_else(|| {
                accounts
                    .first()
                    .map(|account| label_of(account).to_string())
            })
    };

    if *stored_active_label != desired_active {
        *stored_active_label = desired_active;
        changed = true;
    }

    let canonical_override_label = override_label.and_then(|override_label| {
        label_map
            .iter()
            .find(|(original, _)| original == &override_label)
            .and_then(|(_, canonical)| (override_label != *canonical).then(|| canonical.clone()))
    });

    RelabelOutcome {
        changed,
        canonical_override_label,
    }
}
